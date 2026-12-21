//! Over 500 lines: pose handling, picking and the page loop share one frame state (the words field is in `texteditor/typing.rs`); a further split is its own slice (CLAUDE.md).
//! The Edit text tool of the page preview: the page with an outline round every text box the finder found. Click a box
//! to see its text and size, drag it to move it, drag a corner to scale it, drag the round handle to turn it (E2d),
//! Delete removes it, double click changes its words (E3c), Apply makes the edit a new page (E2c). Reflow comes later (E4).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eframe::egui::{self, pos2, vec2, Color32, CursorIcon, Id, Key, Order, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Vec2};

use super::glyph::Glyph;
use super::look::Role;
use super::chrome::{self, PanelBtn, StripAct, ToolZoom};
use super::help;
use super::stage;
use super::theme;
use crate::model::page::{Item, Page, PageSrc};
use crate::model::source::SourceKind;
use crate::textedit::{self, Align, BoxEdit, Found, Mat, NewBox, Pose, TextBox, TextEdits};
use crate::thumbs::Thumbs;

mod cursor;
mod findfont;
mod format;
mod guides;
mod history;
mod matchfont;
mod nudge;
mod layers;
mod picks;
mod redact;
mod rotate;
mod scan;
pub mod style;
mod turnbox;
mod typed;
mod typing;
mod unmix;
mod zoom;
use history::{Hist, Live};
use layers::Layers;
use redact::Reds;
use scan::{lock_scan, Scan};
use typing::{typing_ui, Typing};
use zoom::{Zoom, STEP, ZOOM_MAX, ZOOM_MIN};

/// The finder on its own thread.
enum Load {
    Idle,
    Running,
    Done(Arc<Found>),
    Failed(String),
}

/// What the tool knows about the open page.
#[derive(Clone)]
pub struct TextEdit {
    /// The page without its straightening angle (the boxes are read from the page as stored).
    plain: Arc<Page>,
    load: Arc<Mutex<Load>>,
    /// Index of the box the person clicked.
    picked: Option<usize>,
    /// What was done so far, per box (`BoxEdit::calls` = the box). Starts with the edits the page already has.
    edits: Vec<BoxEdit>,
    /// Text boxes added so far (E5), the one picked, and whether the next click on the page places a new one.
    added: Vec<NewBox>,
    pick_new: Option<usize>,
    adding: bool,
    /// The added box being dragged.
    drag_new: Option<usize>,
    /// The box being dragged.
    drag: Option<usize>,
    /// Its place at the press and the way the pointer has gone since, page points (v9.42: Shift keeps it straight).
    moved: ((f64, f64), (f64, f64)),
    /// The rotate handle of an added box being dragged (v9.37).
    spin: Option<rotate::Spin>,
    /// The empty page is being dragged to move the zoomed page.
    pan: bool,
    /// The handle being dragged (scale or turn of the picked box).
    grip: Option<Grip>,
    /// The box whose words are being typed: index, the text so far, and whether the field still has to take the focus.
    typing: Option<Typing>,
    /// The state as it would be after `Done`, for the live page while words are typed (s116, `typed::REAL`).
    preview: Option<history::Snap>,
    /// The lines the OCR reader found on this page (E6b2).
    scan: Arc<Mutex<Scan>>,
    /// Black boxes (redaction R1) and their mode.
    reds: Reds,
    /// Why the last Apply was refused.
    error: Option<String>,
    /// Undo and redo, and the picture of the page with the edits made so far (v6.9).
    hist: Hist,
    live: Live,
    /// The box in hand, cut out of the page (v9.36).
    layers: Option<Layers>,
    /// A zoom step asked for by a button, done at the start of the next frame.
    zoom_by: f32,
    /// Zoom and pan of the page (v7.0).
    zoom: Zoom,
    /// Where the preview showed the zoomed page: the tool starts there (v9.62).
    start: Option<Start>,
    /// The Black box tool (v7.2): only black boxes can be drawn, picked and deleted; the text boxes are not shown.
    black: bool,
}

fn lock(m: &Mutex<Load>) -> MutexGuard<'_, Load> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl TextEdit {
    /// `None` unless the page is a PDF page.
    pub fn start(page: &Page, black: bool) -> Option<Self> {
        if !matches!(page.src, PageSrc::Pdf { .. }) {
            return None;
        }
        // the page as stored, without its edits: the boxes are read from it and the edits are drawn over it
        let mut plain = stage::plain_page(page)?;
        Arc::get_mut(&mut plain)?.edits = None;
        let mut edits = page.edits.as_ref().map(|e| e.boxes.clone()).unwrap_or_default();
        edits.extend(picks::join(&page.edits.as_ref().map(|e| e.pics.clone()).unwrap_or_default()));
        let added = page.edits.as_ref().map(|e| e.added.clone()).unwrap_or_default();
        let mut reds = Reds::with(page.edits.as_ref().map(|e| e.redact.clone()).unwrap_or_default());
        reds.on = black;
        let live = Live::new(&plain);
        let mut me = Self { plain, load: Arc::new(Mutex::new(Load::Idle)), picked: None, edits, added, pick_new: None, adding: false, drag_new: None, drag: None, moved: Default::default(), spin: None, pan: false, grip: None, typing: None, preview: None, scan: Arc::new(Mutex::new(Scan::Idle)), reds, error: None, hist: Hist::default(), live, layers: None, zoom: Zoom::default(), zoom_by: 1.0, start: None, black };
        let kept = if page.edits.is_some() { history::kept(page.edits.as_ref(), me.snap()) } else { history::kept_plain(page, me.snap()) };
        me.hist = kept.unwrap_or_else(|| Hist::new(me.snap())).with_floor();
        Some(me)
    }

    /// Opens the tool at the zoom of the preview.
    pub fn starting_at(mut self, start: Start) -> Self {
        self.start = Some(start);
        self
    }
}

/// The zoom the preview had.
#[derive(Clone, Copy)]
pub enum Start {
    /// The page lay here on the screen.
    At(Rect),
    /// The preview showed the page turned: only the factor carries over.
    Factor(f32),
}

/// Pick-up radius of a handle, in screen points.
const GRAB: f32 = 10.0;
/// Size of a corner handle.
const HANDLE: f32 = 9.0;
/// How far the turn handle stands out above the box, in screen points.
const TURN_OFFSET: f32 = 26.0;
/// Scale limits of one box.
const MIN_SCALE: f64 = 0.1;
const MAX_SCALE: f64 = 10.0;
/// Shift held: the turn snaps to steps of this many degrees.
const SNAP_DEG: f64 = 15.0;
/// Without Shift the turn is pulled to 0, 90, 180 and 270 degrees when it is this close (v8.3).
const MAGNET_DEG: f64 = 6.0;

