//! The angle slider of the straighten tool (v9.45): a thin track filled from 0 to a round knob, a tick every 5 degrees.
//! Drag or click sets the angle in steps of 0.05, a double click puts it back to 0, the arrow keys step it while it has
//! the focus (Shift: 1 degree).

use eframe::egui::{self, pos2, vec2, Color32, EventFilter, Key, Modifiers, Rect, Sense, Stroke};

use super::theme;

/// Radius of the knob and space between two ticks, points and degrees.
const KNOB: f32 = 8.0;
const TICK: f32 = 5.0;
const STEP: f32 = 0.05;

/// Draws the slider of `width` points at the cursor of `ui`, for an angle of `-max` to `max` degrees.
pub fn angle(ui: &mut egui::Ui, angle: &mut f32, max: f32, width: f32) {
    let (rect, response) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click_and_drag());
    let response = response.on_hover_text("Drag to turn. Double click: 0. Arrow keys after a click: fine steps.");
    let (left, right, y) = (rect.left() + KNOB, rect.right() - KNOB, rect.center().y);
    let x_of = |a: f32| left + (a + max) / (2.0 * max) * (right - left);
    let before = *angle;
    if response.clicked() || response.drag_started() {
        response.request_focus();
    }
    if response.double_clicked() {
        *angle = 0.0;
    } else if let Some(p) = response.interact_pointer_pos().filter(|_| response.clicked() || response.dragged()) {
        *angle = (p.x - left) / (right - left).max(1.0) * 2.0 * max - max;
    }
    if response.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(response.id, EventFilter { horizontal_arrows: true, ..Default::default() }));
        ui.input_mut(|i| {
            // Shift first: a plain key press would match it too
            for (mods, step) in [(Modifiers::SHIFT, 1.0), (Modifiers::NONE, STEP)] {
                for (key, sign) in [(Key::ArrowLeft, -1.0), (Key::ArrowRight, 1.0)] {
                    if i.consume_key(mods, key) {
                        *angle += sign * step;
                    }
                }
            }
        });
    }
    if *angle != before {
        *angle = ((*angle / STEP).round() * STEP).clamp(-max, max);
    }
    let painter = ui.painter();
    let mut tick = -(max / TICK).floor() * TICK;
    while tick <= max {
        let (half, colour) = if tick.abs() < 0.01 { (10.0, theme::TEXT) } else { (5.0, theme::MUTED) };
        painter.line_segment([pos2(x_of(tick), y - half), pos2(x_of(tick), y + half)], Stroke::new(1.0, colour));
        tick += TICK;
    }
    painter.rect_filled(Rect::from_min_max(pos2(left, y - 2.0), pos2(right, y + 2.0)), 2.0, theme::LINE2);
    let (zero, at) = (x_of(0.0), x_of(angle.clamp(-max, max)));
    painter.rect_filled(Rect::from_min_max(pos2(zero.min(at), y - 2.0), pos2(zero.max(at), y + 2.0)), 0.0, theme::ACCENT);
    let ring = if response.hovered() || response.has_focus() { 3.0 } else { 2.0 };
    painter.circle(pos2(at, y), KNOB, Color32::WHITE, Stroke::new(ring, theme::ACCENT));
}
