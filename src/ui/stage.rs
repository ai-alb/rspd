//! What the tools share (R41): the whole-page pictures they work on, the picture with its backdrop and the dimmed part
//! outside a rectangle. The frame (bars, panel) is in `chrome.rs`.

use std::sync::Arc;

use eframe::egui::{self, pos2, Align2, Color32, Painter, Rect, Stroke, StrokeKind};

use super::grid::draw_thumb;
use super::theme;
use crate::model::page::Page;
use crate::thumbs::{bucket, Thumb, Thumbs};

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
