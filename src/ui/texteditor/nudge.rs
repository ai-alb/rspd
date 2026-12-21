//! Exact moves of the picked box (v9.42, as Acrobat): the arrow keys move it by 1 point (Shift: 10), and Shift keeps a
//! drag straight.

use eframe::egui::Modifiers;

use super::*;

const ARROWS: [(Key, f64, f64); 4] = [(Key::ArrowLeft, -1.0, 0.0), (Key::ArrowRight, 1.0, 0.0), (Key::ArrowUp, 0.0, -1.0), (Key::ArrowDown, 0.0, 1.0)];
/// Step with Shift held, points.
const BIG: f64 = 10.0;

/// An arrow key is down: the presses of a held key are one undo step.
pub(super) fn held(ctx: &egui::Context) -> bool {
    ctx.input(|i| ARROWS.iter().any(|a| i.key_down(a.0)))
}

/// With `shift`, only the longer of the two parts of the way `d` is kept.
pub(super) fn straight(d: (f64, f64), shift: bool) -> (f64, f64) {
    match (shift, d.0.abs() >= d.1.abs()) {
        (false, _) => d,
        (true, true) => (d.0, 0.0),
        (true, false) => (0.0, d.1),
    }
}

impl TextEdit {
    /// Moves the picked box by the arrow keys pressed in this frame.
    pub(super) fn nudge(&mut self, ctx: &egui::Context, found: &Found, v: &View) {
        if self.black || self.reds.on || self.adding || self.drag.is_some() || self.drag_new.is_some() || self.grip.is_some() || self.spin.is_some() {
            return;
        }
        let (mut dx, mut dy) = (0.0, 0.0);
        // Shift first: a plain key press would match it too
        ctx.input_mut(|i| {
            for (mods, step) in [(Modifiers::SHIFT, BIG), (Modifiers::NONE, 1.0)] {
                for (key, x, y) in ARROWS {
                    if i.consume_key(mods, key) {
                        dx += x * step;
                        dy += y * step;
                    }
                }
            }
        });
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        if let Some(n) = self.pick_new.and_then(|k| self.added.get_mut(k)) {
            n.at = (n.at.0 + dx, n.at.1 + dy);
            rotate::keep_on(n, v);
        } else if let Some(b) = self.picked.and_then(|i| found.boxes.get(i)).filter(|b| editable(b, &self.edits)) {
            let mut pose = pose_of(&self.edits, b, v);
            pose.dx += dx;
            pose.dy += dy;
            put(&mut self.edits, b, &pose, v);
        }
        ctx.request_repaint();
    }
}
