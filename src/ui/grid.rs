//! The page grid: fixed-size cards in rows, only the rows in view are drawn.
//! Html `#grid` and `.th` (CSS 131-153): 14 px gap, 8 px padding, 12 px corners, thumb box 3:4.

use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use std::sync::Arc;

use eframe::egui::{self, pos2, vec2, Align2, Color32, Id, Rect, Sense, Stroke, StrokeKind};

use super::theme;
use crate::model::page::{Item, Page, PageSrc};
use crate::model::source::SourceKind;
use crate::thumbs::{bucket, Thumb, Thumbs};

const GAP: f32 = 14.0;
const PAD: f32 = 8.0;
const NAME_H: f32 = 20.0;
/// Space between the thumb box and the name line.
const INNER_GAP: f32 = 6.0;
/// Html `#grid` padding: 4 px above, 24 px below.
const TOP: f32 = 4.0;
const BOTTOM: f32 = 24.0;
/// Smallest card width (html `--cw` default 160, the zoom slider comes later).
pub const MIN_CARD: f32 = 160.0;
/// Thumbnails are asked for this far above and below the view (html `rootMargin` 1200 px).
const AHEAD: f32 = 1200.0;

struct Metrics {
    cols: usize,
    card_w: f32,
    thumb_h: f32,
    card_h: f32,
}

fn metrics(avail: f32) -> Metrics {
    let cols = (((avail + GAP) / (MIN_CARD + GAP)).floor() as usize).max(1);
    let card_w = (avail - GAP * (cols - 1) as f32) / cols as f32;
    let thumb_h = (card_w - 2.0 * PAD) * 4.0 / 3.0;
    Metrics { cols, card_w, thumb_h, card_h: PAD + thumb_h + INNER_GAP + NAME_H + PAD }
}

/// Draws the cards in view and asks `thumbs` for the pictures near the view.
/// `show_orig` = the badge with the original file type and size.
pub fn show(ui: &mut egui::Ui, items: &[Item], show_orig: bool, thumbs: &mut Thumbs) {
    if items.is_empty() {
        return;
    }
    let avail = ui.available_width();
    let m = metrics(avail);
    let rows = items.len().div_ceil(m.cols);
    let step = m.card_h + GAP;
    let height = TOP + rows as f32 * step - GAP + BOTTOM;
    let (area, _) = ui.allocate_exact_size(vec2(avail, height), Sense::hover());
    let clip = ui.clip_rect();
    let first = (((clip.top() - area.top() - TOP) / step).floor().max(0.0)) as usize;
    let last = ((((clip.bottom() - area.top() - TOP) / step).ceil().max(0.0)) as usize).min(rows);
    for row in first..last {
        for col in 0..m.cols {
            let index = row * m.cols + col;
            let Some(item) = items.get(index) else {
                break;
            };
            let min = pos2(area.left() + col as f32 * (m.card_w + GAP), area.top() + TOP + row as f32 * step);
            let thumb = thumbs.get(item.page.id);
            card(ui, Rect::from_min_size(min, vec2(m.card_w, m.card_h)), &m, index, item, show_orig, thumb);
        }
    }

    // pages to render: the rows in view and AHEAD px around them, the middle of the view first
    let near = (AHEAD / step).ceil() as usize;
    let from = first.saturating_sub(near) * m.cols;
    let to = ((last + near) * m.cols).min(items.len());
    let need = bucket((m.card_w - 2.0 * PAD) * ui.ctx().pixels_per_point());
    let mid = (first + last) as i64;
    let mut order: Vec<(i64, usize)> = (from..to).map(|i| ((2 * (i / m.cols) as i64 - mid).abs(), i)).collect();
    order.sort_by_key(|&(distance, _)| distance);
    let wanted: Vec<(Arc<Page>, u32)> = order.into_iter().map(|(_, i)| (items[i].page.clone(), need)).collect();
    thumbs.want(&wanted);
}

