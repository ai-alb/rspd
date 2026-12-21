//! The side panel of the text tool (v9.38): the looks of the words stand at the right of the page, as in Acrobat, not in a
//! bar over the text. Its room is kept free all the time, so the page does not jump when the words field opens.

use eframe::egui::Align2;

use super::*;

/// Width of the panel's contents, and the room it takes at the right of the window.
pub(super) const WIDTH: f32 = 220.0;
const ROOM: f32 = WIDTH + 32.0;

/// Where the page must end.
pub(super) fn edge(screen: Rect) -> f32 {
    (screen.right() - ROOM).max(screen.left() + 100.0)
}

pub(super) fn corner(screen: Rect) -> Pos2 {
    pos2(edge(screen) + 8.0, screen.top() + 8.0)
}

/// The page box `fit` moved left, and made smaller if that is not enough, so that the panel does not cover it.
pub(super) fn clear_of(fit: Rect, screen: Rect) -> Rect {
    let over = fit.right() - edge(screen);
    if over <= 0.0 {
        return fit;
    }
    let free = (fit.left() - screen.left() - 4.0).max(0.0);
    let moved = fit.translate(vec2(-over.min(free), 0.0));
    let k = ((edge(screen) - moved.left()) / moved.width().max(1.0)).clamp(0.05, 1.0);
    Rect::from_center_size(pos2(moved.left() + moved.width() * k / 2.0, moved.center().y), moved.size() * k)
}

/// What the panel shows while no words are typed.
pub(super) fn idle(painter: &egui::Painter, screen: Rect) {
    let at = corner(screen);
    let r = Rect::from_min_size(at, vec2(WIDTH + 16.0, 76.0));
    painter.rect(r, 8.0, Color32::from_rgba_unmultiplied(255, 255, 255, 14), Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);
    painter.text(at + vec2(12.0, 12.0), Align2::LEFT_TOP, "Format text", theme::regular(15.0), Color32::WHITE);
    painter.text(at + vec2(12.0, 40.0), Align2::LEFT_TOP, "Double click a text box.", theme::regular(13.0), Color32::from_gray(170));
}
