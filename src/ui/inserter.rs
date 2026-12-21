//! Insert a blank page between two pages, as Acrobat does: the pointer in the gap shows a dotted line with a blue plus.

use eframe::egui::{vec2, Color32, CursorIcon, Id, Painter, Pos2, Rect, Sense, Stroke, Ui};

use super::theme;

/// Radius of the plus button.
pub const R: f32 = 9.0;

/// The gap along the line `a` to `b` (`salt` tells the gaps apart). True when its plus was clicked.
pub fn gap(ui: &Ui, painter: &Painter, a: Pos2, b: Pos2, salt: (&str, usize, bool)) -> bool {
    let area = Rect::from_two_pos(a, b).expand(R);
    let response = ui.interact(area, Id::unique(("insert blank", salt)), Sense::click());
    if !response.hovered() {
        return false;
    }
    let along = b - a;
    let dots = (along.length() / 5.0).floor() as u32;
    for i in 0..=dots {
        painter.circle_filled(a + along * (i as f32 / dots.max(1) as f32), 1.0, theme::ACCENT_TEXT);
    }
    let c = a + along / 2.0;
    painter.circle_filled(c, R, theme::ACCENT);
    for arm in [vec2(4.5, 0.0), vec2(0.0, 4.5)] {
        painter.line_segment([c - arm, c + arm], Stroke::new(2.0, Color32::WHITE));
    }
    let clicked = response.clicked();
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Insert a blank page here");
    clicked
}
