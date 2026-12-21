//! Black boxes in the text tool (redaction R1, design.md "Redaction plan"): drag on the page to draw one, click one and
//! press Delete to remove it. R1 draws the boxes, R2 (`export/redpass.rs`) cuts the text under them.

use super::*;
use crate::textedit::Redact;

/// Smallest box a drag makes, in page points (a click is not a box).
const MIN_SIDE: f64 = 2.0;

/// The mode and the boxes drawn so far.
#[derive(Clone, Default)]
pub(super) struct Reds {
    /// Black box mode: a drag on the page draws a box.
    pub on: bool,
    pub list: Vec<Redact>,
    pub picked: Option<usize>,
    /// New boxes are whiteout boxes.
    pub white: bool,
    /// Page point where the drag started, and where the pointer is now.
    from: Option<(f64, f64)>,
    now: (f64, f64),
    /// The picked box being moved or resized by a drag.
    act: Option<Act>,
}

/// A drag on the picked box: which box, how it was when the drag began, where the pointer was, and which edges follow the
/// pointer (left, right, top, bottom; all four = the box moves).
#[derive(Clone, Copy)]
struct Act {
    k: usize,
    from: Redact,
    start: (f64, f64),
    edges: [bool; 4],
}

impl Reds {
    pub fn with(list: Vec<Redact>) -> Self {
        Self { list, ..Self::default() }
    }

    /// True while a box is being drawn by a drag.
    pub fn drawing(&self) -> bool {
        self.from.is_some() || self.act.is_some()
    }

    /// Removes the picked box.
    pub fn remove(&mut self) {
        if let Some(k) = self.picked.filter(|k| *k < self.list.len()) {
            self.list.remove(k);
        }
        self.picked = None;
    }

    /// The colour chosen in the panel: of new boxes and of the picked one.
    pub fn fill(&mut self, white: bool) {
        self.white = white;
        if let Some(r) = self.picked.and_then(|k| self.list.get_mut(k)) {
            r.white = white;
        }
    }

    /// The colour the panel shows as chosen: the picked box's, else that of new boxes.
    pub fn shows_white(&self) -> bool {
        self.picked.and_then(|k| self.list.get(k)).map_or(self.white, |r| r.white)
    }

    /// The box being dragged now, as two page points.
    fn live(&self) -> Option<Redact> {
        self.from.map(|a| shape(a, self.now, self.white))
    }
}

fn shape(a: (f64, f64), b: (f64, f64), white: bool) -> Redact {
    Redact { at: (a.0.min(b.0), a.1.min(b.1)), w: (a.0 - b.0).abs(), h: (a.1 - b.1).abs(), white }
}

/// The eight handles of a box on the screen (corners, then edge middles) and the edges each one moves: left, right, top, bottom.
fn handles(r: &Redact, v: &View) -> [(Pos2, [bool; 4]); 8] {
    let (a, b) = (v.screen(r.at), v.screen((r.at.0 + r.w, r.at.1 + r.h)));
    let m = a.lerp(b, 0.5);
    [
        (a, [true, false, true, false]),
        (pos2(m.x, a.y), [false, false, true, false]),
        (pos2(b.x, a.y), [false, true, true, false]),
        (pos2(b.x, m.y), [false, true, false, false]),
        (b, [false, true, false, true]),
        (pos2(m.x, b.y), [false, false, false, true]),
        (pos2(a.x, b.y), [true, false, false, true]),
        (pos2(a.x, m.y), [true, false, false, false]),
    ]
}

/// What a press at screen point `p` takes of the picked box: a handle (resize) or the inside (move).
fn take(reds: &Reds, p: Pos2, v: &View) -> Option<(usize, Redact, [bool; 4])> {
    let (k, r) = reds.picked.and_then(|k| reds.list.get(k).map(|r| (k, *r)))?;
    if let Some((_, e)) = handles(&r, v).iter().find(|(c, _)| c.distance(p) <= GRAB) {
        return Some((k, r, *e));
    }
    contains(&r, v.point(p)).then_some((k, r, [true; 4]))
}

fn icon(e: [bool; 4]) -> CursorIcon {
    let (h, w) = (e[0] || e[1], e[2] || e[3]);
    match (h, w) {
        (true, true) if e.iter().all(|x| *x) => CursorIcon::Move,
        (true, true) if (e[0] && e[2]) || (e[1] && e[3]) => CursorIcon::ResizeNwSe,
        (true, true) => CursorIcon::ResizeNeSw,
        (true, false) => CursorIcon::ResizeHorizontal,
        _ => CursorIcon::ResizeVertical,
    }
}

fn contains(r: &Redact, q: (f64, f64)) -> bool {
    q.0 >= r.at.0 && q.0 <= r.at.0 + r.w && q.1 >= r.at.1 && q.1 <= r.at.1 + r.h
}

