//! Auto-hide of the preview's panels (v9.92, both sides v9.93): a hidden panel is a thin strip at its edge of the window,
//! the pointer there opens it, and it closes a moment after the pointer left it.

use eframe::egui::{self, pos2, Rect};

use super::chrome::{PAGES_W, PANEL_W, STRIP_H, TOP_H};

/// Width of the strip that stands for a hidden panel.
pub const EDGE_W: f32 = 8.0;
/// Seconds the panel stays after the pointer left it.
const LINGER: f64 = 0.35;

/// Which panel.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The pages panel.
    Left,
    /// The panel with the page's facts.
    Right,
}

/// The strip of a hidden panel.
pub fn edge(screen: Rect, side: Side) -> Rect {
    let (x0, x1) = match side {
        Side::Left => (screen.left(), screen.left() + EDGE_W),
        Side::Right => (screen.right() - EDGE_W, screen.right()),
    };
    Rect::from_min_max(pos2(x0, screen.top() + TOP_H), pos2(x1, screen.bottom() - STRIP_H))
}

/// Once a frame for each panel: is it to be shown? `busy` keeps an open panel open (a drag that started in it).
pub fn open(ctx: &egui::Context, hide: bool, side: Side, busy: bool) -> bool {
    if !hide {
        return true;
    }
    let id = egui::Id::unique(("panel autohide", side == Side::Left));
    let seen = ctx.data(|d| d.get_temp::<f64>(id));
    let screen = ctx.content_rect();
    let (pointer, down, now) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.any_down(), i.time));
    let mut zone = edge(screen, side);
    if seen.is_some() {
        match side {
            Side::Left => zone.max.x = screen.left() + PAGES_W,
            Side::Right => zone.min.x = screen.right() - PANEL_W,
        }
    }
    // a drag that started on the page must not open it
    let over = pointer.is_some_and(|p| zone.contains(p)) && (seen.is_some() || !down);
    let held = seen.is_some() && (over || busy || egui::Popup::is_any_open(ctx));
    let last = if over || held { Some(now) } else { seen.filter(|t| now - t < LINGER) };
    match last {
        Some(t) => {
            ctx.data_mut(|d| d.insert_temp(id, t));
            if !over {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(LINGER));
            }
        }
        None => ctx.data_mut(|d| d.remove::<f64>(id)),
    }
    last.is_some()
}
