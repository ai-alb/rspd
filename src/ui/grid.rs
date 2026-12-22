//! The page grid: fixed-size cards in rows, only the rows in view are drawn.
//! Html `#grid` and `.th` (CSS 131-153): 14 px gap, 8 px padding, thumb box 3:4. Card look as the user's reference
//! (s160): one frame around the page, name and page number below, rotate / delete strip at the right.

mod card;

use card::{card, name_galley, strip, strip_rect};

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::Galley;
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, Id, PointerButton, Rect, Response, Sense, Stroke, StrokeKind, Vec2};

use super::drag::{self, Drag, Marquee, Mouse};
use super::glyph::{self, Glyph};
use super::inserter;
use super::theme;
use crate::model::edit;
use crate::model::page::{Item, Page, PageSrc};
use crate::model::source::SourceKind;
use crate::thumbs::{bucket, Thumb, Thumbs};

const GAP: f32 = 14.0;
const PAD: f32 = 8.0;
/// Height under the thumb: the file name (up to two lines), then the page number.
const NAME_H: f32 = 54.0;
const LINE_H: f32 = 18.0;
/// Space between the thumb box and the name line.
const INNER_GAP: f32 = 6.0;
/// Html `#grid` padding: 4 px above, 24 px below.
const TOP: f32 = 4.0;
const BOTTOM: f32 = 24.0;
/// Smallest card width: the zoom slider range of the html (`--cw`, 150 to 320, default 160).
pub const ZOOM_MIN: f32 = 150.0;
pub const ZOOM_MAX: f32 = 320.0;
pub const ZOOM_DEFAULT: f32 = 160.0;
/// The button strip at the right of the page under the pointer: width, button size, edge space, distance to the frame.
const STRIP_W: f32 = 48.0;
const STRIP_BTN: f32 = 42.0;
/// Side of an icon in the strip.
const STRIP_ICON: f32 = 24.0;
const STRIP_PAD: f32 = 3.0;
const STRIP_OFF: f32 = 6.0;
/// Space between the page and its frame.
const FRAME: f32 = 4.0;
/// Thumbnails are asked for this far above and below the view (html `rootMargin` 1200 px).
const AHEAD: f32 = 1200.0;

/// What the person did on a card this frame.
pub enum Action {
    /// Click on the card with the keys held.
    Click { index: usize, ctrl: bool, shift: bool },
    /// Quarter turns clockwise (1 = right, 3 = left).
    Rotate(usize, u16),
    Duplicate(usize),
    /// The preview button: open the preview on this card.
    Preview(usize),
    Remove(usize),
    /// A dragged card (or the selected block) was dropped on card `to`.
    Drop { from: usize, to: usize },
    /// The marquee box now meets these cards; the selection is the cards selected at its start (additive) plus these.
    Marquee { hit: Vec<usize> },
    /// The plus between two cards: a blank page at this position.
    Insert(usize),
    /// Click on empty space: select none.
    ClearSelection,
}

/// Keyboard focus and scroll request, from the app.
#[derive(Clone, Copy, Default)]
pub struct Nav {
    /// Card the arrow keys work from.
    pub focus: Option<usize>,
    /// Draw the focus ring (html `:focus-visible`: after keys, not after a click).
    pub ring: bool,
    /// Scroll this card into view (html `revealPage`).
    pub reveal: Option<usize>,
}

/// What the grid tells the app.
pub struct Out {
    pub action: Option<Action>,
    /// Cards per row, for Up / Down.
    pub cols: usize,
}

struct Metrics {
    cols: usize,
    card_w: f32,
    thumb_h: f32,
    card_h: f32,
}

fn metrics(avail: f32, card_min: f32) -> Metrics {
    let cols = (((avail + GAP) / (card_min + GAP)).floor() as usize).max(1);
    let card_w = (avail - GAP * (cols - 1) as f32) / cols as f32;
    let thumb_h = (card_w - 2.0 * PAD) * 4.0 / 3.0;
    Metrics { cols, card_w, thumb_h, card_h: PAD + thumb_h + INNER_GAP + NAME_H + PAD }
}

