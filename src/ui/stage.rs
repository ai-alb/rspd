//! What the crop tool and the split tool share (R41): the place of the picture in the window, the picture with its
//! backdrop, the dimmed part outside a rectangle and the row of buttons under the caption.

use eframe::egui::text::{LayoutJob, TextWrapping};
use std::sync::Arc;

use eframe::egui::{self, pos2, vec2, Align2, Color32, Painter, Rect, Stroke, StrokeKind, Ui};

use super::glyph::Glyph;
use super::grid::draw_thumb;
use super::look::{self, Role};
use super::theme;
use crate::model::page::Page;
use crate::thumbs::{bucket, Thumb, Thumbs};

pub const CAPTION_H: f32 = 20.0;
pub const BUTTON_H: f32 = 30.0;
pub const GAP: f32 = 12.0;
/// Bit set in the thumbnail key of the whole picture, so it never meets the key of the cropped page.
const FULL_KEY: u64 = 1 << 63;
/// Further bit for the picture without its straightening angle (the straighten tool turns it itself).
const PLAIN_KEY: u64 = 1 << 62;
/// Further bit for the whole PDF page of the crop tool (not the part kept).
const WHOLE_KEY: u64 = 1 << 61;

/// A page of the whole stored picture, with its own thumbnail key. Built once when a tool opens (R40), not per frame.
/// `None` for a page that is not a picture.
pub fn full_page(page: &Page) -> Option<Arc<Page>> {
    page.cropped(page.key ^ FULL_KEY, None).map(Arc::new)
}

/// The whole PDF page as it is, without its straightening angle and without the part kept by the crop tool: what the crop
/// tool of a PDF page draws. `None` for a page that is not a PDF page, or has text edits.
pub fn whole_page(page: &Page) -> Option<Arc<Page>> {
    let mut whole = page.kept(page.key ^ FULL_KEY ^ WHOLE_KEY, None)?;
    whole.skew = 0;
    Some(Arc::new(whole))
}

/// As `full_page`, but without the straightening angle the page has: the picture as stored, or the PDF page as it is.
pub fn plain_page(page: &Page) -> Option<Arc<Page>> {
    let id = page.key ^ FULL_KEY ^ PLAIN_KEY;
    let plain = match page.cropped(id, None) {
        Some(mut plain) => {
            plain.skew = 0;
            plain
        }
        // a PDF page: same page, no angle
        None => page.straightened(id, 0)?,
    };
    Some(Arc::new(plain))
}

/// The room for the picture: 92 % of the width, and the height that is left above the caption and the buttons (the html
/// stops at 78 % of the height and leaves an empty band below the buttons; the browser limit is gone, v7.0).
pub fn avail(screen: Rect) -> egui::Vec2 {
    avail_extra(screen, 0.0)
}

/// As `avail`, with `extra` px more under the caption (the slider row of the straighten tool).
pub fn avail_extra(screen: Rect, extra: f32) -> egui::Vec2 {
    vec2(screen.width() * 0.92, (screen.height() - (GAP + CAPTION_H + GAP + BUTTON_H + extra) - 16.0).max(1.0))
}

/// Where a picture of `w` x `h` px sits in the window, as large as fits in 92 % x 78 % of it with the caption and the
/// buttons below (the layout of the page preview). Returns the picture box and the y of the caption.
pub fn layout(ctx: &egui::Context, w: f32, h: f32) -> (Rect, f32) {
    layout_extra(ctx, w, h, 0.0)
}

/// As `layout`, with `extra` px of room kept under the caption for a row of its own (straighten slider).
pub fn layout_extra(ctx: &egui::Context, w: f32, h: f32, extra: f32) -> (Rect, f32) {
    let screen = ctx.content_rect();
    let avail = avail_extra(screen, extra);
    let k = (avail.x / w.max(1.0)).min(avail.y / h.max(1.0));
    let size = vec2((w * k).max(1.0), (h * k).max(1.0));
    let block = size.y + GAP + CAPTION_H + GAP + BUTTON_H + extra;
    let top = (screen.center().y - block / 2.0).max(screen.top() + 4.0);
    let fit = Rect::from_min_size(pos2(screen.center().x - size.x / 2.0, top), size);
    (fit, fit.bottom() + GAP)
}

/// Asks for the render of the whole picture at the size it is shown. Returns its texture (when ready) and whether it failed.
pub fn want_full(ctx: &egui::Context, thumbs: &mut Thumbs, full: &Arc<Page>, fit: Rect) -> (Option<Thumb>, bool) {
    thumbs.keep_only(full.key);
    thumbs.want(&[(full.clone(), bucket(fit.width() * ctx.pixels_per_point()))]);
    (thumbs.get(full.key), thumbs.failed(full.key))
}

