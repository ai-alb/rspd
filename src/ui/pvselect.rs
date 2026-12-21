//! Select text in the preview (v9.74, design.md s114): drag over the words of a PDF page to select them, double click a
//! word, triple click a line, Ctrl+A all, Ctrl+C copies (as Acrobat's Select tool). Words come from the finder (`find.rs`
//! glyph boxes); invisible text (an OCR layer) counts too. A page without words (a picture) offers `Recognize text`: the
//! OCR reader of the text tool reads the page, and its lines are split into letters by width (the reader gives lines,
//! not words), so a drag can start and end inside a line.
//! Over 500 lines: the selection, its mouse and keys, its panel and the readers share one state (a split is its own slice).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eframe::egui::{self, pos2, Color32, CursorIcon, Key, Modifiers, Painter, Pos2, Rect, Response, Ui};

use super::chrome;
use crate::export::ocr::{self, ScanLine};
use crate::model::mark::MarkKind;
use crate::model::page::{Page, PageSrc};
use crate::model::source::SourceKind;
use crate::textedit::Found;

/// Letters kept from one page at most (a hostile page).
const MAX_CHARS: usize = 200_000;
/// A gap wider than this share of the letter height is a space between two letters.
const SPACE_GAP: f64 = 0.2;

/// What goes between a letter and the one before it when the text is copied.
#[derive(Clone, Copy, PartialEq)]
enum Sep {
    None,
    Space,
    Line,
}

/// One letter: its box as fractions of the page as stored (left, top, right, bottom), its text, its separator.
struct Ch {
    r: [f32; 4],
    t: String,
    sep: Sep,
}

/// A reader on its own thread.
enum Job {
    Idle,
    Running,
    Done(Arc<Vec<Ch>>),
    Failed(String),
}

type Shared = Arc<Mutex<Job>>;

fn lock(m: &Mutex<Job>) -> MutexGuard<'_, Job> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The selection and the readers of the page open in the preview.
#[derive(Clone)]
pub struct Select {
    found: Shared,
    scan: Shared,
    /// Anchor and caret letter of the selection.
    sel: Option<(usize, usize)>,
    dragging: bool,
    /// Why this page cannot be selected, `None` = it can.
    why: Option<&'static str>,
    /// A mark asked in the right click menu, not taken yet (v9.79).
    ask: Option<MarkKind>,
    /// Remove mark was clicked in the right click menu, not taken yet.
    unmark: bool,
}

impl Select {
    pub fn new(page: &Page) -> Self {
        let why = if matches!(page.src, PageSrc::Blank { .. }) {
            Some("A blank page has no text.")
        } else if page.edits.is_some() {
            Some("The text of a page with text edits cannot be selected yet.")
        } else if page.crop.is_some() || page.keep.is_some() || page.skew != 0 {
            Some("The text of a cropped or straightened page cannot be selected yet.")
        } else {
            None
        };
        Self { found: Arc::new(Mutex::new(Job::Idle)), scan: Arc::new(Mutex::new(Job::Idle)), sel: None, dragging: false, why, ask: None, unmark: false }
    }

    /// Starts reading the words of the page the first time.
    pub fn tick(&self, ctx: &egui::Context, page: &Page) {
        if self.why.is_some() {
            return;
        }
        let idle = matches!(*lock(&self.found), Job::Idle);
        if idle {
            begin_find(ctx, page, &self.found);
        }
    }

    /// The letters of the page: its own words first, else what the OCR reader found.
    fn text(&self) -> Option<Arc<Vec<Ch>>> {
        for job in [&self.found, &self.scan] {
            if let Job::Done(c) = &*lock(job) {
                if !c.is_empty() {
                    return Some(c.clone());
                }
            }
        }
        None
    }

    /// The page can be selected and marked (no crop, straightening or text edit).
    pub fn ok(&self) -> bool {
        self.why.is_none()
    }

    /// The mark asked in the right click menu since the last call.
    pub fn take_mark(&mut self) -> Option<MarkKind> {
        self.ask.take()
    }

    /// True once after Remove mark in the right click menu.
    pub fn take_unmark(&mut self) -> bool {
        std::mem::take(&mut self.unmark)
    }

