//! Mouse state for moving pages and for the marquee, and how both are drawn.
//! Html: drop bar CSS 134-140, marquee CSS 220-221, marquee code 691-721, autoscroll 712-713.

use eframe::egui::{self, vec2, Painter, Rect, Stroke, StrokeKind, Vec2};

use super::theme;
use crate::model::edit::Side;

/// Pointer this close to the top or bottom of the view scrolls the grid (html 50 px).
const EDGE: f32 = 50.0;
/// Scroll speed in points per second (html 18 px every 30 ms).
const SPEED: f32 = 600.0;

/// A card being dragged (html `dragFrom`) and the card the pointer is over now.
pub struct Drag {
    pub from: usize,
    pub over: Option<usize>,
}

/// A marquee in progress (html `sx`, `sy`, `base`, `additive`).
pub struct Marquee {
    /// Where it began, relative to the top left of the grid, so scrolling moves it with the cards.
    pub start: Vec2,
    /// Selection at the start (only with Ctrl or Shift held: the pages selected then stay selected), one flag per page.
    pub base: Vec<bool>,
    /// The button is up: the last result is out, the grid drops this on the next frame.
    pub released: bool,
}

/// What the mouse is doing in the grid. At most one of the two is set.
#[derive(Default)]
pub struct Mouse {
    pub drag: Option<Drag>,
    pub marquee: Option<Marquee>,
}

/// Scrolls the grid while the pointer is within `EDGE` of the top or bottom of `view`.
pub fn autoscroll(ui: &egui::Ui, pointer_y: f32, view: Rect) {
    let dir = if pointer_y < view.top() + EDGE {
        -1.0
    } else if pointer_y > view.bottom() - EDGE {
        1.0
    } else {
        0.0
    };
    if dir != 0.0 {
        let dt = ui.input(|i| i.stable_dt).min(0.05);
        // a negative delta moves the content up, so the view goes down
        ui.scroll_with_delta(vec2(0.0, -dir * SPEED * dt));
        ui.ctx().request_repaint();
    }
}

/// The bar in the gap where the dragged pages will land (html `li.dropL::before`, `li.dropR::after`):
/// 5 px wide, 3 px taller than the card on both ends, 9 px outside the card edge, ring in the page colour, glow.
pub fn drop_bar(painter: &Painter, card: Rect, side: Side) {
    let x = match side {
        Side::Before => card.left() - 9.0,
        Side::After => card.right() + 4.0,
    };
    let bar = Rect::from_min_max(egui::pos2(x, card.top() - 3.0), egui::pos2(x + 5.0, card.bottom() + 3.0));
    for (grow, opacity) in [(10.0, 0.05), (8.0, 0.08), (6.0, 0.12), (4.0, 0.18)] {
        painter.rect_filled(bar.expand(grow), 3.0 + grow, theme::fade(theme::ACCENT_TEXT, opacity));
    }
    painter.rect_filled(bar.expand(2.0), 5.0, theme::BG);
    painter.rect_filled(bar, 3.0, theme::ACCENT_TEXT);
}

/// The marquee box (html `#marquee`): 1 px border, accent at 20 %, 3 px corners.
pub fn marquee_box(painter: &Painter, rect: Rect) {
    painter.rect(rect, 3.0, theme::fade(theme::ACCENT, 0.2), Stroke::new(1.0, theme::ACCENT_TEXT), StrokeKind::Inside);
}

/// Dimming of the cards that are being dragged (html `li.drag`: opacity .4).
pub const DRAG_OPACITY: f32 = 0.4;
