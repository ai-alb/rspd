//! Select text in the preview (v9.74, design.md s114): drag over the words of a PDF page to select them, double click a
//! word, triple click a line, Ctrl+A all, Ctrl+C copies (as Acrobat's Select tool). Words come from the finder (`find.rs`
//! glyph boxes); invisible text (an OCR layer) counts too. A page without words (a picture) offers `Recognize text`: the
//! OCR reader of the text tool reads the page, and its lines are split into letters by width (the reader gives lines,
//! not words), so a drag can start and end inside a line. A page without words is read by itself when it was not read
//! already (s149); what is read stays in `export::ocr`.
//! Over 500 lines: the selection, its mouse and keys, its panel and the readers share one state (a split is its own slice).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eframe::egui::{self, pos2, Color32, CursorIcon, Key, Modifiers, Painter, Pos2, Rect, Response, Ui};

use super::chrome;
use super::ocrclock::Clock;
use crate::export::ocr;
use crate::export::textlayer::PageText;
use crate::model::page::{Page, PageSrc};
use crate::model::source::SourceKind;
use crate::textedit::{CallGlyphs, Found};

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
    /// Time of the reading in `scan`.
    clock: Clock,
    /// Anchor and caret letter of the selection.
    sel: Option<(usize, usize)>,
    dragging: bool,
    /// Why this page cannot be selected, `None` = it can.
    why: Option<&'static str>,
}

impl Select {
    pub fn new(page: &Page) -> Self {
        let why = if matches!(page.src, PageSrc::Blank { .. }) {
            Some("A blank page has no text.")
        } else {
            None
        };
        Self { found: Arc::new(Mutex::new(Job::Idle)), scan: Arc::new(Mutex::new(Job::Idle)), clock: Clock::default(), sel: None, dragging: false, why }
    }