    /// The selection as one box per line (left, top, right, bottom, fractions of the page as stored); empty with no selection.
    pub fn line_boxes(&self) -> Vec<[f32; 4]> {
        let Some(chs) = self.text() else { return Vec::new() };
        let Some((lo, hi)) = self.range(chs.len()) else { return Vec::new() };
        let mut out: Vec<[f32; 4]> = Vec::new();
        let mut cur: Option<[f32; 4]> = None;
        for (k, c) in chs[lo..=hi].iter().enumerate() {
            if k > 0 && c.sep == Sep::Line {
                out.extend(cur.take());
            }
            if blank(c) {
                continue;
            }
            let r = [c.r[0].min(c.r[2]), c.r[1].min(c.r[3]), c.r[0].max(c.r[2]), c.r[1].max(c.r[3])];
            cur = Some(match cur {
                Some(b) => [b[0].min(r[0]), b[1].min(r[1]), b[2].max(r[2]), b[3].max(r[3])],
                None => r,
            });
        }
        out.extend(cur);
        out
    }

    pub fn has_text(&self) -> bool {
        self.text().is_some()
    }

    /// Drops the selection. True when there was one.
    pub fn clear(&mut self) -> bool {
        self.sel.take().is_some()
    }

    fn range(&self, n: usize) -> Option<(usize, usize)> {
        let (a, b) = self.sel?;
        let (lo, hi) = (a.min(b), a.max(b));
        (lo < n).then(|| (lo, hi.min(n - 1)))
    }

    fn selected(&self, chs: &[Ch]) -> Option<String> {
        let (lo, hi) = self.range(chs.len())?;
        let mut out = String::new();
        for (k, c) in chs[lo..=hi].iter().enumerate() {
            if k > 0 {
                match c.sep {
                    Sep::Line => out.push('\n'),
                    Sep::Space => out.push(' '),
                    Sep::None => {}
                }
            }
            out.push_str(&c.t);
        }
        Some(out)
    }

