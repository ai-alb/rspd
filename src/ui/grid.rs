//! The page grid: fixed-size cards in rows, only the rows in view are drawn.
//! Over 500 lines on purpose: cards, buttons, drag and marquee share one layout.
//! Html `#grid` and `.th` (CSS 131-153): 14 px gap, 8 px padding, 12 px corners, thumb box 3:4.

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, Id, PointerButton, Rect, Response, Sense, Stroke, StrokeKind};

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
/// Height of the line under the thumb: the name, or the row of action buttons while the pointer is on the card.
const NAME_H: f32 = 32.0;
/// Space between the thumb box and the name line.
const INNER_GAP: f32 = 6.0;
/// Html `#grid` padding: 4 px above, 24 px below.
const TOP: f32 = 4.0;
const BOTTOM: f32 = 24.0;
/// Smallest card width: the zoom slider range of the html (`--cw`, 150 to 320, default 160).
pub const ZOOM_MIN: f32 = 150.0;
pub const ZOOM_MAX: f32 = 320.0;
pub const ZOOM_DEFAULT: f32 = 160.0;
/// Buttons in the row under the thumb (rotate left, rotate right, duplicate): square, 6 px apart.
const ROW_BTN: f32 = 30.0;
const ROW_GAP: f32 = 6.0;
/// Soft rounded buttons on the thumb while the pointer is on the card: earlier and later as slim tall handles at the
/// left and right edge, preview in the middle, remove (bin) top right. The bin mirrors the number pill (22 px, `EDGE`
/// px from the thumb corner, same centre line); everything sits `EDGE` px in from the thumb edge.
const MOVE_W: f32 = 26.0;
const MOVE_H: f32 = 44.0;
const DISC_DEL: f32 = 22.0;
const DISC_PREVIEW: f32 = 32.0;
const DISC_EDGE: f32 = 4.0;
/// Thumbnails are asked for this far above and below the view (html `rootMargin` 1200 px).
const AHEAD: f32 = 1200.0;

