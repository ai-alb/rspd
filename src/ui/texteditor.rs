//! Over 500 lines: pose handling and typing share one frame state; the split is its own slice (CLAUDE.md).
//! The Edit text tool of the page preview: the page with an outline round every text box the finder found. Click a box
//! to see its text and size, drag it to move it, drag a corner to scale it, drag the round handle to turn it (E2d),
//! Delete removes it, double click changes its words (E3c), Apply makes the edit a new page (E2c). Reflow comes later (E4).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eframe::egui::{self, pos2, vec2, Color32, CursorIcon, Id, Key, Order, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind};

use super::glyph::Glyph;
use super::look::Role;
use super::stage::{self, Btn};
use super::theme;
use crate::model::page::{Item, Page, PageSrc};
use crate::model::source::SourceKind;
use crate::textedit::{self, Align, BoxEdit, Found, Mat, NewBox, Pose, TextBox, TextEdits};
use crate::thumbs::Thumbs;

/// The words being typed in a box (double click).
#[derive(Clone)]
struct Typing {
    i: usize,
    buf: String,
    /// Font size in points and the alignment shown in the popup.
    size: f32,
    align: Align,
    /// Own colour: on or off, and the colour shown.
    own: bool,
    rgb: [u8; 3],
    /// Bold and italic toggles shown.
    bold: bool,
    italic: bool,
    /// Font family index (`textedit::FAMILY_NAMES`).
    family: u8,
    /// A new box (E5): where it goes, in page points. `None` = the words of box `i`.
    at: Option<(f64, f64)>,
    /// An added box being retyped: its index in `TextEdit::added`.
    which: Option<usize>,
    /// The field still has to take the focus.
    fresh: bool,
}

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
    /// The handle being dragged (scale or turn of the picked box).
    grip: Option<Grip>,
    /// The box whose words are being typed: index, the text so far, and whether the field still has to take the focus.
    typing: Option<Typing>,
    /// Why the last Apply was refused.
    error: Option<String>,
}

fn lock(m: &Mutex<Load>) -> MutexGuard<'_, Load> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl TextEdit {
    /// `None` unless the page is a PDF page.
    pub fn start(page: &Page) -> Option<Self> {
        if !matches!(page.src, PageSrc::Pdf { .. }) {
            return None;
        }
        // the page as stored, without its edits: the boxes are read from it and the edits are drawn over it
        let mut plain = stage::plain_page(page)?;
        Arc::get_mut(&mut plain)?.edits = None;
        let edits = page.edits.as_ref().map(|e| e.boxes.clone()).unwrap_or_default();
        let added = page.edits.as_ref().map(|e| e.added.clone()).unwrap_or_default();
        Some(Self { plain, load: Arc::new(Mutex::new(Load::Idle)), picked: None, edits, added, pick_new: None, adding: false, drag_new: None, drag: None, grip: None, typing: None, error: None })
    }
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

/// Where an added box sits on the screen (its lines counted by the line breaks of its words, wrapping not counted).
fn added_rect(n: &NewBox, v: &View) -> Rect {
    let lines = n.text.lines().count().max(1) as f64;
    let (a, b) = (v.screen(n.at), v.screen((n.at.0 + n.width, n.at.1 + lines * n.size * 1.2)));
    Rect::from_two_pos(a, b)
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
        None => edits.push(BoxEdit { calls: b.calls.clone(), t, keep: true, text: None, at: (0.0, 0.0), size: 0.0, width: 0.0, align: Align::Left, rgb: None, bold: false, italic: false, family: 0 }),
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
        None => edits.push(BoxEdit { calls: calls.to_vec(), t: textedit::IDENTITY, keep: false, text: None, at: (0.0, 0.0), size: 0.0, width: 0.0, align: Align::Left, rgb: None, bold: false, italic: false, family: 0 }),
    }
}

/// The edits that change something, `None` when there are none.
fn result(edits: &[BoxEdit], added: &[NewBox]) -> Option<Arc<TextEdits>> {
    let boxes: Vec<BoxEdit> = edits.iter().filter(|e| !e.keep || e.text.is_some() || !textedit::is_identity(&e.t)).cloned().collect();
    (!boxes.is_empty() || !added.is_empty()).then(|| Arc::new(TextEdits { boxes, added: added.to_vec() }))
}