    /// Mouse and keys over the page, and the highlight. `image` = the page on screen, `rot` = the turn of the card.
    /// Returns (a selection drag is going on, the pointer is over words): the page is not panned in the first case and shows
    /// no hand in the second.
    pub fn interact(&mut self, ctx: &egui::Context, bg: &Response, clip: &Painter, image: Rect, rot: u16, area: Rect, removable: bool) -> (bool, bool) {
        let Some(chs) = self.text() else { return (false, false) };
        let rects: Vec<Rect> = chs.iter().map(|c| rect_of(c, image, rot)).collect();
        let inside = |p: Pos2| area.contains(p) && image.contains(p);
        // a point close enough to a letter to mean it
        let on_text = |p: Pos2| nearest(&rects, p).filter(|(k, d)| *d <= 0.6 * rects[*k].height());
        let hover = ctx.input(|i| i.pointer.hover_pos()).filter(|p| inside(*p));
        let over = hover.and_then(on_text).is_some();
        if over {
            ctx.set_cursor_icon(CursorIcon::Text);
        }
        if bg.drag_started_by(egui::PointerButton::Primary) {
            self.dragging = false;
            if let Some((k, _)) = ctx.input(|i| i.pointer.press_origin()).filter(|p| inside(*p)).and_then(on_text) {
                self.sel = Some((k, k));
                self.dragging = true;
            }
        }
        if self.dragging {
            if let Some((k, _)) = bg.interact_pointer_pos().filter(|_| bg.dragged()).and_then(|p| nearest(&rects, p)) {
                if let Some(s) = self.sel.as_mut() {
                    s.1 = k;
                }
            }
            ctx.set_cursor_icon(CursorIcon::Text);
        }
        let selecting = self.dragging;
        if bg.drag_stopped() {
            self.dragging = false;
        }
        let at = bg.interact_pointer_pos().filter(|p| inside(*p));
        let hit = at.and_then(on_text).map(|(k, _)| k);
        if bg.triple_clicked() {
            self.sel = hit.map(|k| line_range(&chs, k));
        } else if bg.double_clicked() {
            self.sel = hit.map(|k| word_range(&chs, k));
        } else if bg.clicked() && at.is_some() {
            self.sel = None;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
            self.sel = Some((0, chs.len() - 1));
        }
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy))) {
            if let Some(t) = self.selected(&chs) {
                ctx.copy_text(t);
            }
        }
        // right click: the menu (s116)
        let have = self.selected(&chs);
        let mut all = false;
        let mut ask: Option<MarkKind> = None;
        let markable = self.why.is_none() && have.is_some();
        let mut unmark = false;
        bg.context_menu(|ui| {
            if ui.add_enabled(have.is_some(), egui::Button::new("Copy").shortcut_text("Ctrl+C")).clicked() {
                if let Some(t) = &have {
                    ui.ctx().copy_text(t.clone());
                }
                ui.close();
            }
            if ui.add(egui::Button::new("Select all").shortcut_text("Ctrl+A")).clicked() {
                all = true;
                ui.close();
            }
            ui.separator();
            for kind in MarkKind::TEXT {
                if ui.add_enabled(markable, egui::Button::new(kind.label())).clicked() {
                    ask = Some(kind);
                    ui.close();
                }
            }
            if ui.add_enabled(removable, egui::Button::new("Remove mark").shortcut_text("Delete")).clicked() {
                unmark = true;
                ui.close();
            }
        });
        self.unmark |= unmark;
        if ask.is_some() {
            self.ask = ask;
        }
        if all {
            self.sel = Some((0, chs.len() - 1));
        }
        // highlight: letters of one line joined into one bar
        if let Some((lo, hi)) = self.range(chs.len()) {
            let blue = Color32::from_rgba_unmultiplied(0x25, 0x63, 0xeb, 0x55);
            let mut bar: Option<Rect> = None;
            for k in lo..=hi {
                bar = match bar {
                    Some(b) if chs[k].sep != Sep::Line => Some(b.union(rects[k])),
                    Some(b) => {
                        clip.rect_filled(b, 0.0, blue);
                        Some(rects[k])
                    }
                    None => Some(rects[k]),
                };
            }
            if let Some(b) = bar {
                clip.rect_filled(b, 0.0, blue);
            }
        }
        (selecting, over)
    }

    /// The part of the side panel for the text: what to do, the selection, the Copy and Recognize buttons. `y` = where it
    /// starts.
    pub fn panel(&mut self, ui: &mut Ui, ctx: &egui::Context, panel: Rect, y: f32, page: &Arc<Page>) -> f32 {
        let painter = ui.painter().clone();
        let mut y = chrome::section(&painter, panel, y, "TEXT");
        if let Some(why) = self.why {
            return chrome::note(&painter, panel, y, why);
        }
        if let Some(chs) = self.text() {
            y = chrome::note(&painter, panel, y, "Drag over the text to select it. Double click a word, triple click a line. Ctrl+A selects all, Ctrl+C copies.");
            let have = self.selected(&chs);
            let size = have.as_ref().map_or_else(|| "Nothing yet".to_owned(), |t| format!("{} characters", t.chars().count()));
            y = chrome::row(&painter, panel, y, "Selected", &size, None);
            let (clicked, below) = chrome::action(ui, panel, y + 4.0, "Copy text", "Copy the selected text (Ctrl+C)", have.is_some());
            if let (true, Some(t)) = (clicked, have) {
                ctx.copy_text(t);
            }
            return below;
        }
        if matches!(*lock(&self.found), Job::Running) {
            return chrome::note(&painter, panel, y, "Reading the text of this page\u{2026}");
        }
        let (running, news) = {
            let g = lock(&self.scan);
            let news = match &*g {
                Job::Failed(why) => Some(why.clone()),
                Job::Done(_) => Some("The reader found no words on this page.".to_owned()),
                _ => None,
            };
            (matches!(*g, Job::Running), news)
        };
        let first = if running { "Reading the page (the first time loads the models)\u{2026}" } else { "No text on this page to select. If it is a picture of text, the reader can find the words." };
        y = chrome::note(&painter, panel, y, first);
        if let Some(n) = news {
            y = chrome::note(&painter, panel, y, &n);
        }
        let (go, below) = chrome::action(ui, panel, y, "Recognize text", "Read the words on this page with the OCR reader, so that they can be selected and copied", !running);
        if go {
            begin_ocr(ctx, page, &self.scan);
        }
        below
    }
}