/// Draws the cards in view and asks `thumbs` for the pictures near the view.
/// `show_orig` = the badge with the original file type and size.
pub fn show(ui: &mut egui::Ui, items: &[Item], show_orig: bool, thumbs: &mut Thumbs, card_min: f32, nav: Nav, mouse: &mut Mouse) -> Out {
    if items.is_empty() {
        *mouse = Mouse::default();
        return Out { action: None, cols: 1 };
    }
    if mouse.marquee.as_ref().is_some_and(|mq| mq.released) {
        mouse.marquee = None;
    }
    mouse.follow_list(items.iter().map(|item| item.page.id));
    let mut action = None;
    let avail = ui.available_width();
    let m = metrics(avail, card_min);
    let rows = items.len().div_ceil(m.cols);
    let step = m.card_h + GAP;
    let height = TOP + rows as f32 * step - GAP + BOTTOM;
    let (area, _) = ui.allocate_exact_size(vec2(avail, height), Sense::hover());
    let clip = ui.clip_rect();
    // empty space between and below the cards: a drag there is a marquee, a click clears the selection
    // (html `mousedown` on `main`). The cards are added after it, so they get the pointer first.
    let ground = Rect::from_min_max(area.min, pos2(area.right(), area.bottom().max(clip.bottom())));
    let bg = ui.interact(ground, Id::unique("grid ground"), Sense::click_and_drag());
    let from_drag = mouse.drag.as_ref().map(|d| d.from);
    let block = from_drag.is_some_and(|from| edit::drags_block(items, from));
    let idle = mouse.drag.is_none() && mouse.marquee.is_none();
    let mut started = None;
    // the pointer on the strip keeps its card, even where the strip lies over the next card
    let held = mouse.strip.filter(|&(_, at)| idle && ui.rect_contains_pointer(at)).map(|(id, _)| id);
    let mut top = None;
    // a page moved by the keys keeps the strip until the pointer moves or is pressed
    let (at, pressed) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.any_pressed()));
    let follow = mouse.follow.take().filter(|f| idle && !pressed && (f.1.is_none() || f.1 == at)).map(|f| f.0);
    mouse.follow = follow.map(|id| (id, at));
    // while a card is dragged the cards show the order a drop on the target would give (display position -> index)
    let preview: Option<Vec<usize>> = mouse.drag.as_ref().and_then(|d| d.over.map(|to| edit::preview_order(items, d.from, to)));
    let dt = ui.input(|i| i.stable_dt).min(0.05);
    let mut sliding = false;
    let first = (((clip.top() - area.top() - TOP) / step).floor().max(0.0)) as usize;
    let last = ((((clip.bottom() - area.top() - TOP) / step).ceil().max(0.0)) as usize).min(rows);
    for row in first..last {
        for col in 0..m.cols {
            let place = row * m.cols + col;
            let Some(&index) = preview.as_ref().map_or(Some(&place), |order| order.get(place)).filter(|&&i| i < items.len()) else {
                break;
            };
            let item = &items[index];
            let target = card_rect(area.min, &m, place);
            let rect = match mouse.drag.as_mut() {
                Some(d) => {
                    let goal = target.min - area.min;
                    let now = d.pos.entry(item.page.id).or_insert(goal);
                    *now += (goal - *now) * (1.0 - (-drag::SLIDE * dt).exp());
                    if (goal - *now).length() > 0.5 {
                        sliding = true;
                    } else {
                        *now = goal;
                    }
                    Rect::from_min_size(area.min + *now, target.size())
                }
                None => target,
            };
            let thumb = thumbs.get(item.page.key);
            let ring = nav.ring && nav.focus == Some(index);
            let faded = from_drag.is_some_and(|from| index == from || (block && item.sel));
            let hovered = follow.or(held).map_or_else(|| ui.rect_contains_pointer(rect), |id| id == item.page.id);
            let cell = Cell { m: &m, index, number: place, show_orig, ring, faded, hovered };
            let frame = card(ui, rect, &cell, item, thumb, &mut action, &mut started);
            if idle && hovered {
                top = Some((index, strip_rect(frame, area)));
            }
            if idle && held.is_none() {
                // the gap before this card, and after it at the end of a row
                let mut painter = ui.painter().clone();
                painter.set_clip_rect(clip.expand2(vec2(inserter::R * 2.0, 0.0)));
                let ends = col + 1 == m.cols || index + 1 == items.len();
                for after in [false, true].into_iter().filter(|a| !*a || ends) {
                    let edge = if after { rect.right() + GAP / 2.0 } else { rect.left() - GAP / 2.0 };
                    let x = edge.clamp(area.left() + inserter::R, area.right() - inserter::R);
                    if inserter::gap(ui, &painter, pos2(x, rect.top() + PAD), pos2(x, rect.bottom() - PAD), ("grid", index, after)) {
                        action = Some(Action::Insert(index + usize::from(after)));
                    }
                }
            }
        }
    }
    // after all cards, so that the strip lies above its neighbours
    mouse.strip = top.map(|(index, at)| {
        strip(ui, at, index, items[index].page.id, &mut action);
        (items[index].page.id, at.expand2(vec2(STRIP_OFF + FRAME, 0.0)))
    });
    if sliding {
        ui.ctx().request_repaint();
    }
    if let Some(i) = nav.reveal.filter(|&i| i < items.len()) {
        ui.scroll_to_rect(card_rect(area.min, &m, i).expand(GAP), None);
    }
    let geo = Geo { area, clip, m: &m };
    if let Some(pointer_action) = pointer(ui, items, mouse, &bg, started, &geo) {
        if action.is_none() {
            action = Some(pointer_action);
        }
    }

    if let (Some(d), Some(p)) = (&mouse.drag, ui.input(|i| i.pointer.latest_pos())) {
        let count = if block { edit::selected(items) } else { 1 };
        ghost(ui, items, d, p, &m, count, thumbs);
    }

    // pages to render: the rows in view and AHEAD px around them, the middle of the view first
    let near = (AHEAD / step).ceil() as usize;
    let from = first.saturating_sub(near) * m.cols;
    let to = ((last + near) * m.cols).min(items.len());
    let need = bucket((m.card_w - 2.0 * PAD) * ui.ctx().pixels_per_point());
    let mid = (first + last) as i64;
    let mut order: Vec<(i64, usize)> = (from..to).map(|i| ((2 * (i / m.cols) as i64 - mid).abs(), i)).collect();
    order.sort_by_key(|&(distance, _)| distance);
    let wanted: Vec<(Arc<Page>, u32)> =
        order.into_iter().filter(|&(_, i)| !matches!(items[i].page.src, PageSrc::Blank { .. })).map(|(_, i)| (items[i].page.clone(), need)).collect();
    thumbs.want(&wanted);
    Out { action, cols: m.cols }
}