fn card(ui: &mut egui::Ui, rect: Rect, m: &Metrics, index: usize, item: &Item, show_orig: bool, thumb_img: Option<Thumb>) {
    let page = &item.page;
    let id = Id::unique(("card", page.id));
    let hovered = ui.interact(rect, id, Sense::hover()).hovered();
    let painter = ui.painter().clone();
    let (fill, line) = if hovered { (theme::SURF2, theme::LINE2) } else { (theme::SURF, theme::LINE) };
    painter.rect(rect, 12.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);

    let thumb = Rect::from_min_size(rect.min + vec2(PAD, PAD), vec2(m.card_w - 2.0 * PAD, m.thumb_h));
    painter.rect_filled(thumb, 8.0, theme::BG);
    if let Some(img) = thumb_img {
        draw_thumb(&painter, thumb, img, item.rot);
    } else if let Some(no) = page.pdf_page_no() {
        // no thumbnail yet: a PDF card shows its page number, like the html before the render
        painter.text(thumb.center(), Align2::CENTER_CENTER, no.to_string(), theme::regular(22.4), theme::MUTED);
    }

    // number badge, html `.num`: 22 px high pill, 14 px from the card corner
    let label = (index + 1).to_string();
    let number = painter.layout_no_wrap(label, theme::semibold(11.5), theme::TEXT);
    let pill = Rect::from_min_size(rect.min + vec2(14.0, 14.0), vec2((number.size().x + 14.0).max(24.0), 22.0));
    painter.rect(pill, 11.0, Color32::from_rgba_unmultiplied(14, 17, 22, 209), Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);
    painter.galley(pill.center() - number.size() / 2.0, number, theme::TEXT);

    // original file type and size, bottom left of the thumb (pictures only for now)
    if show_orig {
        if let PageSrc::Image { source } = &page.src {
            if let SourceKind::Image { info, .. } = &source.kind {
                let text = format!("{} \u{b7} {}", info.kind.label(), fmt_size(source.bytes));
                let g = painter.layout_no_wrap(text, theme::semibold(10.88), Color32::from_rgb(0xdb, 0xe3, 0xf0));
                let badge = Rect::from_min_size(
                    pos2(thumb.left() + 6.0, thumb.bottom() - 6.0 - 22.0),
                    vec2(g.size().x + 14.0, 22.0),
                );
                painter.rect_filled(badge, 11.0, Color32::from_rgba_unmultiplied(15, 17, 21, 209));
                painter.galley(badge.center() - g.size() / 2.0, g, theme::TEXT);
            }
        }
    }

    // name line: file name, then page number or pixel size in muted text
    let name_box = Rect::from_min_size(pos2(rect.left() + PAD + 2.0, thumb.bottom() + INNER_GAP), vec2(m.card_w - 2.0 * PAD - 4.0, NAME_H));
    let source = page.source();
    let (suffix, tip) = match &page.src {
        PageSrc::Pdf { index, .. } => (
            format!(" \u{b7} p.{}", index + 1),
            format!(
                "{} \u{b7} page {} \u{b7} {} \u{d7} {} pt ({} \u{d7} {} mm)",
                source.name,
                index + 1,
                page.w.round(),
                page.h.round(),
                (page.w * 25.4 / 72.0).round(),
                (page.h * 25.4 / 72.0).round()
            ),
        ),
        PageSrc::Image { .. } => (
            format!(" \u{b7} {}\u{d7}{}", page.w as u32, page.h as u32),
            format!("{} \u{b7} {} \u{d7} {} px", source.name, page.w as u32, page.h as u32),
        ),
    };
    let mut job = LayoutJob::default();
    job.wrap = TextWrapping::truncate_at_width(name_box.width());
    let font = theme::regular(12.48);
    job.append(&source.name, 0.0, TextFormat { font_id: font.clone(), color: theme::TEXT, ..Default::default() });
    job.append(&suffix, 0.0, TextFormat { font_id: font, color: theme::MUTED, ..Default::default() });
    let galley = painter.layout_job(job);
    painter.galley(pos2(name_box.left(), name_box.center().y - galley.size().y / 2.0), galley, theme::TEXT);
    ui.interact(name_box, id.with("name"), Sense::hover()).on_hover_text(tip);
}

/// The picture inside the thumb box, as large as fits, turned by `rot` degrees (0, 90, 180, 270 clockwise).
/// The html turns the picture with CSS and clips it; here the turned picture is fitted, so it is never cut.
fn draw_thumb(painter: &egui::Painter, area: Rect, img: Thumb, rot: u16) {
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
