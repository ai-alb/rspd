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
    /// Page point where the drag started, and where the pointer is now.
    from: Option<(f64, f64)>,
    now: (f64, f64),
}

impl Reds {
    pub fn with(list: Vec<Redact>) -> Self {
        Self { list, ..Self::default() }
    }

    /// True while a box is being drawn by a drag.
    pub fn drawing(&self) -> bool {
        self.from.is_some()
    }

    /// Removes the picked box.
    pub fn remove(&mut self) {
        if let Some(k) = self.picked.filter(|k| *k < self.list.len()) {
            self.list.remove(k);
        }
        self.picked = None;
    }

    /// The box being dragged now, as two page points.
    fn live(&self) -> Option<Redact> {
        self.from.map(|a| shape(a, self.now))
    }
}

fn shape(a: (f64, f64), b: (f64, f64)) -> Redact {
    Redact { at: (a.0.min(b.0), a.1.min(b.1)), w: (a.0 - b.0).abs(), h: (a.1 - b.1).abs() }
}

fn contains(r: &Redact, q: (f64, f64)) -> bool {
    q.0 >= r.at.0 && q.0 <= r.at.0 + r.w && q.1 >= r.at.1 && q.1 <= r.at.1 + r.h
}

/// Drag draws a box, click picks one. Does nothing when the mode is off.
pub(super) fn pointer(reds: &mut Reds, bg: &egui::Response, ctx: &egui::Context, v: &View) {
    if !reds.on {
        return;
    }
    ctx.set_cursor_icon(CursorIcon::Crosshair);
    let clamp = |p: (f64, f64)| (p.0.clamp(0.0, f64::from(v.w_pt)), p.1.clamp(0.0, f64::from(v.h_pt)));
    if bg.drag_started() {
        reds.from = ctx.input(|i| i.pointer.press_origin()).map(|p| clamp(v.point(p)));
        reds.now = reds.from.unwrap_or((0.0, 0.0));
    }
    if bg.dragged() {
        if let Some(p) = bg.interact_pointer_pos() {
            reds.now = clamp(v.point(p));
        }
    }
    if bg.drag_stopped() {
        if let Some(a) = reds.from.take() {
            let r = shape(a, reds.now);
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

/// Draws the boxes (dark, the picked one with a red edge) and the one being dragged.
pub(super) fn draw(painter: &egui::Painter, reds: &Reds, v: &View) {
    let rect = |r: &Redact| Rect::from_two_pos(v.screen(r.at), v.screen((r.at.0 + r.w, r.at.1 + r.h)));
    for (k, r) in reds.list.iter().enumerate() {
        let on = reds.picked == Some(k);
        painter.rect_filled(rect(r), 0.0, Color32::from_black_alpha(if on { 200 } else { 170 }));
        painter.rect_stroke(rect(r), 0.0, Stroke::new(if on { 2.0 } else { 1.0 }, Color32::from_rgb(0xd0, 0x30, 0x30)), StrokeKind::Outside);
    }
    if let Some(r) = reds.live() {
        painter.rect_filled(rect(&r), 0.0, Color32::from_black_alpha(120));
        painter.rect_stroke(rect(&r), 0.0, Stroke::new(1.0, Color32::from_rgb(0xd0, 0x30, 0x30)), StrokeKind::Outside);
    }
}

/// The caption line of the mode.
pub(super) fn caption(reds: &Reds) -> String {
    let n = reds.list.len();
    format!(
        "Black box: drag on the page to draw one, click one and press Delete to remove it. {n} box{}. Apply removes what is under a box from the file: text, hidden text, pictures (painted black), lines and shapes, links. If it cannot do that for a page it stops and says why.",
        if n == 1 { "" } else { "es" }
    )
}