/// Where the grid is on screen.
struct Geo<'a> {
    area: Rect,
    /// The part of the grid that is in view.
    clip: Rect,
    m: &'a Metrics,
}

/// Box of card `i`, `min` = top left of the grid.
fn card_rect(min: egui::Pos2, m: &Metrics, i: usize) -> Rect {
    let (row, col) = (i / m.cols, i % m.cols);
    let at = min + vec2(col as f32 * (m.card_w + GAP), TOP + row as f32 * (m.card_h + GAP));
    Rect::from_min_size(at, vec2(m.card_w, m.card_h))
}

/// The card under a point (`x`, `y` from the top left of the grid), none in the gaps.
fn card_at(x: f32, y: f32, m: &Metrics, len: usize) -> Option<usize> {
    let y = y - TOP;
    if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 {
        return None;
    }
    let (step_x, step_y) = (m.card_w + GAP, m.card_h + GAP);
    let (col, row) = ((x / step_x).floor() as usize, (y / step_y).floor() as usize);
    if col >= m.cols || x - col as f32 * step_x > m.card_w || y - row as f32 * step_y > m.card_h {
        return None;
    }
    Some(row * m.cols + col).filter(|&i| i < len)
}

/// Card drag, marquee and click on empty space, once per frame. Draws the drop bar and the marquee box.
fn pointer(ui: &egui::Ui, items: &[Item], mouse: &mut Mouse, bg: &Response, started: Option<usize>, geo: &Geo) -> Option<Action> {
    let (area, m) = (geo.area, geo.m);
    let (at, down, keys) = ui.input(|i| (i.pointer.latest_pos(), i.pointer.primary_down(), i.modifiers));
    let additive = keys.ctrl || keys.command || keys.shift;
    if let Some(from) = started {
        let grab = ui
            .input(|i| i.pointer.press_origin())
            .map_or(vec2(m.card_w / 2.0, m.card_h / 2.0), |o| o - card_rect(area.min, m, from).min);
        mouse.drag = Some(Drag { page: items[from].page.id, from, over: None, grab, pos: HashMap::new() });
        mouse.marquee = None;
    } else if mouse.drag.is_none() && mouse.marquee.is_none() && bg.drag_started_by(PointerButton::Primary) {
        if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
            let base = items.iter().map(|item| additive && item.sel).collect();
            let ids = items.iter().map(|item| item.page.id).collect();
            mouse.marquee = Some(Marquee { start: origin - area.min, base, ids, released: false });
        }
    }

    if let Some(d) = &mut mouse.drag {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        if let Some(p) = at {
            // the last card stays the target while the pointer is in a gap, none once it leaves the grid (html `dragleave`)
            if area.intersect(geo.clip).contains(p) {
                d.over = card_at(p.x - area.left(), p.y - area.top(), m, items.len()).or(d.over);
            } else {
                d.over = None;
            }
            drag::autoscroll(ui, p.y, geo.clip);
        }
        let (from, over) = (d.from, d.over);
        if !down {
            mouse.drag = None;
            return over.filter(|&to| edit::drop_side(items, from, to).is_some()).map(|to| Action::Drop { from, to });
        }
        return None;
    }

    if let Some(mq) = &mut mouse.marquee {
        ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        mq.released = !down;
        let p = at?;
        let boxed = Rect::from_two_pos(area.min + mq.start, p);
        drag::marquee_box(ui.painter(), boxed);
        drag::autoscroll(ui, p.y, geo.clip);
        let r = boxed.translate(-area.min.to_vec2());
        let hit = edit::cards_in((r.left(), r.top(), r.right(), r.bottom()), m.cols, m.card_w, m.card_h, GAP, TOP, items.len());
        return Some(Action::Marquee { hit });
    }

    (bg.clicked() && !additive).then_some(Action::ClearSelection)
}