/// What the person did on a card this frame.
pub enum Action {
    /// Click on the card with the keys held.
    Click { index: usize, ctrl: bool, shift: bool },
    Earlier(usize),
    Later(usize),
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
            let cell = Cell { m: &m, index, number: place, last: items.len() - 1, show_orig, ring, faded, idle };
            card(ui, rect, &cell, item, thumb, &mut action, &mut started);
            if idle {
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
        mouse.drag = Some(Drag { from, over: None, grab, pos: HashMap::new() });
        mouse.marquee = None;
    } else if mouse.drag.is_none() && mouse.marquee.is_none() && bg.drag_started_by(PointerButton::Primary) {
        if let Some(origin) = ui.input(|i| i.pointer.press_origin()) {
            let base = items.iter().map(|item| additive && item.sel).collect();
            mouse.marquee = Some(Marquee { start: origin - area.min, base, released: false });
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
    let rect = Rect::from_min_size(pointer - d.grab, vec2(m.card_w, m.card_h));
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
    painter.text(
        pos2(rect.left() + PAD + 2.0, thumb.bottom() + INNER_GAP + NAME_H / 2.0),
        Align2::LEFT_CENTER,
        item.page.name(),
        theme::regular(12.48),
        theme::TEXT,
    );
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
    last: usize,
    show_orig: bool,
    ring: bool,
    /// Part of what is being dragged (html `li.drag`).
    faded: bool,
    /// No drag or marquee running: hover buttons and the grab cursor show.
    idle: bool,
}

fn card(ui: &mut egui::Ui, rect: Rect, cell: &Cell, item: &Item, thumb_img: Option<Thumb>, action: &mut Option<Action>, started: &mut Option<usize>) {
    let (m, index, show_orig) = (cell.m, cell.index, cell.show_orig);
    let page = &item.page;
    let id = Id::unique(("card", page.id));
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let hovered = ui.rect_contains_pointer(rect);
    if response.drag_started_by(PointerButton::Primary) {
        *started = Some(index);
    }
    if response.clicked() {
        let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift));
        *action = Some(Action::Click { index, ctrl, shift });
    }
    // right click: the page in the preview window (v9.49)
    if response.secondary_clicked() {
        *action = Some(Action::Preview(index));
    }
    let mut painter = ui.painter().clone();
    if cell.faded {
        painter.multiply_opacity(drag::DRAG_OPACITY);
    }
    // html `li.sel`: 16 % blue over the card, blue border with a 1 px ring
    let (fill, line) = if item.sel {
        (theme::mix(theme::ACCENT, theme::SURF, 0.16), theme::ACCENT_TEXT)
    } else if hovered {
        (theme::SURF2, theme::LINE2)
    } else {
        (theme::SURF, theme::LINE)
    };
    painter.rect(rect, 12.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    if item.sel {
        painter.rect_stroke(rect.shrink(1.0), 11.0, Stroke::new(1.0, theme::ACCENT_TEXT), StrokeKind::Inside);
    }

    if cell.ring {
        // html `li:focus-visible`: 2 px outline, 2 px off the card
        painter.rect_stroke(rect.expand(3.0), 14.0, Stroke::new(2.0, theme::ACCENT_TEXT), StrokeKind::Outside);
    }

    // while the pointer is on the card: round buttons on the thumb, the action row in the place of the name line
    let row = hovered && cell.idle;
    let thumb = Rect::from_min_size(rect.min + vec2(PAD, PAD), vec2(m.card_w - 2.0 * PAD, m.thumb_h));
    let name_box = Rect::from_min_size(pos2(rect.left() + PAD + 2.0, thumb.bottom() + INNER_GAP), vec2(m.card_w - 2.0 * PAD - 4.0, NAME_H));
    let name = page.name();
    painter.rect_filled(thumb, 8.0, theme::BG);
    if row {
        // the name and size stay one hover away, over the thumb (made before the badge, so the badge keeps its own tip)
        ui.interact(thumb, id.with("thumb"), Sense::hover()).on_hover_ui(|ui| {
            ui.label(card_tip(page));
        });
    }
    if let Some(img) = thumb_img {
        draw_thumb(&painter, thumb, img, item.rot);
    } else if let Some(no) = page.pdf_page_no() {
        // no thumbnail yet: a PDF card shows its page number, like the html before the render
        painter.text(thumb.center(), Align2::CENTER_CENTER, no.to_string(), theme::regular(22.4), theme::MUTED);
    } else if matches!(page.src, PageSrc::Blank { .. }) {
        // html: the thumb box of a blank page says "Blank"
        painter.text(thumb.center(), Align2::CENTER_CENTER, "Blank", theme::regular(22.4), theme::MUTED);
    }

    // number badge, html `.num`: 22 px high pill, 14 px from the card corner
    let label = (cell.number + 1).to_string();
    let number = painter.layout_no_wrap(label, theme::semibold(11.5), theme::TEXT);
    let pill = Rect::from_min_size(rect.min + vec2(PAD + 4.0, PAD + 4.0), vec2((number.size().x + 14.0).max(24.0), 22.0));
    let (pill_fill, pill_line, pill_text) = if item.sel {
        (theme::ACCENT, theme::ACCENT, Color32::WHITE)
    } else {
        (Color32::from_rgba_unmultiplied(14, 17, 22, 209), theme::LINE2, theme::TEXT)
    };
    painter.rect(pill, 11.0, pill_fill, Stroke::new(1.0, pill_line), StrokeKind::Inside);
    painter.galley(pill.center() - number.size() / 2.0, number, pill_text);
    if item.sel {
        // the remove button takes the corner while the pointer is on the card: the tick sits left of it
        let shift = if row { DISC_DEL + DISC_EDGE } else { 0.0 };
        check_mark(&painter, pos2(rect.right() - PAD - 4.0 - 11.0 - shift, rect.top() + PAD + 4.0 + 11.0));
    }

    // original file type and size, bottom left of the thumb: a picture's own file, or the biggest picture of a PDF page
    if show_orig {
        let text = match &page.src {
            PageSrc::Image { source } => match &source.kind {
                SourceKind::Image { info, .. } => {
                    let tip = format!("Original picture: {} \u{b7} {} \u{d7} {} px \u{b7} {}", info.kind.label(), info.w, info.h, fmt_size(source.bytes));
                    if page.crop.is_none() && page.skew == 0 {
                        Some((Cow::Owned(format!("{} \u{b7} {}", info.kind.label(), fmt_size(source.bytes))), Cow::Owned(tip)))
                    } else {
                        // a crop or a straightening: the badge says so, the file size is the whole picture's
                        let mut notes = Vec::new();
                        let mut tip = tip;
                        if let Some(c) = page.crop {
                            notes.push("cropped");
                            tip += &format!(". Cropped to {} \u{d7} {} px: the rest is cut away when you export", c.w, c.h);
                        }
                        if page.skew != 0 {
                            notes.push("straightened");
                            tip += &format!(". Turned {:.2}\u{b0} to straighten: the picture is resampled when you export", page.skew_deg().abs());
                        }
                        Some((Cow::Owned(format!("{} \u{b7} {}", info.kind.label(), notes.join(" \u{b7} "))), Cow::Owned(tip)))
                    }
                }
                _ => None,
            },
            // read from the page, not cloned: the tip is only copied when it is shown (R44)
            PageSrc::Pdf { .. } if page.skew != 0 => {
                // straightened: the picture inside is kept as it is, the page content is turned (lossless)
                let (t, tip) = page.badge.get().and_then(|b| b.as_ref()).map_or(("", ""), |(t, tip)| (t.as_str(), tip.as_str()));
                let text = if t.is_empty() { "straightened".to_owned() } else { format!("{t} \u{b7} straightened") };
                Some((Cow::Owned(text), Cow::Owned(format!("{}Turned {:.2}\u{b0} to straighten: the page content is turned, nothing is resampled in the PDF", if tip.is_empty() { String::new() } else { format!("{tip}. ") }, page.skew_deg().abs()))))
            }
            PageSrc::Pdf { .. } => page.badge.get().and_then(|b| b.as_ref()).map(|(t, tip)| (Cow::Borrowed(t.as_str()), Cow::Borrowed(tip.as_str()))),
            PageSrc::Blank { .. } => None,
        };
        if let Some((text, tip)) = text {
            let g = painter.layout_no_wrap(text.into_owned(), theme::semibold(10.88), Color32::from_rgb(0xdb, 0xe3, 0xf0));
            let badge = Rect::from_min_size(pos2(thumb.left() + 6.0, thumb.bottom() - 6.0 - 22.0), vec2(g.size().x + 14.0, 22.0));
            painter.rect_filled(badge, 11.0, Color32::from_rgba_unmultiplied(15, 17, 21, 209));
            painter.galley(badge.center() - g.size() / 2.0, g, theme::TEXT);
            ui.interact(badge, id.with("badge"), Sense::hover()).on_hover_ui(|ui| {
                ui.label(&*tip);
            });
        }
    }

    if row {
        buttons(ui, thumb, name_box, id, cell, action);
    } else {
        // name line: file name, then page number or pixel size in muted text
        let mut job = LayoutJob::default();
        job.wrap = TextWrapping::truncate_at_width(name_box.width());
        let font = theme::regular(12.48);
        job.append(name, 0.0, TextFormat { font_id: font.clone(), color: theme::TEXT, ..Default::default() });
        job.append(&name_suffix(page), 0.0, TextFormat { font_id: font, color: theme::MUTED, ..Default::default() });
        let galley = painter.layout_job(job);
        painter.galley(pos2(name_box.left(), name_box.center().y - galley.size().y / 2.0), galley, theme::TEXT);
        ui.interact(name_box, id.with("name"), Sense::hover()).on_hover_ui(|ui| {
            ui.label(card_tip(page));
        });
    }
}

/// Muted text after the file name on the card: page number of a PDF page, pixel size of a picture.
fn name_suffix(page: &Page) -> String {
    match &page.src {
        PageSrc::Pdf { index, .. } => format!(" \u{b7} p.{}", index + 1),
        PageSrc::Image { .. } => format!(" \u{b7} {}\u{d7}{}", page.w as u32, page.h as u32),
        PageSrc::Blank { .. } => String::new(),
    }
}

/// Tooltip of a card (name and size), built only while the pointer is on it (R44).
fn card_tip(page: &Page) -> String {
    let name = page.name();
    match &page.src {
        PageSrc::Pdf { index, .. } => format!(
            "{} \u{b7} page {} \u{b7} {} \u{d7} {} pt ({} \u{d7} {} mm)",
            name,
            index + 1,
            page.w.round(),
            page.h.round(),
            (page.w * 25.4 / 72.0).round(),
            (page.h * 25.4 / 72.0).round()
        ),
        PageSrc::Image { .. } => format!("{} \u{b7} {} \u{d7} {} px", name, page.w as u32, page.h as u32),
        PageSrc::Blank { .. } => name.to_owned(),
    }
}

/// The buttons of a card while the pointer is on it (html `.btns` and `.mvs`).
/// On the thumb, round: earlier and later at the left and right edge, preview in the middle, remove top right.
/// Under the thumb, in the place of the name line: rotate left, rotate right, duplicate, centred.
fn buttons(ui: &mut egui::Ui, thumb: Rect, name_box: Rect, id: Id, cell: &Cell, action: &mut Option<Action>) {
    let index = cell.index;
    let mid = thumb.center().y;
    let prev = Rect::from_min_size(pos2(thumb.left() + DISC_EDGE, mid - MOVE_H / 2.0), vec2(MOVE_W, MOVE_H));
    if button(ui, prev, id.with("prev"), Glyph::ChevL, "Move earlier", index > 0, false, true) {
        *action = Some(Action::Earlier(index));
    }
    let next = Rect::from_min_size(pos2(thumb.right() - DISC_EDGE - MOVE_W, mid - MOVE_H / 2.0), vec2(MOVE_W, MOVE_H));
    if button(ui, next, id.with("next"), Glyph::ChevR, "Move later", index < cell.last, false, true) {
        *action = Some(Action::Later(index));
    }
    let expand = Rect::from_center_size(pos2(thumb.center().x, mid), vec2(DISC_PREVIEW, DISC_PREVIEW));
    if button(ui, expand, id.with("expand"), Glyph::Expand, "Preview", true, false, true) {
        *action = Some(Action::Preview(index));
    }
    let del = Rect::from_min_size(pos2(thumb.right() - DISC_EDGE - DISC_DEL, thumb.top() + DISC_EDGE), vec2(DISC_DEL, DISC_DEL));
    if button(ui, del, id.with("x"), Glyph::Trash, "Remove", true, true, true) {
        *action = Some(Action::Remove(index));
    }
    let set: [(&str, Glyph, &str); 3] = [
        ("rotl", Glyph::RotL, "Rotate counter-clockwise"),
        ("rotr", Glyph::RotR, "Rotate clockwise"),
        ("copy", Glyph::Copy, "Duplicate page"),
    ];
    let total = set.len() as f32 * ROW_BTN + (set.len() - 1) as f32 * ROW_GAP;
    let mut x = name_box.center().x - total / 2.0;
    for (name, icon, tip) in set {
        let rect = Rect::from_min_size(pos2(x, name_box.center().y - ROW_BTN / 2.0), vec2(ROW_BTN, ROW_BTN));
        if button(ui, rect, id.with(name), icon, tip, true, false, false) {
            *action = Some(match name {
                "rotl" => Action::Rotate(index, 3),
                "rotr" => Action::Rotate(index, 1),
                _ => Action::Duplicate(index),
            });
        }
        x += ROW_BTN + ROW_GAP;
    }
}

/// One card button. `round` = soft translucent rounded square (over the page, html `.mvs .ib`); else a square with a
/// plain fill (under the page). Hover: blue tint and white icon, red tint and red icon for the remove button.
/// The icon fills the button less the same share of margin at any size (4.5 of 24).
#[allow(clippy::too_many_arguments)]
fn button(ui: &mut egui::Ui, rect: Rect, id: Id, icon: Glyph, tip: &str, enabled: bool, danger: bool, round: bool) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    // over the page the hit area is 2 px larger than the drawn button
    let hit = if round { rect.expand(2.0) } else { rect };
    let response = ui.interact(hit, id, sense);
    let hover = enabled && response.hovered();
    let painter = ui.painter();
    let (mut fill, mut line, mut colour) = if round {
        // over the page: quiet until the pointer is on the button
        (Color32::from_rgba_unmultiplied(14, 17, 22, 215), theme::EDGE, theme::TEXT)
    } else {
        (theme::SURF3, theme::EDGE, theme::TEXT)
    };
    if hover {
        if danger {
            (fill, line, colour) = (theme::mix(theme::ERR, theme::SURF2, 0.22), theme::ERR, theme::ERR);
        } else {
            (fill, line, colour) = (theme::mix(theme::ACCENT, theme::SURF2, 0.38), theme::ACCENT_TEXT, Color32::WHITE);
        }
    }
    if !enabled {
        (fill, line, colour) = (theme::fade(fill, 0.6), theme::fade(line, 0.5), theme::fade(colour, 0.35));
    }
    let short = rect.width().min(rect.height());
    let radius = if round { (short * 0.3).min(10.0) } else { 8.0 };
    painter.rect(rect, radius, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    if round {
        // icon = 70 % of the short side, centred, thin line (1.6 px)
        glyph::draw_with(painter, Rect::from_center_size(rect.center(), vec2(short * 0.7, short * 0.7)), icon, colour, 1.6);
    } else {
        glyph::draw(painter, rect.shrink(rect.width() * 4.5 / 24.0), icon, colour);
    }
    let clicked = response.clicked() && enabled;
    let response = if enabled { response.on_hover_cursor(CursorIcon::PointingHand) } else { response };
    response.on_hover_text(tip);
    clicked
}

/// Html `li.sel::after`: blue disc with a white tick, 22 px, centred on `c`.
fn check_mark(painter: &egui::Painter, c: egui::Pos2) {
    painter.circle_filled(c, 11.0, theme::ACCENT);
    let u = 22.0 / 24.0;
    let at = |x: f32, y: f32| pos2(c.x - 11.0 + x * u, c.y - 11.0 + y * u);
    painter.add(egui::Shape::line(vec![at(7.0, 12.5), at(10.2, 15.7), at(17.0, 9.0)], Stroke::new(2.4 * u, Color32::WHITE)));
}

/// The picture inside the thumb box, as large as fits, turned by `rot` degrees (0, 90, 180, 270 clockwise).
/// The html turns the picture with CSS and clips it; here the turned picture is fitted, so it is never cut.
pub fn draw_thumb(painter: &egui::Painter, area: Rect, img: Thumb, rot: u16) {
    let (iw, ih) = (img.px[0] as f32, img.px[1] as f32);
    let (sw, sh) = if rot % 180 == 90 { (ih, iw) } else { (iw, ih) };
    let k = (area.width() / sw).min(area.height() / sh);
    let r = Rect::from_center_size(area.center(), vec2(sw * k, sh * k));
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