/// Drag draws a box, click picks one. Does nothing when the mode is off.
pub(super) fn pointer(reds: &mut Reds, bg: &egui::Response, ctx: &egui::Context, v: &View) {
    if !reds.on {
        return;
    }
    let hover = ctx.input(|i| i.pointer.hover_pos());
    if bg.contains_pointer() || bg.dragged() {
        ctx.set_cursor_icon(match (reds.act, hover.and_then(|p| take(reds, p, v))) {
            (Some(a), _) => icon(a.edges),
            (None, Some((_, _, e))) => icon(e),
            _ => CursorIcon::Crosshair,
        });
    }
    let clamp = |p: (f64, f64)| (p.0.clamp(0.0, f64::from(v.w_pt)), p.1.clamp(0.0, f64::from(v.h_pt)));
    if bg.drag_started() {
        let press = ctx.input(|i| i.pointer.press_origin());
        if let Some((k, from, edges)) = press.and_then(|p| take(reds, p, v)) {
            // a handle or the inside of the picked box: resize or move it
            reds.act = press.map(|p| Act { k, from, start: v.point(p), edges });
        } else {
            reds.from = press.map(|p| clamp(v.point(p)));
            reds.now = reds.from.unwrap_or((0.0, 0.0));
        }
    }
    if bg.dragged() {
        if let (Some(a), Some(p)) = (reds.act, bg.interact_pointer_pos()) {
            let q = v.point(p);
            let (w, h) = (f64::from(v.w_pt), f64::from(v.h_pt));
            let (mut dx, mut dy) = (q.0 - a.start.0, q.1 - a.start.1);
            if a.edges.iter().all(|e| *e) {
                // a moved box stays on the page
                dx = dx.clamp(-a.from.at.0, w - (a.from.at.0 + a.from.w));
                dy = dy.clamp(-a.from.at.1, h - (a.from.at.1 + a.from.h));
            }
            let (x0, x1) = (a.from.at.0 + if a.edges[0] { dx } else { 0.0 }, a.from.at.0 + a.from.w + if a.edges[1] { dx } else { 0.0 });
            let (y0, y1) = (a.from.at.1 + if a.edges[2] { dy } else { 0.0 }, a.from.at.1 + a.from.h + if a.edges[3] { dy } else { 0.0 });
            if let Some(r) = reds.list.get_mut(a.k) {
                *r = shape(clamp((x0, y0)), clamp((x1, y1)), r.white);
            }
        } else if let Some(p) = bg.interact_pointer_pos() {
            reds.now = clamp(v.point(p));
        }
    }
    if bg.drag_stopped() {
        if let Some(a) = reds.act.take() {
            // too small after the drag: the box stays as it was
            if let Some(r) = reds.list.get_mut(a.k).filter(|r| r.w < MIN_SIDE || r.h < MIN_SIDE) {
                *r = a.from;
            }
        } else if let Some(a) = reds.from.take() {
            let r = shape(a, reds.now, reds.white);
            if r.w >= MIN_SIDE && r.h >= MIN_SIDE {
                reds.list.push(r);
                reds.picked = Some(reds.list.len() - 1);
            }
        }
    }
    if bg.clicked() {
        if let Some(p) = ctx.input(|i| i.pointer.interact_pos()).filter(|p| v.fit.contains(*p)) {
            let q = v.point(p);
            reds.picked = reds.list.iter().rposition(|r| contains(r, q));
        }
    }
}

/// The see-through fill of a box on the screen.
fn shade(white: bool, alpha: u8) -> Color32 {
    if white { Color32::from_white_alpha(alpha) } else { Color32::from_black_alpha(alpha) }
}

/// Draws the boxes (black or white, the picked one with a red edge) and the one being dragged.
pub(super) fn draw(painter: &egui::Painter, reds: &Reds, v: &View) {
    let rect = |r: &Redact| Rect::from_two_pos(v.screen(r.at), v.screen((r.at.0 + r.w, r.at.1 + r.h)));
    for (k, r) in reds.list.iter().enumerate() {
        let on = reds.picked == Some(k);
        painter.rect_filled(rect(r), 0.0, shade(r.white, if on { 200 } else { 170 }));
        painter.rect_stroke(rect(r), 0.0, Stroke::new(if on { 2.0 } else { 1.0 }, Color32::from_rgb(0xd0, 0x30, 0x30)), StrokeKind::Outside);
    }
    if let Some(r) = reds.picked.and_then(|k| reds.list.get(k)) {
        for (c, _) in handles(r, v) {
            painter.rect(Rect::from_center_size(c, vec2(HANDLE, HANDLE)), 2.0, Color32::WHITE, Stroke::new(1.0, Color32::from_rgb(0xd0, 0x30, 0x30)), StrokeKind::Outside);
        }
    }
    if let Some(r) = reds.live() {
        painter.rect_filled(rect(&r), 0.0, shade(r.white, 120));
        painter.rect_stroke(rect(&r), 0.0, Stroke::new(1.0, Color32::from_rgb(0xd0, 0x30, 0x30)), StrokeKind::Outside);
    }
}

/// The caption line of the mode.
pub(super) fn caption(reds: &Reds) -> String {
    let n = reds.list.len();
    format!(
        "Drag on the page to draw a box. Click one to pick it, drag it to move it or a handle to resize it. {n} box{}.",
        if n == 1 { "" } else { "es" }
    )
}