/// Corners of box `b` under matrix `t`, on the screen: top left, top right, bottom right, bottom left.
fn quad(b: &TextBox, t: &Mat, v: &View) -> [Pos2; 4] {
    let (r, pad) = (bounds(b, v), v.pad());
    [(r[0] - pad, r[1] - pad), (r[2] + pad, r[1] - pad), (r[2] + pad, r[3] + pad), (r[0] - pad, r[3] + pad)].map(|p| v.screen(textedit::map(t, p)))
}

/// Does screen point `p` lie in box `b` under matrix `t`?
fn contains(b: &TextBox, t: &Mat, p: Pos2, v: &View) -> bool {
    let Some(q) = textedit::unmap(t, v.point(p)) else { return false };
    let (r, pad) = (bounds(b, v), v.pad());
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
            let r = bounds(b, v);
            contains(b, &t, p, v).then(|| (i, (r[2] - r[0]) * (r[3] - r[1]) * (t[0] * t[3] - t[1] * t[2]).abs()))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// The handles of a box on the screen: its four corners (scale) and the turn handle above the top edge.
fn grips(b: &TextBox, t: &Mat, v: &View) -> ([Pos2; 4], Pos2) {
    let q = quad(b, t, v);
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
    match crate::guard::run(|| textedit::edited_content(p, edits)) {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(why)) => Err(why.to_owned()),
        Err(e) => Err(format!("Could not check the edit: {e}")),
    }
}

/// What the person did this frame.
pub enum Outcome {
    Stay,
    Close,
    /// Apply: the edits of the page (`None` = none, the page as it is).
    Apply(Option<Arc<TextEdits>>),
}

/// The field over the box while its words are typed (double click): Ctrl+Enter or `Set words` keeps them, Esc or `Cancel` drops
/// them. The words are kept in the box's edit with its place and size (`BoxEdit::at`, `size`); the same text as the page's = no change.
fn typing_ui(ctx: &egui::Context, edit: &mut TextEdit, found: &Found, plain: &Page, fit: Rect) {
    let Some(Typing { i, mut buf, mut size, mut align, mut own, mut rgb, mut bold, mut italic, mut family, at, which, fresh }) = edit.typing.take() else { return };
    let b = found.boxes.get(i);
    let v = View { fit, w_pt: plain.w, h_pt: plain.h };
    let (left, right, top, rows) = match (b, at) {
        (Some(b), _) => {
            let q = quad(b, &matrix_of(&edit.edits, &b.calls), &v);
            let left = q.iter().map(|p| p.x).fold(f32::MAX, f32::min);
            let right = q.iter().map(|p| p.x).fold(f32::MIN, f32::max);
            let top = q.iter().map(|p| p.y).fold(f32::MAX, f32::min);
            (left, right, top, b.lines)
        }
        (None, Some(p)) => {
            let s = v.screen(p);
            (s.x, s.x + 260.0, s.y, 3)
        }
        (None, None) => return,
    };
    let (mut ok, mut cancel) = (false, false);
    egui::Area::new(Id::unique("text edit words")).order(Order::Tooltip).fixed_pos(pos2(left, top)).show(ctx, |ui| {
        egui::Frame::window(ui.style()).show(ui, |ui| {
            let field = ui.add(egui::TextEdit::multiline(&mut buf).desired_width((right - left).max(260.0)).desired_rows(rows.clamp(2, 12)));
            if fresh {
                field.request_focus();
            }
            ui.horizontal(|ui| {
                ok = ui.button("Set words").clicked();
                cancel = ui.button("Cancel").clicked();
                ui.add(egui::DragValue::new(&mut size).range(4.0..=400.0).speed(0.2).suffix(" pt"));
                for (a, label) in [(Align::Left, "Left"), (Align::Centre, "Centre"), (Align::Right, "Right")] {
                    ui.selectable_value(&mut align, a, label);
                }
                ui.toggle_value(&mut bold, RichText::new("B").strong());
                ui.toggle_value(&mut italic, RichText::new("I").italics());
                egui::ComboBox::from_id_salt("text edit family").selected_text(textedit::FAMILY_NAMES[usize::from(family.min(5))]).show_ui(ui, |ui| {
                    for (k, name) in textedit::FAMILY_NAMES.iter().enumerate() {
                        ui.selectable_value(&mut family, k as u8, *name);
                    }
                });
            });
            ui.horizontal(|ui| {
                ui.checkbox(&mut own, "Own colour");
                if own {
                    ui.color_edit_button_srgb(&mut rgb);
                }
            });
            ui.weak("Ctrl+Enter sets, Esc cancels. Lines wrap at the width of the box.");
        });
    });
    let (set, esc) = ctx.input(|i| (i.modifiers.command && i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    if (ok || set) && b.is_none() {
        // a new box (E5): empty words add nothing
        let text = buf.replace("\r\n", "\n");
        if let (Some(p), false) = (at, text.trim().is_empty()) {
            let (size, rgb) = (f64::from(size), own.then_some(rgb));
            if let Some(old) = which.and_then(|k| edit.added.get_mut(k)) {
                // retyped: the place and the width stay
                *old = NewBox { text, at: old.at, size, width: old.width, align, rgb, bold, italic, family };
                edit.pick_new = which;
            } else {
                let width = 200.0_f64.min((f64::from(v.w_pt) - p.0).max(20.0));
                edit.added.push(NewBox { text, at: p, size, width, align, rgb, bold, italic, family });
                edit.pick_new = Some(edit.added.len() - 1);
            }
        }
    } else if let (true, Some(b)) = (ok || set, b) {
        let text = buf.replace("\r\n", "\n");
        // a changed size or alignment counts even when the words are the same
        let same = text == b.text && (size - b.size * v.h_pt).abs() < 0.01 && align == Align::Left && !own && !bold && !italic && family == 0;
        let new = (!same).then_some(text);
        let r = bounds(b, &v);
        let (size, width, rgb) = (f64::from(size), r[2] - r[0], own.then_some(rgb));
        match slot(&edit.edits, &b.calls) {
            Some(k) => {
                let e = &mut edit.edits[k];
                e.text = new;
                e.at = (r[0], r[1]);
                e.size = size;
                e.width = width;
                e.align = align;
                e.rgb = rgb;
                e.bold = bold;
                e.italic = italic;
                e.family = family;
            }
            None => {
                if new.is_some() {
                    edit.edits.push(BoxEdit { calls: b.calls.clone(), t: textedit::IDENTITY, keep: true, text: new, at: (r[0], r[1]), size, width, align, rgb, bold, italic, family });
                }
            }
        }
    } else if !(cancel || esc) {
        edit.typing = Some(Typing { i, buf, size, align, own, rgb, bold, italic, family, at, which, fresh: false });
    }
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
            SourceKind::Pdf { pdf, .. } => pdf.pages().get(index).and_then(textedit::find),
            SourceKind::Image { .. } => None,
        });
        *lock(&load) = match answer {
            Ok(Some(found)) => Load::Done(Arc::new(found)),
            Ok(None) => Load::Failed("Could not read the text of this page.".to_owned()),
            Err(e) => Load::Failed(format!("Could not read the text of this page: {e}")),
        };
        again.request_repaint();
    });
}