/// `turn` (radians) pulled to the nearest quarter turn when it is within `MAGNET_DEG` of it.
fn magnet(turn: f64) -> f64 {
    let q = std::f64::consts::FRAC_PI_2;
    let near = (turn / q).round() * q;
    if (turn - near).abs() <= MAGNET_DEG.to_radians() {
        near
    } else {
        turn
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Handle {
    Scale,
    Turn,
}

/// A handle taken by the pointer: the box, its pose then, and the start distance (scale) or angle (turn) from the centre.
#[derive(Clone, Copy)]
struct Grip {
    handle: Handle,
    i: usize,
    from: Pose,
    start: f64,
    /// The corner taken (scale), for the pointer shape.
    corner: usize,
}

/// Page to screen: the page's size in points and where the page is drawn.
struct View {
    fit: Rect,
    w_pt: f32,
    h_pt: f32,
}

impl View {
    fn screen(&self, p: (f64, f64)) -> Pos2 {
        pos2(self.fit.left() + p.0 as f32 / self.w_pt.max(1.0) * self.fit.width(), self.fit.top() + p.1 as f32 / self.h_pt.max(1.0) * self.fit.height())
    }

    fn point(&self, p: Pos2) -> (f64, f64) {
        (
            f64::from((p.x - self.fit.left()) / self.fit.width().max(1.0) * self.w_pt),
            f64::from((p.y - self.fit.top()) / self.fit.height().max(1.0) * self.h_pt),
        )
    }

    /// 1.5 screen points, in page points.
    fn pad(&self) -> f64 {
        f64::from(1.5 / self.fit.width().max(1.0) * self.w_pt)
    }
}

fn slot(edits: &[BoxEdit], calls: &[usize]) -> Option<usize> {
    edits.iter().position(|e| e.calls == calls)
}

/// The box as the page has it, in page points: left, top, right, bottom.
fn bounds(b: &TextBox, v: &View) -> [f64; 4] {
    [f64::from(b.x0 * v.w_pt), f64::from(b.y0 * v.h_pt), f64::from(b.x1 * v.w_pt), f64::from(b.y1 * v.h_pt)]
}

fn centre(b: &TextBox, v: &View) -> (f64, f64) {
    let r = bounds(b, v);
    ((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0)
}

fn matrix_of(edits: &[BoxEdit], calls: &[usize]) -> Mat {
    slot(edits, calls).map_or(textedit::IDENTITY, |k| edits[k].t)
}

fn pose_of(edits: &[BoxEdit], b: &TextBox, v: &View) -> Pose {
    textedit::pose(centre(b, v), &matrix_of(edits, &b.calls))
}

/// Gives box `b` the pose `p` (a new edit when it has none yet).
fn put(edits: &mut Vec<BoxEdit>, b: &TextBox, p: &Pose, v: &View) {
    let t = textedit::matrix(centre(b, v), p);
    match slot(edits, &b.calls) {
        Some(k) => edits[k].t = t,
        None => edits.push(BoxEdit { calls: b.calls.clone(), t, keep: true, text: None, at: (0.0, 0.0), size: 0.0, width: 0.0, align: Align::Left, rgb: None, bold: false, italic: false, family: 0, ext: None }),
    }
}

fn deleted(edits: &[BoxEdit], calls: &[usize]) -> bool {
    slot(edits, calls).is_some_and(|k| !edits[k].keep)
}

/// A box the person can change: the finder could read it and it is not deleted.
fn editable(b: &TextBox, edits: &[BoxEdit]) -> bool {
    b.lock.is_none() && !deleted(edits, &b.calls)
}

fn remove_box(edits: &mut Vec<BoxEdit>, calls: &[usize]) {
    match slot(edits, calls) {
        Some(k) => edits[k].keep = false,
        None => edits.push(BoxEdit { calls: calls.to_vec(), t: textedit::IDENTITY, keep: false, text: None, at: (0.0, 0.0), size: 0.0, width: 0.0, align: Align::Left, rgb: None, bold: false, italic: false, family: 0, ext: None }),
    }
}

/// The edits that change something, `None` when there are none.
fn result(edits: &[BoxEdit], added: &[NewBox], redact: &[textedit::Redact]) -> Option<Arc<TextEdits>> {
    let (text, pics) = picks::split(edits);
    let boxes: Vec<BoxEdit> = text.into_iter().filter(|e| !e.keep || e.text.is_some() || !textedit::is_identity(&e.t)).collect();
    (!boxes.is_empty() || !added.is_empty() || !redact.is_empty() || !pics.is_empty()).then(|| Arc::new(TextEdits { boxes, added: added.to_vec(), redact: redact.to_vec(), pics, raw: None }))
}

/// The box as it looks now: the extent of its new words when it was retyped (v9.61), else as the page has it.
fn shown(edits: &[BoxEdit], b: &TextBox, v: &View) -> [f64; 4] {
    match slot(edits, &b.calls).and_then(|k| edits[k].text.as_ref().and(edits[k].ext).map(|x| (edits[k].at, x))) {
        Some((at, (dx, w, h))) => [at.0 + dx, at.1, at.0 + dx + w, at.1 + h],
        None => bounds(b, v),
    }
}

/// Corners of a rectangle (`shown` or `bounds`) under matrix `t`, on the screen: top left, top right, bottom right, bottom left.
fn quad(r: [f64; 4], t: &Mat, v: &View) -> [Pos2; 4] {
    let pad = v.pad();
    [(r[0] - pad, r[1] - pad), (r[2] + pad, r[1] - pad), (r[2] + pad, r[3] + pad), (r[0] - pad, r[3] + pad)].map(|p| v.screen(textedit::map(t, p)))
}

/// Does screen point `p` lie in rectangle `r` under matrix `t`?
fn contains(r: [f64; 4], t: &Mat, p: Pos2, v: &View) -> bool {
    let Some(q) = textedit::unmap(t, v.point(p)) else { return false };
    let pad = v.pad();
    q.0 >= r[0] - pad && q.0 <= r[2] + pad && q.1 >= r[1] - pad && q.1 <= r[3] + pad
}

/// The smallest box at `p` (boxes can lie inside each other).
fn hit(found: &Found, edits: &[BoxEdit], p: Pos2, v: &View) -> Option<usize> {
    found
        .boxes
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            let t = matrix_of(edits, &b.calls);
            let r = shown(edits, b, v);
            contains(r, &t, p, v).then(|| (i, (r[2] - r[0]) * (r[3] - r[1]) * (t[0] * t[3] - t[1] * t[2]).abs()))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// The handles of a box on the screen: its four corners (scale) and the turn handle above the top edge.
fn grips(r: [f64; 4], t: &Mat, v: &View) -> ([Pos2; 4], Pos2) {
    let q = quad(r, t, v);
    let (top, mid) = (q[0].lerp(q[1], 0.5), q[0].lerp(q[2], 0.5));
    (q, top + (top - mid).normalized() * TURN_OFFSET)
}

fn handle_at(g: &([Pos2; 4], Pos2), p: Pos2) -> Option<Handle> {
    if g.1.distance(p) <= GRAB {
        Some(Handle::Turn)
    } else if g.0.iter().any(|c| c.distance(p) <= GRAB) {
        Some(Handle::Scale)
    } else {
        None
    }
}

/// An angle in radians as -pi..=pi.
fn wrap(a: f64) -> f64 {
    let r = a.rem_euclid(std::f64::consts::TAU);
    if r > std::f64::consts::PI {
        r - std::f64::consts::TAU
    } else {
        r
    }
}

/// Checks that the edits can be written for this page (the export would stop otherwise).
fn check(page: &Page, edits: &TextEdits) -> Result<(), String> {
    let (Some(source), Some(n)) = (page.source(), page.pdf_page_no()) else { return Err("This page is not a PDF page.".to_owned()) };
    let SourceKind::Pdf { pdf, .. } = &source.kind else { return Err("This page is not a PDF page.".to_owned()) };
    let pages = pdf.pages();
    let Some(p) = pages.get(n - 1) else { return Err("The page is missing.".to_owned()) };
    match crate::guard::run(|| crate::export::redpass::content(page, p, edits)) {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(why)) => Err(why),
        Err(e) => Err(format!("Could not check the edit: {e}")),
    }
}

/// Places of the buttons in the row under the picture that the code below reads.
const UNDO: usize = 5;
const REDO: usize = 6;
const ZOUT: usize = 7;
const ZFIT: usize = 8;
const ZIN: usize = 9;
const CANCEL: usize = 11;

/// Ctrl (Cmd) with `key`, read from the key events: the key as the layout names it, or the key at that place on the
/// keyboard (a Greek or Russian layout names Z something else).
fn ctrl_key(i: &egui::InputState, key: Key) -> bool {
    i.modifiers.command && i.events.iter().any(|e| matches!(e, egui::Event::Key { key: k, physical_key, pressed: true, .. } if *k == key || *physical_key == Some(key)))
}

/// What the person did this frame.
pub enum Outcome {
    Stay,
    Close,
    /// Apply: the edits of the page (`None` = none, the page as it is).
    Apply(Option<Arc<TextEdits>>),
}

/// Reads the boxes of the page on a thread (a hostile page can take long or panic: `guard`).
fn begin(ctx: &egui::Context, page: &Page, load: &Arc<Mutex<Load>>) {
    *lock(load) = Load::Running;
    let (Some(source), Some(index)) = (page.source().cloned(), page.pdf_page_no().map(|n| n - 1)) else {
        *lock(load) = Load::Failed("This page is not a PDF page.".to_owned());
        return;
    };
    let (load, again) = (load.clone(), ctx.clone());
    std::thread::spawn(move || {
        let answer = crate::guard::run(|| match &source.kind {
            SourceKind::Pdf { pdf, .. } => pdf.pages().get(index).and_then(|p| textedit::find(p).map(|f| (f, p.render_dimensions()))),
            SourceKind::Image { .. } => None,
        });
        // the fonts of the PC, read once, here and not on the UI thread
        textedit::catalog::get();
        *lock(&load) = match answer {
            Ok(Some((found, (w, h)))) => Load::Done(Arc::new(picks::with_pics(found, w, h))),
            Ok(None) => Load::Failed("Could not read the text of this page.".to_owned()),
            Err(e) => Load::Failed(format!("Could not read the text of this page: {e}")),
        };
        again.request_repaint();
    });
}

impl TextEdit {
    /// Opens the words field for a new box with its top left at `at` (page points).
    fn new_box_at(&mut self, at: (f64, f64), page_h: f32) {
        self.adding = false;
        self.picked = None;
        self.pick_new = None;
        self.error = None;
        // the looks the person chose last (v9.70)
        let last = style::last();
        let size = last.size.min(page_h * 0.5);
        let family = textedit::catalog::get().family_id(&last.family).unwrap_or(0);
        self.typing = Some(Typing { i: usize::MAX, buf: String::new(), size, align: last.align, own: last.rgb.is_some(), rgb: last.rgb.unwrap_or([0, 0, 0]), bold: last.bold, italic: last.italic, family, at: Some(at), which: None, wide: 40.0, cover: false, cover_rgb: [255; 3], erase: None, fresh: true, auto: true });
    }
}

impl TextEdit {
    /// Snaps the box being dragged, now at `to`, to the other boxes and the page.
    fn align_drag(&mut self, ctx: &egui::Context, found: &Found, v: &View, to: (f64, f64), free: (bool, bool)) {
        // the words or picture itself, without the margin the frame on screen has
        let tight = |r: [f64; 4], t: &Mat| {
            guides::around([(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])].map(|p| v.screen(textedit::map(t, p))))
        };
        let mut others = vec![v.fit];
        let mut moving = None;
        for (i, b) in found.boxes.iter().enumerate().filter(|(_, b)| !deleted(&self.edits, &b.calls)) {
            let r = tight(shown(&self.edits, b, v), &matrix_of(&self.edits, &b.calls));
            if self.drag == Some(i) {
                moving = Some(r);
            } else {
                others.push(r);
            }
        }
        for (k, n) in self.added.iter().enumerate() {
            let r = guides::around(rotate::quad(n, v));
            if self.drag_new == Some(k) {
                moving = Some(r);
            } else {
                others.push(r);
            }
        }
        let Some(moving) = moving else { return };
        let d = guides::snap(ctx, moving, &others, free);
        if d == Vec2::ZERO {
            return;
        }
        let to = (to.0 + f64::from(d.x / v.fit.width().max(1.0) * v.w_pt), to.1 + f64::from(d.y / v.fit.height().max(1.0) * v.h_pt));
        if let Some(n) = self.drag_new.and_then(|k| self.added.get_mut(k)) {
            n.at = to;
            rotate::keep_on(n, v);
        } else if let Some(b) = self.drag.and_then(|i| found.boxes.get(i)) {
            let mut pose = pose_of(&self.edits, b, v);
            (pose.dx, pose.dy) = to;
            put(&mut self.edits, b, &pose, v);
        }
    }
}

/// The id of the help button: its tooltip is all it does.
const HELP: usize = usize::MAX;
const FIND: usize = usize::MAX - 1;
const MATCH: usize = usize::MAX - 2;
const FILL_BLACK: usize = usize::MAX - 3;
const FILL_WHITE: usize = usize::MAX - 4;
const HELP_ROWS: [(&str, &[(&str, &str)]); 2] = [
    ("Mouse", &[("Drag", "Move a box (Shift: straight)"), ("Corner", "Scale"), ("Round handle", "Turn (Shift: 15\u{b0} steps)"), ("Double click", "Change words, or new text on bare page"), ("Wheel", "Zoom"), ("Ctrl while dragging", "No snapping"), ("Space + drag, middle button", "Move the page")]),
    ("Keyboard", &[("T", "New text under the pointer"), ("Arrows", "Move 1 pt (Shift: 10)"), ("Delete", "Remove the box"), ("Ctrl+Z, Ctrl+Y", "Undo, redo"), ("Enter", "Apply"), ("Esc", "Keep words, or leave the tool")]),
];

fn help_id() -> egui::Id {
    egui::Id::unique("textedit_help")
}

fn help_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<bool>(help_id())).unwrap_or(false)
}

