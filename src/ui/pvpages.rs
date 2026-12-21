//! The pages panel at the left of the preview (v9.93, like Acrobat): every card as a small page. A click opens it, a drag
//! moves it, the buttons on the page under the pointer turn or delete it, the plus between two pages adds a blank one.
//! The changes themselves are made by the app (`app/preview.rs`), one undo step each.

use eframe::egui::scroll_area::{ScrollArea, ScrollSource};
use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, Id, Rect, Sense, Stroke, StrokeKind, Ui, UiBuilder};

use super::glyph::Glyph;
use super::grid::draw_thumb;
use super::inserter;
use super::look::{self, Role};
use super::theme;
use crate::model::page::{Item, PageSrc};
use crate::thumbs::{bucket, Thumbs};

/// Height of one card: the page, its number and the gap.
const ROW_H: f32 = 172.0;
/// The box the page is fitted in.
const BOX_W: f32 = 112.0;
const BOX_H: f32 = 140.0;
/// Side of a button on a page.
const BTN: f32 = 30.0;
/// A drag this close to the top or bottom of the list scrolls it.
const EDGE: f32 = 36.0;

/// What the person asked for.
#[derive(Clone, Copy)]
pub enum Act {
    Open(usize),
    /// Card `.0` goes to position `.1`.
    Move(usize, usize),
    /// Card `.0` turns by `.1` quarter turns clockwise.
    Rotate(usize, u16),
    Delete(usize),
    /// A blank page at this position.
    Insert(usize),
}

fn drag_id() -> Id {
    Id::unique("preview pages drag")
}

/// Is a page being dragged in the panel? (auto-hide keeps it open then)
pub fn dragging(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<usize>(drag_id())).is_some()
}

/// The position a card dragged from `from` gets when dropped in the gap `slot` (0 = before the first card).
fn target(from: usize, slot: usize) -> usize {
    if slot > from {
        slot - 1
    } else {
        slot
    }
}

/// The page of `item`, as large as fits in the box, on white.
fn page_rect(item: &Item, area: Rect) -> Rect {
    let turned = item.rot % 180 == 90;
    let (w, h) = if turned { (item.page.h, item.page.w) } else { (item.page.w, item.page.h) };
    let (w, h) = (w.max(1.0), h.max(1.0));
    let k = (area.width() / w).min(area.height() / h);
    Rect::from_center_size(area.center(), vec2(w * k, h * k))
}