/// The dragged card under the pointer (a stack with a count badge for a block): picture, blue edge, a little see-through.
fn ghost(ui: &egui::Ui, items: &[Item], d: &Drag, pointer: egui::Pos2, m: &Metrics, count: usize, thumbs: &mut Thumbs) {
    let Some(item) = items.get(d.from) else {
        return;
    };
    let layer = egui::LayerId::new(egui::Order::Tooltip, Id::unique("drag ghost"));
    let mut painter = ui.ctx().layer_painter(layer);
    painter.multiply_opacity(0.88);
    // held inside the window (user s161f): the card, with the stack behind it, stops at the edges
    let size = vec2(m.card_w, m.card_h);
    let screen = ui.ctx().content_rect();
    let last = screen.max - size - Vec2::splat(6.0 * (count.clamp(1, 3) - 1) as f32);
    let at = (pointer - d.grab).min(last).max(screen.min);
    let rect = Rect::from_min_size(at, size);
    // the cards behind, for a block
    for back in (1..count.min(3)).rev() {
        let r = rect.translate(vec2(6.0, 6.0) * back as f32);
        painter.rect(r, 12.0, theme::SURF2, Stroke::new(1.0, theme::ACCENT_TEXT), StrokeKind::Inside);
    }
    for (grow, opacity) in [(9.0, 0.05), (6.0, 0.09), (3.0, 0.14)] {
        painter.rect_filled(rect.expand(grow).translate(vec2(0.0, 6.0)), 12.0 + grow, theme::fade(Color32::BLACK, opacity));
    }
    painter.rect(rect, 12.0, theme::mix(theme::ACCENT, theme::SURF, 0.16), Stroke::new(2.0, theme::ACCENT_TEXT), StrokeKind::Inside);
    let thumb = Rect::from_min_size(rect.min + vec2(PAD, PAD), vec2(m.card_w - 2.0 * PAD, m.thumb_h));
    painter.rect_filled(thumb, 8.0, theme::BG);
    if let Some(img) = thumbs.get(item.page.key) {
        draw_thumb(&painter, thumb, img, item.rot);
    } else if matches!(item.page.src, PageSrc::Blank { .. }) {
        painter.text(thumb.center(), Align2::CENTER_CENTER, "Blank", theme::regular(22.4), theme::MUTED);
    }
    let name = name_galley(&painter, &item.page, m.card_w - 2.0 * PAD - 4.0);
    painter.galley(pos2(rect.center().x, thumb.bottom() + INNER_GAP), name, theme::TEXT);
    if count > 1 {
        let c = pos2(rect.right() - 14.0 - 13.0, rect.top() + 14.0 + 13.0);
        painter.circle_filled(c, 13.0, theme::ACCENT);
        painter.text(c, Align2::CENTER_CENTER, count.to_string(), theme::semibold(12.5), Color32::WHITE);
    }
}