/// The help panel, open until the help button, its close mark, Esc or a click outside it. Looks as the main help does (v9.66).
fn help_window(ctx: &egui::Context, toggle: bool) {
    let mut open = help_open(ctx) != toggle;
    if open {
        let mut close = false;
        let shown = egui::Window::new("Edit text help")
            .id(egui::Id::unique("textedit help window"))
            .order(egui::Order::Tooltip)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .frame(help::frame())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Edit text").font(theme::semibold(16.8)).color(theme::TEXT));
                    ui.add_space(160.0);
                    close |= help::close_button(ui);
                });
                for (title, rows) in HELP_ROWS {
                    ui.add_space(10.0);
                    ui.label(RichText::new(title).font(theme::semibold(11.2)).color(theme::MUTED));
                    ui.add_space(4.0);
                    egui::Grid::new(title).num_columns(2).spacing([14.0, 7.0]).show(ui, |ui| {
                        for (key, what) in rows {
                            help::kbd(ui, key);
                            ui.label(RichText::new(*what).font(theme::regular(13.0)).color(theme::MUTED));
                            ui.end_row();
                        }
                    });
                }
                ui.add_space(10.0);
                ui.label(RichText::new("Blue boxes are text, purple boxes pictures and drawings.").font(theme::regular(12.5)).color(theme::MUTED));
            });
        // a click outside closes (not the click that opened it: that one is `toggle`)
        let outside = !toggle && shown.is_some_and(|w| ctx.input(|i| i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|p| !w.response.rect.contains(p))));
        open = !close && !outside;
    }
    ctx.data_mut(|d| d.insert_temp(help_id(), open));
}