pub(super) fn point(image: Rect, rot: u16, u: f32, v: f32) -> Pos2 {
    // the card turned clockwise by `rot`: fractions of the page as stored to fractions of the page as shown
    let (x, y) = match rot % 360 {
        90 => (1.0 - v, u),
        180 => (1.0 - u, 1.0 - v),
        270 => (v, 1.0 - u),
        _ => (u, v),
    };
    pos2(image.left() + x * image.width(), image.top() + y * image.height())
}

fn rect_of(c: &Ch, image: Rect, rot: u16) -> Rect {
    Rect::from_two_pos(point(image, rot, c.r[0], c.r[1]), point(image, rot, c.r[2], c.r[3]))
}

/// The letter closest to `p` and its distance (0 = inside its box).
fn nearest(rects: &[Rect], p: Pos2) -> Option<(usize, f32)> {
    let mut best: Option<(usize, f32)> = None;
    for (k, r) in rects.iter().enumerate() {
        let dx = (r.left() - p.x).max(p.x - r.right()).max(0.0);
        let dy = (r.top() - p.y).max(p.y - r.bottom()).max(0.0);
        let d = dx.hypot(dy);
        if best.is_none_or(|(_, b)| d < b) {
            best = Some((k, d));
        }
    }
    best
}

fn blank(c: &Ch) -> bool {
    c.t.chars().all(char::is_whitespace)
}

/// The word around letter `k`.
fn word_range(chs: &[Ch], k: usize) -> (usize, usize) {
    if blank(&chs[k]) {
        return (k, k);
    }
    let mut lo = k;
    while lo > 0 && chs[lo].sep == Sep::None && !blank(&chs[lo - 1]) {
        lo -= 1;
    }
    let mut hi = k;
    while hi + 1 < chs.len() && chs[hi + 1].sep == Sep::None && !blank(&chs[hi + 1]) {
        hi += 1;
    }
    (lo, hi)
}

/// The line around letter `k`.
fn line_range(chs: &[Ch], k: usize) -> (usize, usize) {
    let mut lo = k;
    while lo > 0 && chs[lo].sep != Sep::Line {
        lo -= 1;
    }
    let mut hi = k;
    while hi + 1 < chs.len() && chs[hi + 1].sep != Sep::Line {
        hi += 1;
    }
    (lo, hi)
}

/// The letters the finder saw, in reading order (box by box); a page with no visible words uses its invisible ones.
/// `w`, `h` = the page size the glyph boxes are in.
fn from_found(found: &Found, w: f32, h: f32) -> Vec<Ch> {
    let (w, h) = (f64::from(w.max(1.0)), f64::from(h.max(1.0)));
    let seen = found.calls.iter().any(|c| c.glyphs.iter().any(|g| !g.text.trim().is_empty()));
    let groups: Vec<Vec<&crate::textedit::CallGlyphs>> = if seen {
        found.boxes.iter().map(|b| b.calls.iter().filter_map(|c| found.calls.get(*c)).collect()).collect()
    } else {
        vec![found.hidden_calls.iter().collect()]
    };
    let mut out: Vec<Ch> = Vec::new();
    let mut prev: Option<([f64; 4], bool)> = None;
    for group in groups {
        let mut first = true;
        let mut again: Option<([f64; 4], &str)> = None;
        for call in group {
            let Some(g0) = call.glyphs.first() else { continue };
            // a run drawn twice (fill and stroke) has its letters once
            if again.is_some_and(|(r, t)| r == g0.rect && t == g0.text.as_str()) {
                continue;
            }
            again = Some((g0.rect, g0.text.as_str()));
            for g in &call.glyphs {
                if g.text.is_empty() || out.len() >= MAX_CHARS {
                    continue;
                }
                let ws = g.text.chars().all(char::is_whitespace);
                let sep = match (prev, first) {
                    (None, _) => Sep::None,
                    (Some(_), true) => Sep::Line,
                    (Some((p, pws)), false) => {
                        let ph = (p[3] - p[1]).max(1e-6);
                        if ((g.rect[1] + g.rect[3]) - (p[1] + p[3])).abs() * 0.5 > 0.5 * ph {
                            Sep::Line
                        } else if !ws && !pws && g.rect[0] - p[2] > SPACE_GAP * ph {
                            Sep::Space
                        } else {
                            Sep::None
                        }
                    }
                };
                first = false;
                prev = Some((g.rect, ws));
                out.push(Ch { r: [(g.rect[0] / w) as f32, (g.rect[1] / h) as f32, (g.rect[2] / w) as f32, (g.rect[3] / h) as f32], t: g.text.clone(), sep });
            }
        }
    }
    out
}