    /// Starts reading the words of the page the first time; a page without any goes to the OCR reader. `own` = the turn
    /// of the card.
    pub fn tick(&self, ctx: &egui::Context, page: &Arc<Page>, own: u16) {
        if self.why.is_some() {
            return;
        }
        let idle = matches!(*lock(&self.found), Job::Idle);
        if idle {
            begin_find(ctx, page, &self.found);
        }
        let none = matches!(&*lock(&self.found), Job::Done(c) if c.is_empty());
        if none && matches!(*lock(&self.scan), Job::Idle) {
            if let Some((turn, text)) = ocr::stored(page, own) {
                *lock(&self.scan) = Job::Done(Arc::new(from_lines(text.as_ref(), turn)));
            } else if ocr::busy() {
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            } else {
                begin_ocr(ctx, page, own, &self.scan, &self.clock);
            }
        }
        if matches!(*lock(&self.scan), Job::Running) {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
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

    pub fn has_text(&self) -> bool {
        self.text().is_some()
    }

    /// What the OCR reader is doing or did on this page, for the top bar; `true` = the words are read. `None` = the
    /// page was not given to the reader.
    pub fn scan_status(&self) -> Option<(String, bool)> {
        match &*lock(&self.scan) {
            // a page without words waits while the reader is on another one
            Job::Idle => (ocr::busy() && matches!(&*lock(&self.found), Job::Done(c) if c.is_empty())).then(|| ("Waiting for OCR\u{2026}".to_owned(), false)),
            Job::Running => Some((format!("Reading this page\u{2026}{}", self.clock.label()), false)),
            Job::Done(c) if c.is_empty() => Some((format!("OCR found no words{}", self.clock.label()), false)),
            Job::Done(_) => Some((format!("Text read (OCR){}", self.clock.label()), true)),
            // the reason is in the bar itself: a narrow window has no side panel (R116)
            Job::Failed(why) => Some((format!("OCR failed: {why}"), false)),
        }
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
    pub fn interact(&mut self, ctx: &egui::Context, bg: &Response, clip: &Painter, image: Rect, rot: u16, area: Rect) -> (bool, bool) {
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
        // the text is only built when it is asked for, not every frame (R109)
        let have = self.range(chs.len()).is_some();
        let mut all = false;
        bg.context_menu(|ui| {
            if ui.add_enabled(have, egui::Button::new("Copy").shortcut_text("Ctrl+C")).clicked() {
                if let Some(t) = self.selected(&chs) {
                    ui.ctx().copy_text(t);
                }
                ui.close();
            }
            if ui.add(egui::Button::new("Select all").shortcut_text("Ctrl+A")).clicked() {
                all = true;
                ui.close();
            }
        });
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

    /// The part of the side panel for a page without words: why, and the Recognize button. `y` = where it starts.
    pub fn panel(&mut self, ui: &mut Ui, ctx: &egui::Context, panel: Rect, y: f32, page: &Arc<Page>, own: u16) -> f32 {
        let painter = ui.painter().clone();
        // words to select: nothing to say here (user s161d); the bottom strip has the hint, Ctrl+C copies
        if self.why.is_none() && self.text().is_some() {
            return y;
        }
        // the reader looked and found nothing: the top bar says so, and reading again gives the same (the result is kept)
        if matches!(&*lock(&self.scan), Job::Done(_)) {
            return y;
        }
        let mut y = chrome::section(&painter, panel, y, "TEXT");
        if let Some(why) = self.why {
            return chrome::note(&painter, panel, y, why);
        }
        if matches!(*lock(&self.found), Job::Running) {
            return chrome::note(&painter, panel, y, "Reading the text of this page\u{2026}");
        }
        let (running, news) = {
            let g = lock(&self.scan);
            let news = match &*g {
                Job::Failed(why) => Some(why.clone()),
                _ => None,
            };
            (matches!(*g, Job::Running), news)
        };
        let first = if running { "Reading the page (the first time loads the models)\u{2026}" } else { "No text on this page to select. If it is a picture of text, the reader can find the words." };
        y = chrome::note(&painter, panel, y, first);
        if let Some(n) = news {
            y = chrome::note(&painter, panel, y, &n);
        }
        let (go, below) = chrome::action(ui, panel, y, "Recognize text", "Read the words on this page with the OCR reader, so that they can be selected and copied", !running && !ocr::busy());
        if go {
            begin_ocr(ctx, page, own, &self.scan, &self.clock);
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

/// The invisible runs that are not just a second copy of visible text: a run is one when the centre of its first letter
/// lies in a visible letter of about the same height (a large watermark does not hide the words under it).
fn uncovered<'a>(seen: &[CallGlyphs], hidden: &'a [CallGlyphs]) -> Vec<&'a CallGlyphs> {
    let mid = |r: &[f64; 4]| (r[1] + r[3]) * 0.5;
    let mut rects: Vec<[f64; 4]> = seen.iter().flat_map(|c| &c.glyphs).filter(|g| !g.text.trim().is_empty()).map(|g| g.rect).collect();
    rects.sort_by(|a, b| mid(a).total_cmp(&mid(b)));
    hidden
        .iter()
        .filter(|call| {
            let Some(g) = call.glyphs.iter().find(|g| !g.text.trim().is_empty()) else { return false };
            let (x, y, high) = ((g.rect[0] + g.rect[2]) * 0.5, mid(&g.rect), g.rect[3] - g.rect[1]);
            let from = rects.partition_point(|r| mid(r) < y - high);
            !rects[from..].iter().take_while(|r| mid(r) <= y + high).any(|r| {
                let other = r[3] - r[1];
                x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3] && other <= 2.0 * high && high <= 2.0 * other
            })
        })
        .collect()
}

/// The letters the finder saw, in reading order.
/// `w`, `h` = the page size the glyph boxes are in.
fn from_found(found: &Found, w: f32, h: f32) -> Vec<Ch> {
    let (w, h) = (f64::from(w.max(1.0)), f64::from(h.max(1.0)));
    let mut groups: Vec<Vec<&CallGlyphs>> = found.boxes.iter().map(|b| b.calls.iter().filter_map(|c| found.calls.get(*c)).collect()).collect();
    // invisible text (an OCR layer) counts too, also beside visible letters such as a stamp (R105); it goes after the
    // visible boxes that start above it
    let hidden = uncovered(&found.calls, &found.hidden_calls);
    if let Some(top) = hidden.iter().filter_map(|c| c.glyphs.first()).map(|g| g.rect[1]).reduce(f64::min) {
        let at = groups.iter().position(|g| g.first().and_then(|c| c.glyphs.first()).is_some_and(|g| g.rect[1] > top)).unwrap_or(groups.len());
        groups.insert(at, hidden);
    }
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

/// The point (`x`, `y`) of the page as shown at the turn `turn`, as fractions of the page as stored.
fn unturn(turn: u16, x: f32, y: f32) -> (f32, f32) {
    match turn % 360 {
        90 => (y, 1.0 - x),
        180 => (1.0 - x, 1.0 - y),
        270 => (1.0 - y, x),
        _ => (x, y),
    }
}

/// The OCR lines of a page, read at the turn `turn`, as letters: each line cut by the widths of its letters.
fn from_lines(text: Option<&PageText>, turn: u16) -> Vec<Ch> {
    let Some(page) = text else { return Vec::new() };
    let (w, h) = (f64::from(page.px_w.max(1.0)), f64::from(page.px_h.max(1.0)));
    let mut out: Vec<Ch> = Vec::new();
    for l in page.lines.iter().filter(|l| !l.text.trim().is_empty()) {
        let weights: Vec<f64> = l.text.chars().map(weight).collect();
        let total: f64 = weights.iter().sum();
        if total <= 0.0 || out.len() >= MAX_CHARS {
            continue;
        }
        let first = out.is_empty();
        let mut x = f64::from(l.x0);
        for (k, (c, wt)) in l.text.chars().zip(weights).enumerate() {
            let dx = f64::from(l.x1 - l.x0) * wt / total;
            let a = unturn(turn, (x / w) as f32, (f64::from(l.y0) / h) as f32);
            let b = unturn(turn, ((x + dx) / w) as f32, (f64::from(l.y1) / h) as f32);
            let r = [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)];
            out.push(Ch { r, t: c.to_string(), sep: if k == 0 && !first { Sep::Line } else { Sep::None } });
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
fn begin_ocr(ctx: &egui::Context, page: &Arc<Page>, own: u16, job: &Shared, clock: &Clock) {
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
    clock.start();
    let (page, job, clock, again) = (page.clone(), job.clone(), clock.clone(), ctx.clone());
    std::thread::spawn(move || {
        let answer = crate::guard::run(|| ocr::read_page(&cfg, &page, own));
        clock.stop();
        *lock(&job) = match answer {
            Ok(Ok((turn, text))) => Job::Done(Arc::new(from_lines(text.as_ref(), turn))),
            Ok(Err(why)) => Job::Failed(why),
            Err(e) => Job::Failed(format!("The OCR reader failed ({e}).")),
        };
        again.request_repaint();
    });
}
