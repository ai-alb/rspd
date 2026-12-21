//! Moving and resizing the shapes of the preview: drag a shape to move it, drag a handle of the picked one to resize it.

use eframe::egui::{Color32, Context, CursorIcon, Id, Painter, Pos2, Rect, Response, Stroke, StrokeKind};

use super::pvmarks;
use super::pvselect::point;
use super::theme;
use crate::model::mark::{self, Mark, Marks, MOVE};
use crate::model::page::Page;

/// Side of a handle on screen.
const HANDLE: f32 = 9.0;

/// The shape in hand: its place in the list, the handle, where the drag started.
#[derive(Clone, Copy)]
struct Grab {
    k: usize,
    handle: u8,
    from: Pos2,
}

fn id() -> Id {
    Id::unique("mark grab")
}

/// The handles of a shape on screen.
fn handles(m: &Mark, image: Rect, rot: u16) -> Vec<(u8, Pos2)> {
    if m.kind.is_line() {
        return m.boxes.first().map_or_else(Vec::new, |b| vec![(0, point(image, rot, b[0], b[1])), (1, point(image, rot, b[2], b[3]))]);
    }
    let b = mark::bounds(m);
    (0..9u8)
        .filter(|h| *h != 4)
        .map(|h| {
            let x = b[0] + (b[2] - b[0]) * f32::from(h % 3) / 2.0;
            let y = b[1] + (b[3] - b[1]) * f32::from(h / 3) / 2.0;
            (h, point(image, rot, x, y))
        })
        .collect()
}

/// How far the drag from `from` to the pointer goes, in page fractions.
fn delta(ctx: &Context, from: Pos2, image: Rect, rot: u16) -> Option<(f32, f32)> {
    let to = ctx.input(|i| i.pointer.latest_pos())?;
    let (a, b) = (pvmarks::fraction(from, image, rot), pvmarks::fraction(to, image, rot));
    Some((b.0 - a.0, b.1 - a.1))
}

/// The marks with the shape in hand where the pointer has it; `None` when nothing is in hand.
pub fn moving(ctx: &Context, page: &Page, image: Rect, rot: u16) -> Option<Marks> {
    let g: Grab = ctx.data(|d| d.get_temp(id()))?;
    let mut list = page.marks.as_deref()?.clone();
    let d = delta(ctx, g.from, image, rot)?;
    let m = list.get_mut(g.k)?;
    *m = mark::reshaped(m, g.handle, d);
    Some(Marks::new(list))
}

/// Draws the handles of the picked shape.
pub fn draw_handles(clip: &Painter, marks: &[Mark], picked: Option<usize>, image: Rect, rot: u16) {
    let Some(m) = picked.and_then(|k| marks.get(k)).filter(|m| m.kind.is_shape()) else { return };
    for (_, at) in handles(m, image, rot) {
        clip.rect(Rect::from_center_size(at, [HANDLE; 2].into()), 2.0, Color32::WHITE, Stroke::new(1.5, theme::ACCENT), StrokeKind::Inside);
    }
}

/// Once a frame. `drawing` = a shape tool is chosen: then only the picked shape and its handles can be taken, so a new
/// shape can be drawn over an old one. Returns (a shape is in hand, the new marks when it was let go).
pub fn drag(ctx: &Context, bg: &Response, page: &Page, picked: &mut Option<usize>, image: Rect, rot: u16, drawing: bool) -> (bool, Option<Option<Marks>>) {
    let marks = pvmarks::list(page);
    let shape = |k: usize| marks.get(k).filter(|m| m.kind.is_shape());
    let on_handle = |k: usize, p: Pos2| shape(k).and_then(|m| handles(m, image, rot).into_iter().find(|(_, at)| at.distance(p) <= HANDLE).map(|h| h.0));
    let take = |p: Pos2, picked: Option<usize>| {
        if let Some((k, h)) = picked.and_then(|k| on_handle(k, p).map(|h| (k, h))) {
            return Some((k, h));
        }
        let k = pvmarks::hit(marks, p, image, rot).filter(|k| shape(*k).is_some())?;
        (!drawing || picked == Some(k)).then_some((k, MOVE))
    };
    let mut held: Option<Grab> = ctx.data(|d| d.get_temp(id()));
    if held.is_none() {
        let over = ctx.input(|i| i.pointer.hover_pos()).filter(|p| bg.hovered() && image.contains(*p)).and_then(|p| take(p, *picked));
        if let Some((_, h)) = over {
            ctx.set_cursor_icon(if h == MOVE { CursorIcon::Move } else { CursorIcon::Crosshair });
        }
        if bg.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_pressed()) {
            if let Some(from) = ctx.input(|i| i.pointer.press_origin()).filter(|p| image.expand(HANDLE).contains(*p)) {
                if let Some((k, handle)) = take(from, *picked) {
                    *picked = Some(k);
                    held = Some(Grab { k, handle, from });
                    ctx.data_mut(|d| d.insert_temp(id(), Grab { k, handle, from }));
                }
            }
        }
    }
    let Some(g) = held else { return (false, None) };
    ctx.request_repaint();
    if ctx.input(|i| i.pointer.primary_down()) {
        return (true, None);
    }
    let far = ctx.input(|i| i.pointer.latest_pos()).is_some_and(|p| p.distance(g.from) > 1.0);
    let new = if far { moving(ctx, page, image, rot) } else { None };
    ctx.data_mut(|d| d.remove::<Grab>(id()));
    (true, new.map(Some))
}