/// The dark layer over the window and the picture on it (or the line that says why there is none).
pub fn backdrop(painter: &Painter, screen: Rect, fit: Rect, thumb: Option<Thumb>, failed: bool) {
    painter.rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(5, 7, 10, 250));
    painter.rect(fit, 0.0, Color32::WHITE, Stroke::new(1.0, theme::LINE2), StrokeKind::Outside);
    match thumb {
        Some(t) => draw_thumb(painter, fit, t, 0),
        None if failed => {
            painter.text(fit.center(), Align2::CENTER_CENTER, "Could not render the picture.", theme::regular(14.0), Color32::from_rgb(0xb0, 0x30, 0x30));
        }
        None => {
            painter.text(fit.center(), Align2::CENTER_CENTER, "Rendering\u{2026}", theme::regular(14.0), Color32::from_gray(120));
        }
    }
}

/// Dims the part of the picture box `fit` that lies outside `r` (four rectangles).
pub fn dim_outside(painter: &Painter, fit: Rect, r: Rect) {
    let dim = Color32::from_black_alpha(150);
    painter.rect_filled(Rect::from_min_max(fit.min, pos2(fit.right(), r.top())), 0.0, dim);
    painter.rect_filled(Rect::from_min_max(pos2(fit.left(), r.bottom()), fit.max), 0.0, dim);
    painter.rect_filled(Rect::from_min_max(pos2(fit.left(), r.top()), pos2(r.left(), r.bottom())), 0.0, dim);
    painter.rect_filled(Rect::from_min_max(pos2(r.right(), r.top()), pos2(fit.right(), r.bottom())), 0.0, dim);
}

/// One button of the row under the caption.
pub struct Btn<'a> {
    pub label: &'a str,
    pub icon: Option<Glyph>,
    pub tip: &'static str,
    pub role: Role,
    pub enabled: bool,
}

/// The caption line, centred at `cap_y`.
pub fn caption(painter: &Painter, screen: Rect, cap_y: f32, text: String) {
    // one line that never runs past the window: a text too long ends in an ellipsis
    let mut job = LayoutJob::simple_singleline(text, theme::regular(14.0), Color32::WHITE);
    job.wrap = TextWrapping::truncate_at_width((screen.width() - 32.0).max(1.0));
    let galley = painter.layout_job(job);
    painter.galley(pos2(screen.center().x - galley.size().x / 2.0, cap_y), galley, Color32::WHITE);
}

/// The buttons centred under the caption. Returns the index of the one clicked.
pub fn button_row(ui: &mut Ui, screen: Rect, cap_y: f32, row: &[Btn]) -> Option<usize> {
    let widths: Vec<f32> = row.iter().map(|b| look::width(ui, b.icon.is_some(), b.label)).collect();
    let total_w = widths.iter().sum::<f32>() + 8.0 * row.len().saturating_sub(1) as f32;
    let mut x = screen.center().x - total_w / 2.0;
    let y = cap_y + CAPTION_H + GAP;
    let mut clicked = None;
    for (i, (b, w)) in row.iter().zip(widths).enumerate() {
        let rect = Rect::from_min_size(pos2(x, y), vec2(w, BUTTON_H));
        if look::button(ui, rect, b.role, b.icon, b.label, b.tip, b.enabled) {
            clicked = Some(i);
        }
        x += w + 8.0;
    }
    clicked
}

/// As `button_row`, in groups: a thin line and a wide gap between groups, a narrow gap inside one (v7.2). The index
/// returned counts the buttons over all groups, in order.
pub fn button_groups(ui: &mut Ui, screen: Rect, cap_y: f32, groups: &[&[Btn]]) -> Option<usize> {
    const INNER: f32 = 4.0;
    const BETWEEN: f32 = 24.0;
    let width = |ui: &Ui, b: &Btn| look::width(ui, b.icon.is_some(), b.label).max(if b.icon.is_some() { 0.0 } else { 34.0 });
    let group_w = |ui: &Ui, g: &[Btn]| g.iter().map(|b| width(ui, b)).sum::<f32>() + INNER * g.len().saturating_sub(1) as f32;
    let total = groups.iter().map(|g| group_w(&*ui, g)).sum::<f32>() + BETWEEN * groups.len().saturating_sub(1) as f32;
    let mut x = screen.center().x - total / 2.0;
    let y = cap_y + CAPTION_H + GAP;
    let (mut clicked, mut n) = (None, 0);
    for (gi, g) in groups.iter().enumerate() {
        if gi > 0 {
            let line = x - BETWEEN / 2.0;
            ui.painter().line_segment([pos2(line, y + 5.0), pos2(line, y + BUTTON_H - 5.0)], Stroke::new(1.0, theme::LINE2));
        }
        for b in g.iter() {
            let w = width(&*ui, b);
            let rect = Rect::from_min_size(pos2(x, y), vec2(w, BUTTON_H));
            if look::button(ui, rect, b.role, b.icon, b.label, b.tip, b.enabled) {
                clicked = Some(n);
            }
            x += w + INNER;
            n += 1;
        }
        x += BETWEEN - INNER;
    }
    clicked
}