/// One line of the caption about the picked box.
fn describe(found: &Found, picked: Option<usize>, h_pt: f32) -> String {
    let Some(b) = picked.and_then(|i| found.boxes.get(i)) else {
        return format!("Edit text: {} text boxes found. Click one to see it, double click to change its words, drag it to move it, a corner to scale it, the round handle to turn it (Shift: steps of 15\u{b0}). Delete removes it.", found.boxes.len());
    };
    let snippet: String = b.text.replace('\n', " ").chars().take(60).collect();
    let more = if b.text.chars().count() > 60 { "\u{2026}" } else { "" };
    let lock = b.lock.map(|why| format!(" Not editable: {why}.")).unwrap_or_default();
    format!("{} line{}, {:.1} pt: \u{201c}{snippet}{more}\u{201d}.{lock}", b.lines, if b.lines == 1 { "" } else { "s" }, b.size * h_pt)
}

/// Draws the tool over the whole window for `item` (a PDF page) and handles it.
pub fn show(ctx: &egui::Context, thumbs: &mut Thumbs, _item: &Item, edit: &mut TextEdit) -> Outcome {
    let plain = edit.plain.clone();
    let screen = ctx.content_rect();
    let (fit, cap_y) = stage::layout(ctx, plain.w, plain.h);
    let (thumb, failed) = stage::want_full(ctx, thumbs, &plain, fit);

    if matches!(*lock(&edit.load), Load::Idle) {
        begin(ctx, &plain, &edit.load);
    }
    let (found, note) = match &*lock(&edit.load) {
        Load::Done(f) => (Some(f.clone()), String::new()),
        Load::Failed(e) => (None, e.clone()),
        Load::Idle | Load::Running => (None, "Reading the text\u{2026}".to_owned()),
    };

    let mut outcome = Outcome::Stay;
    let mut clicked = None;
    egui::Area::new(Id::unique("text edit area")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let (rect, bg) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
        let painter = ui.painter().clone();
        stage::backdrop(&painter, rect, fit, thumb, failed);
        let clip = painter.with_clip_rect(fit);

        let mut caption = note;
        if let Some(found) = &found {
            let v = View { fit, w_pt: plain.w, h_pt: plain.h };
            let shift = ctx.input(|i| i.modifiers.shift);
            let hover = ctx.input(|i| i.pointer.hover_pos());
            let under = hover.and_then(|p| hit(found, &edit.edits, p, &v));
            // the handles of the picked box, where the pointer can take them
            let picked_box = |edit: &TextEdit| edit.picked.and_then(|i| found.boxes.get(i).map(|b| (i, b))).filter(|(_, b)| editable(b, &edit.edits));
            let handles = picked_box(edit).map(|(_, b)| grips(b, &matrix_of(&edit.edits, &b.calls), &v));
            let over_handle = hover.zip(handles.as_ref()).and_then(|(p, g)| handle_at(g, p));
            if let Some(h) = edit.grip.map(|g| g.handle).or(over_handle) {
                ctx.set_cursor_icon(if h == Handle::Turn { CursorIcon::Grab } else { CursorIcon::ResizeNwSe });
            }
            // press: a handle of the picked box, else the box under the pointer (a box that cannot be edited stays)
            if bg.drag_started() {
                edit.grip = None;
                edit.drag = None;
                edit.drag_new = None;
                if let Some(p) = ctx.input(|i| i.pointer.press_origin()) {
                    let taken = picked_box(edit).zip(handles.as_ref()).and_then(|((i, b), g)| handle_at(g, p).map(|h| (i, b, h)));
                    if let Some((i, b, handle)) = taken {
                        let from = pose_of(&edit.edits, b, &v);
                        let (c, q) = (centre(b, &v), v.point(p));
                        let (rx, ry) = (q.0 - (c.0 + from.dx), q.1 - (c.1 + from.dy));
                        let start = if handle == Handle::Turn { ry.atan2(rx) } else { rx.hypot(ry) };
                        edit.grip = Some(Grip { handle, i, from, start });
                        edit.error = None;
                    } else if let Some(k) = edit.added.iter().position(|n| added_rect(n, &v).contains(p)) {
                        // an added box moves with the pointer (E5)
                        edit.drag_new = Some(k);
                        edit.pick_new = Some(k);
                        edit.picked = None;
                        edit.error = None;
                    } else {
                        let at = hit(found, &edit.edits, p, &v);
                        edit.drag = at.filter(|&i| found.boxes.get(i).is_some_and(|b| editable(b, &edit.edits)));
                        if edit.drag.is_some() {
                            edit.picked = edit.drag;
                            edit.error = None;
                        }
                    }
                }
            }
            if bg.dragged() {
                if let Some((g, p)) = edit.grip.zip(bg.interact_pointer_pos()) {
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
                            }
                            pose.turn = wrap(turn);
                        }
                        put(&mut edit.edits, b, &pose, &v);
                    }
                } else if let Some(n) = edit.drag_new.and_then(|k| edit.added.get_mut(k)) {
                    let d = bg.drag_delta();
                    n.at.0 += f64::from(d.x / fit.width().max(1.0) * v.w_pt);
                    n.at.1 += f64::from(d.y / fit.height().max(1.0) * v.h_pt);
                } else if let Some(b) = edit.drag.and_then(|i| found.boxes.get(i)) {
                    let d = bg.drag_delta();
                    let mut pose = pose_of(&edit.edits, b, &v);
                    pose.dx += f64::from(d.x / fit.width().max(1.0) * v.w_pt);
                    pose.dy += f64::from(d.y / fit.height().max(1.0) * v.h_pt);
                    put(&mut edit.edits, b, &pose, &v);
                }
            }
            let dbl_new = ctx.input(|i| i.pointer.interact_pos()).and_then(|p| edit.added.iter().position(|n| added_rect(n, &v).contains(p)));
            if let (true, true, Some(k)) = (bg.double_clicked(), edit.typing.is_none(), dbl_new) {
                // E5: change the words of an added box
                let n = edit.added[k].clone();
                edit.pick_new = Some(k);
                edit.picked = None;
                edit.error = None;
                let (own, rgb) = n.rgb.map_or((false, [0, 0, 0]), |c| (true, c));
                edit.typing = Some(Typing { i: usize::MAX, buf: n.text, size: n.size as f32, align: n.align, own, rgb, bold: n.bold, italic: n.italic, family: n.family, at: Some(n.at), which: Some(k), fresh: true });
            } else if bg.double_clicked() && edit.typing.is_none() {
                let at = ctx.input(|i| i.pointer.interact_pos()).and_then(|p| hit(found, &edit.edits, p, &v));
                if let Some((i, b)) = at.and_then(|i| found.boxes.get(i).map(|b| (i, b))).filter(|(_, b)| editable(b, &edit.edits)) {
                    let old = slot(&edit.edits, &b.calls).map(|k| &edit.edits[k]).filter(|e| e.text.is_some());
                    let buf = old.and_then(|e| e.text.clone()).unwrap_or_else(|| b.text.clone());
                    let (size, align) = old.map_or((b.size * v.h_pt, Align::Left), |e| (e.size as f32, e.align));
                    let (own, rgb) = old.and_then(|e| e.rgb).map_or((false, [0, 0, 0]), |c| (true, c));
                    edit.picked = Some(i);
                    let (bold, italic, family) = old.map_or((false, false, 0), |e| (e.bold, e.italic, e.family));
                    edit.typing = Some(Typing { i, buf, size, align, own, rgb, bold, italic, family, at: None, which: None, fresh: true });
                    edit.error = None;
                }
            }
            if bg.drag_stopped() {
                edit.drag_new = None;
                edit.drag = None;
                edit.grip = None;
            }
            if bg.clicked() && !ctx.input(|i| i.pointer.interact_pos()).zip(handles.as_ref()).is_some_and(|(p, g)| handle_at(g, p).is_some()) {
                let at = ctx.input(|i| i.pointer.interact_pos()).filter(|p| fit.contains(*p));
                if let (true, Some(p), true) = (edit.adding, at, edit.typing.is_none()) {
                    // E5: the click puts a new box here and opens the words field
                    edit.adding = false;
                    edit.picked = None;
                    edit.error = None;
                    let size = 12.0_f32.min(plain.h * 0.5);
                    edit.typing = Some(Typing { i: usize::MAX, buf: String::new(), size, align: Align::Left, own: false, rgb: [0, 0, 0], bold: false, italic: false, family: 0, at: Some(v.point(p)), which: None, fresh: true });
                } else if edit.adding {
                    // a click outside the page keeps waiting
                } else {
                    let new_hit = at.and_then(|p| edit.added.iter().position(|n| added_rect(n, &v).contains(p)));
                    edit.pick_new = new_hit;
                    edit.picked = if new_hit.is_some() { None } else { under };
                }
            }
            if edit.adding {
                ctx.set_cursor_icon(CursorIcon::Crosshair);
            }
            for (k, n) in edit.added.iter().enumerate() {
                let r = added_rect(n, &v);
                let on = edit.pick_new == Some(k);
                let green = Color32::from_rgb(0x20, 0xa0, 0x50);
                if on {
                    clip.rect_filled(r, 0.0, green.gamma_multiply(0.2));
                }
                clip.rect_stroke(r, 0.0, Stroke::new(if on { 2.0 } else { 1.0 }, green), StrokeKind::Inside);
            }
            for (i, b) in found.boxes.iter().enumerate() {
                let t = matrix_of(&edit.edits, &b.calls);
                let q = quad(b, &t, &v);
                let gone = deleted(&edit.edits, &b.calls);
                let changed = !textedit::is_identity(&t);
                let colour = if gone {
                    Color32::from_rgb(0xd0, 0x30, 0x30)
                } else if b.lock.is_some() {
                    Color32::from_rgb(0xd0, 0x80, 0x20)
                } else {
                    Color32::from_rgb(0x28, 0x78, 0xff)
                };
                let on = edit.picked == Some(i);
                if on || under == Some(i) {
                    clip.add(Shape::convex_polygon(q.to_vec(), colour.gamma_multiply(if on { 0.22 } else { 0.12 }), Stroke::NONE));
                }
                if changed || gone {
                    // where the text was: a grey outline, and the page's picture of it stays until Apply
                    let home = quad(b, &textedit::IDENTITY, &v);
                    for k in 0..4 {
                        clip.line_segment([home[k], home[(k + 1) % 4]], Stroke::new(1.0, Color32::from_gray(140)));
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
            if let Some((_, b)) = picked_box(edit) {
                let (corners, turn) = grips(b, &matrix_of(&edit.edits, &b.calls), &v);
                let top = corners[0].lerp(corners[1], 0.5);
                painter.line_segment([top, turn], Stroke::new(1.0, theme::ACCENT));
                painter.circle(turn, HANDLE * 0.6, Color32::WHITE, Stroke::new(1.0, theme::ACCENT));
                for c in corners {
                    painter.rect(Rect::from_center_size(c, vec2(HANDLE, HANDLE)), 2.0, Color32::WHITE, Stroke::new(1.0, theme::ACCENT), StrokeKind::Outside);
                }
            }
            caption = describe(found, edit.picked, plain.h);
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
                        caption.push_str(" Words changed: shown after Apply.");
                    }
                }
            }
            if found.hidden > 0 {
                caption.push_str(&format!(" {} runs of hidden text (a scan's text layer) are not shown.", found.hidden));
            }
            if found.truncated {
                caption.push_str(" This page has more text than is read: some boxes are missing.");
            }
        }
        if !edit.added.is_empty() {
            caption.push_str(&format!(" {} new text box{}: shown after Apply.", edit.added.len(), if edit.added.len() == 1 { "" } else { "es" }));
        }
        if edit.adding {
            caption = "Click the page where the new text goes. Esc stops.".to_owned();
        }
        if let Some(why) = &edit.error {
            caption = why.clone();
        }
        stage::caption(&painter, screen, cap_y, caption);
        let pick = found.as_ref().and_then(|f| edit.picked.and_then(|i| f.boxes.get(i)));
        let can_edit = pick.is_some_and(|b| editable(b, &edit.edits));
        let has_edit = pick.is_some_and(|b| slot(&edit.edits, &b.calls).is_some());
        let row = [
            Btn { label: "Apply", icon: Some(Glyph::Check), tip: "Make the page with these edits (Enter). The original text stays in the file as hidden text.", role: Role::Primary, enabled: true },
            Btn { label: "Add text", icon: None, tip: "Click the page where a new text box goes, then type its words", role: Role::Secondary, enabled: found.is_some() },
            Btn { label: "Delete box", icon: None, tip: "Hide the picked text box (Delete). The text stays in the file as invisible text. A new box you added is removed.", role: Role::Danger, enabled: can_edit || edit.pick_new.is_some() },
            Btn { label: "Reset box", icon: None, tip: "Put the picked box back where it was, at its size and turn", role: Role::Secondary, enabled: has_edit },
            Btn { label: "Cancel", icon: Some(Glyph::X), tip: "Leave the text tool, nothing changes (Esc)", role: Role::Secondary, enabled: true },
        ];
        clicked = stage::button_row(ui, screen, cap_y, &row);
    });
    // while the words are typed (also in the frame that ends it), Enter, Delete and Esc belong to the field
    let typing = edit.typing.is_some();
    if let Some(found) = &found {
        typing_ui(ctx, edit, found, &plain, fit);
    }
    let (enter, del, esc) = ctx.input(|i| (i.key_pressed(Key::Enter) && !typing, i.key_pressed(Key::Delete) && !typing, i.key_pressed(Key::Escape) && !typing));
    let pick = found.as_ref().and_then(|f| edit.picked.and_then(|i| f.boxes.get(i)));
    if clicked == Some(1) {
        edit.adding = true;
        edit.error = None;
    }
    if clicked == Some(2) || del {
        if let Some(k) = edit.pick_new.filter(|k| *k < edit.added.len()) {
            edit.added.remove(k);
            edit.pick_new = None;
        } else if let Some(b) = pick.filter(|b| editable(b, &edit.edits)) {
            remove_box(&mut edit.edits, &b.calls);
        }
    }
    if clicked == Some(3) {
        if let Some(b) = pick {
            edit.edits.retain(|e| e.calls != b.calls);
        }
    }
    if clicked == Some(0) || (enter && clicked.is_none()) {
        let made = result(&edit.edits, &edit.added);
        // the export would stop on edits it cannot write: refuse them here, with the reason
        match made.as_ref().map_or(Ok(()), |m| check(&plain, m)) {
            Ok(()) => outcome = Outcome::Apply(made),
            Err(why) => edit.error = Some(why),
        }
    }
    if esc && edit.adding {
        edit.adding = false;
    } else if matches!(outcome, Outcome::Stay) && (clicked == Some(4) || esc) {
        outcome = Outcome::Close;
    }
    outcome
}