/// The width a letter takes in a line, relative (the reader gives no letter boxes).
fn weight(c: char) -> f64 {
    match c {
        ' ' | 'i' | 'l' | 'j' | 't' | 'f' | 'r' | '.' | ',' | ';' | ':' | '!' | '|' | '\'' | '`' | 'I' => 0.55,
        'm' | 'w' | 'M' | 'W' => 1.5,
        c if c.is_uppercase() || c.is_ascii_digit() => 1.1,
        _ => 1.0,
    }
}

/// The OCR lines of a page `w` x `h` points as letters: each line cut by the widths of its letters.
fn from_lines(lines: &[ScanLine], w: f32, h: f32) -> Vec<Ch> {
    let (w, h) = (f64::from(w.max(1.0)), f64::from(h.max(1.0)));
    let mut out: Vec<Ch> = Vec::new();
    for (n, l) in lines.iter().enumerate() {
        let weights: Vec<f64> = l.text.chars().map(weight).collect();
        let total: f64 = weights.iter().sum();
        if total <= 0.0 || out.len() >= MAX_CHARS {
            continue;
        }
        let mut x = l.at.0;
        for (k, (c, wt)) in l.text.chars().zip(weights).enumerate() {
            let dx = l.width * wt / total;
            let r = [(x / w) as f32, (l.at.1 / h) as f32, ((x + dx) / w) as f32, ((l.at.1 + l.height) / h) as f32];
            out.push(Ch { r, t: c.to_string(), sep: if k == 0 && n > 0 { Sep::Line } else { Sep::None } });
            x += dx;
        }
    }
    out
}

/// Reads the words of the page on a thread (a hostile page can take long or panic: `guard`).
fn begin_find(ctx: &egui::Context, page: &Page, job: &Shared) {
    let (Some(source), Some(index)) = (page.source().cloned(), page.pdf_page_no().map(|n| n - 1)) else {
        // a picture: no words of its own
        *lock(job) = Job::Done(Arc::new(Vec::new()));
        return;
    };
    *lock(job) = Job::Running;
    let (job, again) = (job.clone(), ctx.clone());
    std::thread::spawn(move || {
        let answer = crate::guard::run(|| match &source.kind {
            SourceKind::Pdf { pdf, .. } => pdf.pages().get(index).and_then(|p| crate::textedit::find(p).map(|f| (f, p.render_dimensions()))),
            SourceKind::Image { .. } => None,
        });
        *lock(&job) = match answer {
            Ok(Some((found, (w, h)))) => Job::Done(Arc::new(from_found(&found, w, h))),
            Ok(None) => Job::Failed("Could not read the text of this page.".to_owned()),
            Err(e) => Job::Failed(format!("Could not read the text of this page: {e}")),
        };
        again.request_repaint();
    });
}

/// Starts the OCR reader on the page, with the options the person remembered (Export settings, OCR).
fn begin_ocr(ctx: &egui::Context, page: &Arc<Page>, job: &Shared) {
    let prefs = crate::settings::load();
    let model = if prefs.ocr_medium { ocr::Model::Medium } else { ocr::Model::Small };
    let cfg = match ocr::find(model, !prefs.ocr_cpu) {
        Ok(cfg) => cfg,
        Err(why) => {
            *lock(job) = Job::Failed(format!("{why} Download them in Export settings, OCR."));
            return;
        }
    };
    *lock(job) = Job::Running;
    let (page, job, again) = (page.clone(), job.clone(), ctx.clone());
    std::thread::spawn(move || {
        let answer = crate::guard::run(|| ocr::read_scan(&cfg, &page));
        *lock(&job) = match answer {
            Ok(Ok(lines)) => {
                let lines: Vec<ScanLine> = lines.into_iter().filter(|l| !l.text.trim().is_empty()).collect();
                Job::Done(Arc::new(from_lines(&lines, page.w, page.h)))
            }
            Ok(Err(why)) => Job::Failed(why),
            Err(e) => Job::Failed(format!("The OCR reader failed ({e}).")),
        };
        again.request_repaint();
    });
}
