//! Mouse state for moving pages and for the marquee, and how both are drawn.
//! Html: marquee CSS 220-221, marquee code 691-721, autoscroll 712-713.

use std::collections::HashMap;

use eframe::egui::{self, vec2, Painter, Pos2, Rect, Stroke, StrokeKind, Vec2};

use super::theme;

/// Pointer this close to the top or bottom of the view scrolls the grid (html 50 px).
const EDGE: f32 = 50.0;
/// How fast cards slide to their place: the gap closes by 1 - e^-SLIDE per second (about 0.12 s to settle).
pub const SLIDE: f32 = 24.0;
/// Scroll speed in points per second (html 18 px every 30 ms).
const SPEED: f32 = 600.0;

/// A card being dragged (html `dragFrom`) and the card the pointer is over now.
pub struct Drag {
    /// The page held: `from` follows it when the list changes under the pointer (keys, files still being added).
    pub page: u64,
    pub from: usize,
    pub over: Option<usize>,
    /// Where the pointer took hold of the card, from the card's top left: the ghost keeps this offset.
    pub grab: Vec2,
    /// Where each card is drawn now (by page id, from the top left of the grid): they slide to their place.
    pub pos: HashMap<u64, Vec2>,
}

/// A marquee in progress (html `sx`, `sy`, `base`, `additive`).
pub struct Marquee {
    /// Where it began, relative to the top left of the grid, so scrolling moves it with the cards.
    pub start: Vec2,
    /// Selection at the start (only with Ctrl or Shift held: the pages selected then stay selected), one flag per page.
    pub base: Vec<bool>,
    /// The pages (ids, in order) `base` belongs to: the marquee ends when the list changes.
    pub ids: Vec<u64>,
    /// The button is up: the last result is out, the grid drops this on the next frame.
    pub released: bool,
}

impl Mouse {
    /// Call before the grid uses the list: a held page is found again by its id, a gone one ends the drag; a marquee
    /// ends when the list is not the one it began on.
    pub fn follow_list(&mut self, ids: impl Iterator<Item = u64> + Clone) {
        if let Some(d) = &mut self.drag {
            let len = ids.clone().count();
            match ids.clone().position(|id| id == d.page) {
                Some(at) => {
                    d.from = at;
                    d.over = d.over.filter(|&to| to < len);
                }
                None => self.drag = None,
            }
        }
        if self.marquee.as_ref().is_some_and(|mq| !mq.ids.iter().copied().eq(ids)) {
            self.marquee = None;
        }
    }
}

/// What the mouse is doing in the grid. At most one of the two is set.
#[derive(Default)]
pub struct Mouse {
    pub drag: Option<Drag>,
    pub marquee: Option<Marquee>,
    /// The button strip shown last frame: its page and the area that keeps it open.
    pub strip: Option<(u64, Rect)>,
    /// Page just moved by Alt + arrows while a strip showed: it has the strip. With the pointer's place then
    /// (`None` = not seen by the grid yet).
    pub follow: Option<(u64, Option<Pos2>)>,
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

/// The marquee box (html `#marquee`): 1 px border, accent at 20 %, 3 px corners.
pub fn marquee_box(painter: &Painter, rect: Rect) {
    painter.rect(rect, 3.0, theme::fade(theme::ACCENT, 0.2), Stroke::new(1.0, theme::ACCENT_TEXT), StrokeKind::Inside);
}

/// Dimming of the cards that are being dragged (html `li.drag`: opacity .4): they stay as the place holder.
pub const DRAG_OPACITY: f32 = 0.4;