/// Where a card is in the list.
struct Cell<'a> {
    m: &'a Metrics,
    /// Place in the list (the actions work on this).
    index: usize,
    /// Place shown in the number badge: where the card is drawn now (differs from `index` in a drag preview).
    number: usize,
    show_orig: bool,
    ring: bool,
    /// Part of what is being dragged (html `li.drag`).
    faded: bool,
    /// The pointer is on the card or on its strip.
    hovered: bool,
}

/// Where the picture lies in `area`: as large as fits, after the turn `rot`.
fn fit(area: Rect, img: &Thumb, rot: u16) -> Rect {
    let (iw, ih) = (img.px[0] as f32, img.px[1] as f32);
    let (sw, sh) = if rot % 180 == 90 { (ih, iw) } else { (iw, ih) };
    let k = (area.width() / sw).min(area.height() / sh);
    Rect::from_center_size(area.center(), vec2(sw * k, sh * k))
}

/// The picture inside the thumb box, as large as fits, turned by `rot` degrees (0, 90, 180, 270 clockwise).
/// The html turns the picture with CSS and clips it; here the turned picture is fitted, so it is never cut.
pub fn draw_thumb(painter: &egui::Painter, area: Rect, img: Thumb, rot: u16) {
    let r = fit(area, &img, rot);
    let uv: [(f32, f32); 4] = match rot % 360 {
        90 => [(0.0, 1.0), (0.0, 0.0), (1.0, 0.0), (1.0, 1.0)],
        180 => [(1.0, 1.0), (0.0, 1.0), (0.0, 0.0), (1.0, 0.0)],
        270 => [(1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, 0.0)],
        _ => [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)],
    };
    let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    let mut mesh = egui::Mesh::with_texture(img.tex);
    for (pos, (u, v)) in corners.into_iter().zip(uv) {
        mesh.vertices.push(egui::epaint::Vertex { pos, uv: pos2(u, v), color: Color32::WHITE });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(egui::Shape::mesh(mesh));
}

/// Html `fmtSize`: bytes, KB, or MB with 2, 1 or 0 decimals.
pub fn fmt_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    if bytes < 1_048_576 {
        return format!("{} KB", (bytes as f64 / 1024.0).round());
    }
    let mb = bytes as f64 / 1_048_576.0;
    if mb < 10.0 {
        format!("{mb:.2} MB")
    } else if mb < 100.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{} MB", mb.round())
    }
}