/// One line of the caption about the picked box.
fn describe(found: &Found, edits: &[BoxEdit], picked: Option<usize>, h_pt: f32) -> String {
    let Some(b) = picked.and_then(|i| found.boxes.get(i)) else {
        return format!("{} text boxes  \u{b7}  Click to select, double click to edit", found.boxes.iter().filter(|b| !picks::is_pic(b)).count());
    };
    if picks::is_pic(b) {
        return "Picture  \u{b7}  Drag to move, corner to scale, round handle to turn".to_owned();
    }
    // the words the box has now: the changed ones when the person changed them
    let words = slot(edits, &b.calls).and_then(|k| edits[k].text.as_deref()).unwrap_or(&b.text);
    let snippet: String = words.replace('\n', " ").chars().take(60).collect();
    let more = if words.chars().count() > 60 { "\u{2026}" } else { "" };
    let lock = b.lock.map(|why| format!("  \u{b7}  Not editable: {why}")).unwrap_or_default();
    format!("{} line{}  \u{b7}  {:.1} pt  \u{b7}  \u{201c}{snippet}{more}\u{201d}{lock}", b.lines, if b.lines == 1 { "" } else { "s" }, b.size * h_pt)
}

/// Draws the tool over the whole window for `item` (a PDF page) and handles it.
pub fn show(ctx: &egui::Context, thumbs: &mut Thumbs, _item: &Item, edit: &mut TextEdit) -> Outcome {
    let plain = edit.plain.clone();
    style::flush(ctx);
    let screen = ctx.content_rect();
    // the frame of every tool (v9.63): bars and panel stay where they are, the page lives in the room that is left, zoomed too
    let (fit0, zones) = chrome::tool_layout(ctx, plain.w, plain.h);
    let area = zones.area;
    match edit.start.take() {
        Some(Start::At(r)) => {
            edit.zoom.k = (r.width() / fit0.width().max(1.0)).clamp(ZOOM_MIN, ZOOM_MAX);
            edit.zoom.pan = r.center() - fit0.center();
        }
        Some(Start::Factor(k)) => edit.zoom.k = k.clamp(ZOOM_MIN, ZOOM_MAX),
        None => {}
    }
    let keys_free = edit.typing.is_none();
    let by = std::mem::replace(&mut edit.zoom_by, 1.0);
    edit.zoom.input(ctx, fit0, area, keys_free, by);
    let fit = edit.zoom.rect(fit0);
    let vis = fit.intersect(area);
    // the picture is the page with the edits made so far (a drag counts as one step, drawn again while it goes on)
    let busy = nudge::held(ctx) || edit.grip.is_some() || edit.drag.is_some() || edit.drag_new.is_some() || edit.spin.is_some() || edit.reds.drawing();
    let now = edit.snap();
    edit.hist.track(&now, busy);
    // a box in hand is drawn from its layer (v9.36); until the layer is there the page is drawn again (v9.34)
    let moving = edit.grip.is_some() || edit.drag.is_some() || edit.drag_new.is_some() || edit.spin.is_some();
    if edit.layers.as_ref().is_some_and(|l| !l.fits(&now)) {
        edit.layers = None;
    }
    if !(moving && edit.layers.as_ref().is_some_and(Layers::ready)) {
        // the box being typed is in the words field: the page shows spaces for it (its cover and erased patch stay)
        let mut shown = now.clone();
        if let Some(n) = edit.typing.as_ref().and_then(|t| t.which).and_then(|k| shown.added.get_mut(k)) {
            n.text = vec![" "; n.text.split('\n').count()].join("\n");
        }
        // so are the words of a page box being typed, as they were or as last kept: a line taken out in the field must
        // not stay on the page under it (v9.67)
        if let (Some(i), Load::Done(found)) = (edit.typing.as_ref().map(|t| t.i), &*lock(&edit.load)) {
            if let Some(b) = found.boxes.get(i) {
                remove_box(&mut shown.edits, &b.calls);
            }
        }
        if edit.typing.is_none() {
            edit.preview = None;
        }
        if edit.typing.is_some() && typed::view() == typed::REAL {
            // none yet in the first frame: the picture on screen stays
            if let Some(p) = &edit.preview {
                edit.live.update(&plain, p, thumbs);
            }
        } else {
            edit.live.update(&plain, &shown, thumbs);
        }
    }
    let (mut thumb, failed, undrawn) = edit.live.want(ctx, thumbs, fit, edit.layers.as_mut());
    if let Some(l) = edit.layers.as_mut() {
        l.build(ctx, thumbs, plain.w, plain.h);
    }
    // let go: the layer stays until the picture of the result is there
    if !moving && edit.layers.as_ref().is_some_and(|l| !l.ready() || edit.live.settled(&now, thumbs)) {
        edit.layers = None;
    }
    if let Some(back) = edit.layers.as_ref().and_then(|l| l.back(thumbs)) {
        thumb = Some(back);
    }
    if matches!(*lock(&edit.load), Load::Idle) {
        begin(ctx, &plain, &edit.load);
    }
    let (found, note) = match &*lock(&edit.load) {
        Load::Done(f) => (Some(f.clone()), String::new()),
        Load::Failed(e) => (None, e.clone()),
        Load::Idle | Load::Running => (None, "Reading the text\u{2026}".to_owned()),
    };

    let (lines, scan_note) = {
        let g = lock_scan(&edit.scan);
        let out = (if let Scan::Done(l) = &*g { Some(l.clone()) } else { None }, scan::note(&g));
        out
    };
    let reading = matches!(*lock_scan(&edit.scan), Scan::Running);
    let mut outcome = Outcome::Stay;
    let mut clicked = None;
    // where the looks of the typed words go (the panel, under its head), set when the frame is drawn
    let mut panel_at = (zones.panel.unwrap_or(area), area.top() + 90.0);
    egui::Area::new(Id::unique("text edit area")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::hover());
        // only the page room takes clicks and drags: the bars and the panel never act on the page
        let bg = ui.interact(area, ui.make_persistent_id("text edit page"), Sense::click_and_drag());
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(5, 7, 10, 250));
        stage::backdrop(&painter.with_clip_rect(area), rect, fit, thumb, failed);
        let clip = painter.with_clip_rect(vis);
        let over_area = painter.with_clip_rect(area);

        let mut caption = note;
        if let Some(found) = &found {
            let v = View { fit, w_pt: plain.w, h_pt: plain.h };
            let shift = ctx.input(|i| i.modifiers.shift);
            // none while something lies over the page (the help window): its pointer must not be the page's (v9.66)
            let hover = ctx.input(|i| i.pointer.hover_pos()).filter(|_| bg.contains_pointer() || bg.dragged());
            let under = hover.and_then(|p| hit(found, &edit.edits, p, &v));
            // the handles of the picked box, where the pointer can take them
            let picked_box = |edit: &TextEdit| edit.picked.and_then(|i| found.boxes.get(i).map(|b| (i, b))).filter(|(_, b)| editable(b, &edit.edits));
            let handles = picked_box(edit).map(|(_, b)| grips(shown(&edit.edits, b, &v), &matrix_of(&edit.edits, &b.calls), &v));
            // Space held (or the middle button) moves a zoomed page, even over a picture (v7.6)
            let hand = edit.zoom.zoomed() && edit.typing.is_none() && ctx.input(|i| i.key_down(Key::Space));
            let over_handle = hover.zip(handles.as_ref()).and_then(|(p, g)| handle_at(g, p)).filter(|_| !hand);
            let on_box = under.and_then(|i| found.boxes.get(i)).is_some_and(|b| editable(b, &edit.edits)) || hover.is_some_and(|p| edit.added.iter().any(|n| rotate::has(n, &v, p)));
            let corner = edit.spin.and_then(|s| s.grow.map(|g| g.corner)).or_else(|| hover.filter(|_| !hand && edit.spin.is_none()).and_then(|p| edit.on_corner(&v, p)));
            if let Some((k, n)) = corner.zip(edit.pick_new.and_then(|k| edit.added.get(k))) {
                ctx.set_cursor_icon(cursor::corner_icon(&rotate::quad(n, &v), k));
            } else if edit.spin.is_some() || (!hand && hover.is_some_and(|p| edit.on_turn(&v, p))) {
                if let Some(at) = hover.or_else(|| ctx.input(|i| i.pointer.latest_pos())) {
                    cursor::rotate(ctx, at);
                }
            } else if let Some(h) = edit.grip.map(|g| g.handle).or(over_handle) {
                if h == Handle::Turn {
                    if let Some(at) = hover.or_else(|| ctx.input(|i| i.pointer.latest_pos())) {
                        cursor::rotate(ctx, at);
                    }
                } else if let Some(g) = handles.as_ref() {
                    let k = edit.grip.map(|g| g.corner).or_else(|| hover.map(|p| cursor::nearest(g, p))).unwrap_or(0);
                    ctx.set_cursor_icon(cursor::corner_icon(&g.0, k));
                }
            } else if hand && hover.is_some_and(|p| area.contains(p)) {
                ctx.set_cursor_icon(if bg.dragged() { CursorIcon::Grabbing } else { CursorIcon::Grab });
            } else if edit.drag.is_some() || edit.drag_new.is_some() || (on_box && !edit.reds.on && !edit.adding) {
                ctx.set_cursor_icon(CursorIcon::Move);
            } else if edit.zoom.zoomed() && !edit.reds.on && !edit.adding && hover.is_some_and(|p| area.contains(p)) {
                ctx.set_cursor_icon(if bg.dragged() { CursorIcon::Grabbing } else { CursorIcon::Grab });
            }
            // press: a handle of the picked box, else the box under the pointer (a box that cannot be edited stays)
            redact::pointer(&mut edit.reds, &bg, ctx, &v);
            let plain_mode = !edit.reds.on;
            if bg.drag_started() && plain_mode {
                edit.grip = None;
                edit.drag = None;
                edit.drag_new = None;
                edit.spin = None;
                edit.pan = false;
                if hand {
                    edit.pan = true;
                } else if let Some(p) = ctx.input(|i| i.pointer.press_origin()) {
                    let taken = picked_box(edit).zip(handles.as_ref()).and_then(|((i, b), g)| handle_at(g, p).map(|h| (i, b, h)));
                    if edit.take_turn(&v, p) || edit.take_corner(&v, p) {
                        edit.picked = None;
                        edit.error = None;
                    } else if let Some((i, b, handle)) = taken {
                        let from = pose_of(&edit.edits, b, &v);
                        let (c, q) = (centre(b, &v), v.point(p));
                        let (rx, ry) = (q.0 - (c.0 + from.dx), q.1 - (c.1 + from.dy));
                        let start = if handle == Handle::Turn { ry.atan2(rx) } else { rx.hypot(ry) };
                        let corner = handles.as_ref().map_or(0, |g| cursor::nearest(g, p));
                        edit.grip = Some(Grip { handle, i, from, start, corner });
                        edit.error = None;
                    } else if let Some(k) = edit.added.iter().position(|n| rotate::has(n, &v, p)) {
                        // an added box moves with the pointer (E5)
                        edit.drag_new = Some(k);
                        edit.moved = (edit.added.get(k).map_or((0.0, 0.0), |n| n.at), (0.0, 0.0));
                        edit.pick_new = Some(k);
                        edit.picked = None;
                        edit.error = None;
                    } else {
                        let at = hit(found, &edit.edits, p, &v);
                        edit.drag = at.filter(|&i| found.boxes.get(i).is_some_and(|b| editable(b, &edit.edits)));
                        if edit.drag.is_some() {
                            edit.picked = edit.drag;
                            edit.pick_new = None;
                            let from = edit.drag.and_then(|i| found.boxes.get(i)).map(|b| pose_of(&edit.edits, b, &v));
                            edit.moved = (from.map_or((0.0, 0.0), |p| (p.dx, p.dy)), (0.0, 0.0));
                            edit.error = None;
                        }
                        edit.pan = edit.drag.is_none() && edit.zoom.zoomed() && !edit.adding;
                    }
                    edit.lift(&plain, found, &v);
                }
            }
            if bg.dragged() && plain_mode && edit.pan {
                edit.zoom.pan += bg.drag_delta();
            } else if bg.dragged_by(egui::PointerButton::Middle) && edit.zoom.zoomed() {
                edit.zoom.pan += bg.drag_delta();
            }
            if bg.dragged() && plain_mode && !edit.pan {
                if let (true, Some(p)) = (edit.spin.is_some(), bg.interact_pointer_pos()) {
                    edit.turn_to(&v, p, shift);
                } else if let Some((g, p)) = edit.grip.zip(bg.interact_pointer_pos()) {
                    if let Some(b) = found.boxes.get(g.i) {
                        let (c, q) = (centre(b, &v), v.point(p));
                        let (rx, ry) = (q.0 - (c.0 + g.from.dx), q.1 - (c.1 + g.from.dy));
                        let mut pose = g.from;
                        if g.handle == Handle::Scale {
                            if g.start > 1e-6 {
                                pose.scale = (g.from.scale * rx.hypot(ry) / g.start).clamp(MIN_SCALE, MAX_SCALE);
                            }
                        } else {
                            let mut turn = g.from.turn + (ry.atan2(rx) - g.start);
                            if shift {
                                let step = SNAP_DEG.to_radians();
                                turn = (turn / step).round() * step;
                            } else {
                                turn = magnet(turn);
                            }
                            pose.turn = wrap(turn);
                        }
                        put(&mut edit.edits, b, &pose, &v);
                    }
                } else if edit.drag.is_some() || edit.drag_new.is_some() {
                    let d = bg.drag_delta();
                    edit.moved.1 .0 += f64::from(d.x / fit.width().max(1.0) * v.w_pt);
                    edit.moved.1 .1 += f64::from(d.y / fit.height().max(1.0) * v.h_pt);
                    let (from, way) = (edit.moved.0, nudge::straight(edit.moved.1, shift));
                    let to = (from.0 + way.0, from.1 + way.1);
                    if let Some(n) = edit.drag_new.and_then(|k| edit.added.get_mut(k)) {
                        n.at = to;
                        rotate::keep_on(n, &v);
                    } else if let Some(b) = edit.drag.and_then(|i| found.boxes.get(i)) {
                        let mut pose = pose_of(&edit.edits, b, &v);
                        (pose.dx, pose.dy) = to;
                        put(&mut edit.edits, b, &pose, &v);
                    }
                    // alignment guides (v9.52): Ctrl moves freely, Shift keeps its straight line
                    if !ctx.input(|i| i.modifiers.command) {
                        let free = (!shift || way.0 != 0.0, !shift || way.1 != 0.0);
                        edit.align_drag(ctx, found, &v, to, free);
                    }
                }
            }
            let dbl_line = ctx.input(|i| i.pointer.interact_pos()).filter(|p| hit(found, &edit.edits, *p, &v).is_none()).and_then(|p| lines.as_ref().and_then(|ls| scan::line_at(ls, p, &v)));
            let dbl_new = ctx.input(|i| i.pointer.interact_pos()).and_then(|p| edit.added.iter().position(|n| rotate::has(n, &v, p)));
            if let (true, true, Some(k)) = (bg.double_clicked() && plain_mode, edit.typing.is_none(), dbl_new) {
                // E5: change the words of an added box
                let n = edit.added[k].clone();
                edit.pick_new = Some(k);
                edit.picked = None;
                edit.error = None;
                let (own, rgb) = n.rgb.map_or((false, [0, 0, 0]), |c| (true, c));
                edit.typing = Some(Typing { i: usize::MAX, buf: n.text, size: n.size as f32, align: n.align, own, rgb, bold: n.bold, italic: n.italic, family: n.family, at: Some(n.at), which: Some(k), wide: n.width as f32, cover: n.cover.is_some(), cover_rgb: n.cover.unwrap_or([255; 3]), erase: n.erase.map(|r| (r, true)), fresh: true, auto: !n.fixed });
            } else if let (true, true, Some(l)) = (bg.double_clicked() && plain_mode, edit.typing.is_none(), dbl_line.and_then(|k| lines.as_ref().and_then(|ls| ls.get(k)))) {
                // E6b2: change the words of a line the OCR reader found (a text box of the page under it comes first)
                edit.picked = None;
                edit.pick_new = None;
                edit.error = None;
                edit.typing = Some(scan::typing_for(l));
            } else if bg.double_clicked() && plain_mode && edit.typing.is_none() {
                let at = ctx.input(|i| i.pointer.interact_pos()).and_then(|p| hit(found, &edit.edits, p, &v));
                if let Some((i, b)) = at.and_then(|i| found.boxes.get(i).map(|b| (i, b))).filter(|(_, b)| editable(b, &edit.edits) && !picks::is_pic(b)) {
                    let old = slot(&edit.edits, &b.calls).map(|k| &edit.edits[k]).filter(|e| e.text.is_some());
                    let buf = old.and_then(|e| e.text.clone()).unwrap_or_else(|| b.text.clone());
                    let (size, align) = old.map_or((b.size * v.h_pt, b.align), |e| (e.size as f32, e.align));
                    let (own, rgb) = old.and_then(|e| e.rgb).map_or((false, [0, 0, 0]), |c| (true, c));
                    edit.picked = Some(i);
                    let (bold, italic, family) = old.map_or_else(|| { let (bold, italic) = typing::style_of(&b.font); (bold, italic, 0) }, |e| (e.bold, e.italic, e.family));
                    edit.typing = Some(Typing { i, buf, size, align, own, rgb, bold, italic, family, at: None, which: None, wide: 0.0, cover: false, cover_rgb: [255; 3], erase: None, fresh: true, auto: false });
                    edit.error = None;
                } else if let Some(p) = ctx.input(|i| i.pointer.interact_pos()).filter(|p| vis.contains(*p)) {
                    // a double click on bare page or on a picture: a new box there (v9.49)
                    if at.and_then(|i| found.boxes.get(i)).is_none_or(|b| picks::is_pic(b)) {
                        edit.new_box_at(v.point(p), plain.h);
                    }
                }
            }
            if bg.drag_stopped() {
                // one more frame: the picture of the result is asked for then
                ctx.request_repaint();
                edit.pan = false;
                edit.drag_new = None;
                edit.drag = None;
                edit.grip = None;
                edit.spin = None;
            }
            if bg.clicked() && plain_mode && !ctx.input(|i| i.pointer.interact_pos()).zip(handles.as_ref()).is_some_and(|(p, g)| handle_at(g, p).is_some()) && !ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| edit.on_turn(&v, p) || edit.on_corner(&v, p).is_some()) {
                let at = ctx.input(|i| i.pointer.interact_pos()).filter(|p| vis.contains(*p));
                if let (true, Some(p), true) = (edit.adding, at, edit.typing.is_none()) {
                    // E5: the click puts a new box here and opens the words field
                    edit.new_box_at(v.point(p), plain.h);
                } else if edit.adding {
                    // a click outside the page keeps waiting
                } else {
                    let new_hit = at.and_then(|p| edit.added.iter().position(|n| rotate::has(n, &v, p)));
                    edit.pick_new = new_hit;
                    edit.picked = if new_hit.is_some() { None } else { under };
                }
            }
            if edit.adding {
                ctx.set_cursor_icon(CursorIcon::Crosshair);
            }
            if let Some(l) = &edit.layers {
                l.draw(&clip, &edit.snap(), &v);
            }
            if let Some(ls) = lines.as_ref().filter(|_| !edit.black) {
                scan::draw(&clip, ls, hover.filter(|p| under.is_none() && vis.contains(*p)).and_then(|p| scan::line_at(ls, p, &v)), &v);
            }
            let typed = edit.typing.as_ref().and_then(|t| t.which);
            for (k, n) in edit.added.iter().enumerate().filter(|(k, _)| Some(*k) != typed) {
                rotate::draw(&clip, &over_area, n, edit.pick_new == Some(k), !edit.black && !edit.reds.on, &v);
            }
            // the box in the words field has no outline or handles of its own (its size is that of the old words)
            let in_field = edit.typing.as_ref().map(|t| t.i);
            for (i, b) in found.boxes.iter().enumerate().filter(|(i, _)| !edit.black && in_field != Some(*i)) {
                let t = matrix_of(&edit.edits, &b.calls);
                let q = quad(shown(&edit.edits, b, &v), &t, &v);
                let gone = deleted(&edit.edits, &b.calls);
                let changed = !textedit::is_identity(&t);
                let colour = if gone {
                    Color32::from_rgb(0xd0, 0x30, 0x30)
                } else if b.lock.is_some() {
                    Color32::from_rgb(0xd0, 0x80, 0x20)
                } else if picks::is_pic(b) {
                    Color32::from_rgb(0x90, 0x50, 0xd0)
                } else {
                    Color32::from_rgb(0x28, 0x78, 0xff)
                };
                let on = edit.picked == Some(i);
                if on || under == Some(i) {
                    clip.add(Shape::convex_polygon(q.to_vec(), colour.gamma_multiply(if on { 0.22 } else { 0.12 }), Stroke::NONE));
                }
                if changed || gone {
                    // where the text was: a faint outline (by design, kept quiet since v7.2)
                    let home = quad(bounds(b, &v), &textedit::IDENTITY, &v);
                    for k in 0..4 {
                        clip.line_segment([home[k], home[(k + 1) % 4]], Stroke::new(0.75, Color32::from_white_alpha(38)));
                    }
                }
                let line = Stroke::new(if on { 2.0 } else { 1.0 }, colour);
                for k in 0..4 {
                    clip.line_segment([q[k], q[(k + 1) % 4]], line);
                }
                if gone {
                    clip.line_segment([q[0], q[2]], Stroke::new(1.0, colour));
                    clip.line_segment([q[3], q[1]], Stroke::new(1.0, colour));
                }
            }
            // handles of the picked box, drawn from the edits as they are after this frame's drag
            if let Some((_, b)) = picked_box(edit).filter(|(i, _)| !edit.black && in_field != Some(*i)) {
                let (corners, turn) = grips(shown(&edit.edits, b, &v), &matrix_of(&edit.edits, &b.calls), &v);
                let top = corners[0].lerp(corners[1], 0.5);
                over_area.line_segment([top, turn], Stroke::new(1.0, theme::ACCENT));
                over_area.circle(turn, HANDLE * 0.6, Color32::WHITE, Stroke::new(1.0, theme::ACCENT));
                for c in corners {
                    over_area.rect(Rect::from_center_size(c, vec2(HANDLE, HANDLE)), 2.0, Color32::WHITE, Stroke::new(1.0, theme::ACCENT), StrokeKind::Outside);
                }
            }
            redact::draw(&clip, &edit.reds, &v);
            caption = describe(found, &edit.edits, edit.picked, plain.h);
            if let Some(note) = findfont::note(ctx, edit.picked) {
                caption = note;
            }
            if let Some(b) = edit.picked.and_then(|i| found.boxes.get(i)) {
                if deleted(&edit.edits, &b.calls) {
                    caption.push_str(" Deleted.");
                } else {
                    let p = pose_of(&edit.edits, b, &v);
                    if p.dx.hypot(p.dy) > 0.01 {
                        caption.push_str(" Moved.");
                    }
                    if (p.scale - 1.0).abs() > 0.0005 {
                        caption.push_str(&format!(" Scaled to {:.0}%.", p.scale * 100.0));
                    }
                    if p.turn.abs() > 0.0005 {
                        caption.push_str(&format!(" Turned {:.0}\u{b0}.", p.turn.to_degrees()));
                    }
                    if slot(&edit.edits, &b.calls).is_some_and(|k| edit.edits[k].text.is_some()) {
                        caption.push_str(" Words changed.");
                    }
                }
            }
            if found.hidden > 0 {
                caption.push_str(&format!(" {} hidden text runs not shown.", found.hidden));
            }
            if found.truncated {
                caption.push_str(" This page has more text than is read: some boxes are missing.");
            }
        }
        if !edit.added.is_empty() {
            caption.push_str(&format!(" {} new text box{}.", edit.added.len(), if edit.added.len() == 1 { "" } else { "es" }));
        }
        if undrawn {
            caption.push_str(" The page with these edits cannot be drawn here: Apply says why.");
        }
        caption.push_str(&scan_note);
        if edit.adding {
            caption = "Click the page where the new text goes. Esc stops.".to_owned();
        }
        if edit.reds.on {
            caption = redact::caption(&edit.reds);
        } else if !edit.reds.list.is_empty() {
            caption.push_str(&format!(" {} black box{} (the Black box tool changes them).", edit.reds.list.len(), if edit.reds.list.len() == 1 { "" } else { "es" }));
        }
        if edit.error.is_some() {
            caption = "Apply stopped. The reason is in the panel.".to_owned();
        }
        let pick = found.as_ref().and_then(|f| edit.picked.and_then(|i| f.boxes.get(i)));
        let can_edit = pick.is_some_and(|b| editable(b, &edit.edits));
        let has_edit = pick.is_some_and(|b| slot(&edit.edits, &b.calls).is_some());
        let black = edit.black;
        let apply_tip = if black { "Make the page with these boxes (Enter). What is under a box is removed from the file, or Apply stops and says why." } else { "Make the page with these edits (Enter). The original text stays in the file as hidden text." };
        // the frame: tabs, hint, zoom, the panel head (drawn over the page, after it)
        let zoom = ToolZoom { percent: format!("{:.0}%", edit.zoom.k * 100.0), can_out: edit.zoom.k > ZOOM_MIN + 1e-4, can_in: edit.zoom.k < ZOOM_MAX - 1e-4, can_fit: edit.zoom.changed() };
        let about = if black { "Draw boxes over what must not be seen." } else { "Change, move, scale or turn the text of the page, or add new text." };
        let (frame, strip_click) = chrome::tool_frame_zoom(ui, &zones, plain.name(), if black { 5 } else { 4 }, &caption, about, Some(zoom));
        if frame.leave {
            clicked = Some(CANCEL);
        }
        match strip_click {
            Some(StripAct::Out) => clicked = Some(ZOUT),
            Some(StripAct::In) => clicked = Some(ZIN),
            Some(StripAct::Fit) => clicked = Some(ZFIT),
            None => {}
        }
        let panel = frame.panel;
        panel_at = (panel, frame.y);
        // while words are typed the panel holds their looks (typing.rs) and Done / Cancel; else the sections and the foot
        if edit.typing.is_none() {
            let mut y = frame.y;
            if black {
                y = chrome::note(&painter, panel, y, "Apply removes what is under a box from the file: text, hidden text, pictures (painted in the box colour), lines and shapes, links. If it cannot do that for a page it stops and says why.");
            }
            if let Some(why) = &edit.error {
                y = chrome::note(&painter, panel, y, why);
            }
            let sec = |name: &str, y: f32| chrome::section(&painter, panel, y, name);
            let btn = |icon: Option<Glyph>, label: &'static str, tip: &'static str, role: Role, enabled: bool| PanelBtn { icon, label, tip, role, enabled };
            if !black {
                y = sec("Add", y);
                let add = btn(Some(Glyph::Text), "Add text", "Click the page where a new text box goes, then type its words (T)", Role::Secondary, found.is_some());
                let read = btn(Some(Glyph::Read), "Read text", "OCR, for scans only: reads words that are part of the picture (the OCR files: Export settings, OCR). Then double click a line to change its words.", Role::Secondary, found.is_some() && !reading);
                let (c, ny) = chrome::row_of(ui, panel, y, &[add, read]);
                match c {
                    Some(0) => clicked = Some(1),
                    Some(1) => clicked = Some(2),
                    _ => {}
                }
                y = ny;
            }
            if black {
                // one button per colour, the chosen one highlighted
                y = sec("Fill", y);
                let role = |on: bool| if on { Role::Primary } else { Role::Secondary };
                let white = edit.reds.shows_white();
                let dark = btn(None, "Blackout", "Black boxes: new ones and the picked one", role(!white), true);
                let light = btn(None, "Whiteout", "White boxes: new ones and the picked one", role(white), true);
                let (c, ny) = chrome::row_of(ui, panel, y, &[dark, light]);
                match c {
                    Some(0) => clicked = Some(FILL_BLACK),
                    Some(1) => clicked = Some(FILL_WHITE),
                    _ => {}
                }
                y = ny;
            }
            y = sec("Selected box", y);
            if black {
                let del = btn(Some(Glyph::Trash), "Delete box", "Remove the picked box (Delete)", Role::Danger, edit.reds.picked.is_some());
                let (c, ny) = chrome::row_of(ui, panel, y, &[del]);
                if c.is_some() {
                    clicked = Some(3);
                }
                y = ny;
            } else {
                let reset = btn(Some(Glyph::Reset), "Reset", "Put the picked box back where it was, at its size and turn", Role::Secondary, has_edit);
                let del = btn(Some(Glyph::Trash), "Delete box", "Hide the picked text box (Delete). The text stays in the file as invisible text. A new box you added is removed.", Role::Danger, can_edit || edit.pick_new.is_some());
                let (c, ny) = chrome::row_of(ui, panel, y, &[reset, del]);
                match c {
                    Some(0) => clicked = Some(4),
                    Some(1) => clicked = Some(3),
                    _ => {}
                }
                y = ny;
                y = sec("Font", y);
                let find = btn(None, "Find font", "Search the web for the picked font", Role::Secondary, edit.picked.is_some());
                let near = btn(None, "Match fonts", "Compare the picked words with the fonts installed on this PC", Role::Secondary, edit.picked.is_some());
                let (c, ny) = chrome::row_of(ui, panel, y, &[find, near]);
                match c {
                    Some(0) => clicked = Some(FIND),
                    Some(1) => clicked = Some(MATCH),
                    _ => {}
                }
                y = ny;
            }
            y = sec("History", y);
            let undo = btn(Some(Glyph::Undo), "", "Take back the last change (Ctrl+Z)", Role::Secondary, edit.hist.can_undo(&now));
            let redo = btn(Some(Glyph::Redo), "", "Do the change again that was taken back (Ctrl+Y or Ctrl+Shift+Z)", Role::Secondary, edit.hist.can_redo());
            let help = btn(Some(Glyph::Help), "", "Mouse and keyboard help", Role::Secondary, true);
            let (c, _) = chrome::row_of(ui, panel, y, &[undo, redo, help]);
            match c {
                Some(0) => clicked = Some(UNDO),
                Some(1) => clicked = Some(REDO),
                Some(2) => clicked = Some(HELP),
                _ => {}
            }
            match chrome::foot(ui, panel, apply_tip, true) {
                Some(true) => clicked = Some(0),
                Some(false) => clicked = Some(CANCEL),
                None => {}
            }
        }
    });
    // while the words are typed (also in the frame that ends it), Enter, Delete and Esc belong to the field
    let typing = edit.typing.is_some();
    if let Some(found) = &found {
        typing_ui(ctx, edit, found, &plain, fit, area, panel_at);
    }
    if let (Some(found), false) = (&found, typing) {
        edit.nudge(ctx, found, &View { fit, w_pt: plain.w, h_pt: plain.h });
    }
    // T: a new box under the pointer (v9.49); off the page it waits for a click, as the button does
    let free = !typing && !edit.black && !edit.reds.on && edit.drag.is_none() && edit.drag_new.is_none() && edit.grip.is_none() && edit.spin.is_none();
    if found.is_some() && free && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::T)) {
        // the letter itself must not end up in the field
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(s) if s.eq_ignore_ascii_case("t"))));
        match ctx.input(|i| i.pointer.hover_pos()).filter(|p| vis.contains(*p)) {
            Some(p) => edit.new_box_at(View { fit, w_pt: plain.w, h_pt: plain.h }.point(p), plain.h),
            None => edit.adding = true,
        }
        ctx.request_repaint();
    }
    // Esc closes the help first, not the tool
    if help_open(ctx) && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
        clicked = Some(HELP);
    }
    let (enter, del, esc) = ctx.input(|i| (i.key_pressed(Key::Enter) && !typing, i.key_pressed(Key::Delete) && !typing, i.key_pressed(Key::Escape) && !typing));
    let pick = found.as_ref().and_then(|f| edit.picked.and_then(|i| f.boxes.get(i)));
    if clicked == Some(1) {
        edit.adding = true;
        edit.error = None;
    }
    if clicked == Some(2) {
        edit.error = None;
        let v = View { fit, w_pt: plain.w, h_pt: plain.h };
        let have = found.as_ref().map_or_else(Vec::new, |f| f.boxes.iter().filter(|b| !picks::is_pic(b)).map(|b| bounds(b, &v)).collect());
        scan::begin(ctx, &plain, &edit.scan, have);
    }
    help_window(ctx, clicked == Some(HELP));
    if let (true, Some(b)) = (clicked == Some(FIND), pick.filter(|b| !picks::is_pic(b))) {
        findfont::start(ctx, edit.picked, &b.font);
    }
    if let (true, Some(b)) = (clicked == Some(MATCH), pick.filter(|b| !picks::is_pic(b))) {
        matchfont::start(ctx, edit.plain.clone(), edit.picked, [b.x0, b.y0, b.x1, b.y1], &b.text, b.lines);
    }
    if clicked == Some(ZOUT) {
        edit.zoom_by = 1.0 / STEP;
    } else if clicked == Some(ZIN) {
        edit.zoom_by = STEP;
    } else if clicked == Some(ZFIT) {
        edit.zoom = Zoom::default();
    }
    if clicked == Some(3) || del {
        if edit.reds.on {
            edit.reds.remove();
        } else if let Some(k) = edit.pick_new.filter(|k| *k < edit.added.len()) {
            edit.added.remove(k);
            edit.pick_new = None;
        } else if let Some(b) = pick.filter(|b| editable(b, &edit.edits)) {
            remove_box(&mut edit.edits, &b.calls);
        }
    }
    if let Some(id @ (FILL_BLACK | FILL_WHITE)) = clicked {
        edit.reds.fill(id == FILL_WHITE);
        ctx.request_repaint();
    }
    let keys = ctx.input(|i| (ctrl_key(i, Key::Z) && !i.modifiers.shift, (ctrl_key(i, Key::Z) && i.modifiers.shift) || ctrl_key(i, Key::Y)));
    // the words field has its own undo; a drag in progress is not a step yet
    if !busy && !typing {
        if clicked == Some(UNDO) || keys.0 {
            let at = edit.snap();
            if let Some(s) = edit.hist.back(&at) {
                edit.restore(s);
            }
        } else if clicked == Some(REDO) || keys.1 {
            let at = edit.snap();
            if let Some(s) = edit.hist.forward(&at) {
                edit.restore(s);
            }
        }
    }
    if clicked.is_some() || typing {
        ctx.request_repaint();
    }
    if clicked == Some(4) {
        if let Some(b) = pick {
            edit.edits.retain(|e| e.calls != b.calls);
        }
    }
    if clicked == Some(0) || (enter && clicked.is_none()) {
        let made = result(&edit.edits, &edit.added, &edit.reds.list);
        // the export would stop on edits it cannot write: refuse them here, with the reason
        match made.as_ref().map_or(Ok(()), |m| check(&plain, m)) {
            Ok(()) => {
                history::keep(made.as_ref(), &edit.hist);
                history::keep_plain(&plain, made.as_ref(), &edit.hist);
                outcome = Outcome::Apply(made);
            }
            Err(why) => edit.error = Some(why),
        }
    }
    if esc && edit.adding {
        edit.adding = false;
    } else if esc && edit.reds.on && !edit.black {
        edit.reds.on = false;
    } else if matches!(outcome, Outcome::Stay) && (clicked == Some(CANCEL) || esc) {
        outcome = Outcome::Close;
    }
    outcome
}