/// Draws the panel. `open` = the card the preview shows.
pub fn show(ui: &mut Ui, panel: Rect, thumbs: &mut Thumbs, items: &[Item], open: usize) -> Option<Act> {
    let mut out = None;
    let list = Rect::from_min_max(panel.min, pos2(panel.right() - 1.0, panel.bottom()));
    let drag_id = drag_id();
    let seen_id = Id::unique("preview pages open");
    let dragging: Option<usize> = ui.data(|d| d.get_temp::<usize>(drag_id)).filter(|i| *i < items.len());
    // the list follows the open page when it changes
    let follow = ui.data(|d| d.get_temp::<(usize, usize)>(seen_id)) != Some((open, items.len()));
    ui.data_mut(|d| d.insert_temp(seen_id, (open, items.len())));

    let pointer = ui.input(|i| i.pointer.interact_pos());
    let released = ui.input(|i| i.pointer.any_released());
    let ppp = ui.ctx().pixels_per_point();
    let mut wanted = Vec::new();

    let mut child = ui.new_child(UiBuilder::new().max_rect(list));
    child.set_clip_rect(list);
    child.spacing_mut().item_spacing.y = 0.0;
    ScrollArea::vertical()
        .id_salt("preview pages")
        .auto_shrink([false, false])
        // a drag moves a page, it does not scroll the list
        .scroll_source(ScrollSource::SCROLL_BAR | ScrollSource::MOUSE_WHEEL)
        .show_rows(&mut child, ROW_H, items.len(), |ui, rows| {
            let left = ui.max_rect().left();
            // where the first card of the whole list is, also when it is scrolled away
            let top = ui.max_rect().top() - rows.start as f32 * ROW_H;
            let row = |i: usize| Rect::from_min_size(pos2(left, top + i as f32 * ROW_H), vec2(list.width(), ROW_H));
            ui.allocate_space(vec2(list.width(), rows.len() as f32 * ROW_H));
            if follow && open < items.len() {
                ui.scroll_to_rect(row(open), None);
            }
            let (first, last) = (rows.start, rows.end.min(items.len()));
            for i in rows {
                let (item, r) = (&items[i], row(i));
                let area = Rect::from_min_size(pos2(r.center().x - BOX_W / 2.0, r.top() + 8.0), vec2(BOX_W, BOX_H));
                let response = ui.interact(r, ui.make_persistent_id(("pvpage", i)), Sense::click_and_drag());
                let painter = ui.painter().clone();
                let sheet = page_rect(item, area);
                painter.rect_filled(sheet, 0.0, Color32::WHITE);
                if !matches!(item.page.src, PageSrc::Blank { .. }) {
                    let unturned_w = if item.rot % 180 == 90 { sheet.height() } else { sheet.width() };
                    wanted.push((item.page.clone(), bucket(unturned_w * ppp)));
                    if let Some(t) = thumbs.get(item.page.key) {
                        draw_thumb(&painter, sheet, t, item.rot);
                    }
                }
                let line = if i == open { Stroke::new(3.0, theme::ACCENT) } else { Stroke::new(1.0, theme::LINE2) };
                painter.rect_stroke(sheet, 0.0, line, StrokeKind::Outside);
                let colour = if i == open { theme::ACCENT_TEXT } else { theme::MUTED };
                painter.text(pos2(r.center().x, area.bottom() + 12.0), Align2::CENTER_CENTER, (i + 1).to_string(), theme::regular(12.0), colour);
                if response.drag_started() {
                    ui.data_mut(|d| d.insert_temp(drag_id, i));
                }
                let response = response.on_hover_cursor(CursorIcon::PointingHand);
                if response.clicked() {
                    out = Some(Act::Open(i));
                }
                // turn and delete, on the page under the pointer
                if dragging.is_none() && ui.rect_contains_pointer(r) {
                    let y = area.bottom() - BTN - 4.0;
                    let x = r.center().x - 1.5 * BTN - 4.0;
                    let at = |n: f32| Rect::from_min_size(pos2(x + n * (BTN + 4.0), y), vec2(BTN, BTN));
                    ui.push_id(i, |ui| {
                        if look::button(ui, at(0.0), Role::Secondary, Some(Glyph::RotL), "", "Turn left", true) {
                            out = Some(Act::Rotate(i, 3));
                        }
                        if look::button(ui, at(1.0), Role::Secondary, Some(Glyph::RotR), "", "Turn right", true) {
                            out = Some(Act::Rotate(i, 1));
                        }
                        if look::button(ui, at(2.0), Role::Danger, Some(Glyph::Trash), "", "Delete this page (Undo brings it back)", true) {
                            out = Some(Act::Delete(i));
                        }
                    });
                }
            }
            if dragging.is_none() {
                for slot in first..=last {
                    let y = (top + slot as f32 * ROW_H + 1.0).max(list.top() + inserter::R);
                    let (a, b) = (pos2(left + 8.0, y), pos2(left + list.width() - 14.0, y));
                    if inserter::gap(ui, ui.painter(), a, b, ("side", slot, false)) {
                        out = Some(Act::Insert(slot));
                    }
                }
            }
            let Some(from) = dragging else { return };
            let Some(p) = pointer else { return };
            let inside = p.x >= list.left() && p.x <= list.right();
            let slot = (((p.y - top) / ROW_H).round().max(0.0) as usize).min(items.len());
            if inside {
                let y = top + slot as f32 * ROW_H;
                ui.painter().line_segment([pos2(left + 10.0, y), pos2(left + list.width() - 14.0, y)], Stroke::new(3.0, theme::ACCENT_TEXT));
                if p.y < list.top() + EDGE {
                    ui.scroll_with_delta(vec2(0.0, 9.0));
                } else if p.y > list.bottom() - EDGE {
                    ui.scroll_with_delta(vec2(0.0, -9.0));
                }
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                ui.ctx().request_repaint();
            }
            if released && inside && target(from, slot) != from {
                out = Some(Act::Move(from, target(from, slot)));
            }
        });
    if released || !ui.input(|i| i.pointer.any_down()) {
        ui.data_mut(|d| d.remove::<usize>(drag_id));
    }
    thumbs.want(&wanted);

    out
}
