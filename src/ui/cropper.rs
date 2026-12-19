//! The crop tool of the page preview (I12): the whole picture with a rectangle on it. Drag an edge, a corner or the
//! inside. Apply cuts the pixels outside the rectangle: the page gets a new, smaller picture, nothing is only hidden.

use std::sync::Arc;

use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, Id, Key, Order, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use super::glyph::Glyph;
use super::grid::draw_thumb;
use super::look::{self, Role};
use super::theme;
use crate::model::crop::Crop;
use crate::model::page::{Item, Page};
use crate::thumbs::{bucket, Thumbs};

pub(super) const CAPTION_H: f32 = 20.0;
pub(super) const BUTTON_H: f32 = 30.0;
pub(super) const GAP: f32 = 12.0;
/// How far from an edge the pointer still holds it.
const TOL: f32 = 10.0;
/// Smallest side of the rectangle in picture pixels.
const MIN_SIDE: f32 = 8.0;
const HANDLE: f32 = 9.0;
/// Bit set in the thumbnail key of the whole picture, so it never meets the key of the cropped page.
pub(super) const FULL_KEY: u64 = 1 << 63;

/// What the pointer holds.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Grab {
    /// One or two edges (a corner holds two).
    Edges { left: bool, top: bool, right: bool, bottom: bool },
    /// The whole rectangle.
    Move,
}

impl Grab {
    fn cursor(self) -> CursorIcon {
        match self {
            Self::Move => CursorIcon::Move,
            Self::Edges { left, top, right, bottom } => match ((left, right), (top, bottom)) {
                ((true, _), (true, _)) | ((_, true), (_, true)) => CursorIcon::ResizeNwSe,
                ((true, _), (_, true)) | ((_, true), (true, _)) => CursorIcon::ResizeNeSw,
                ((false, false), _) => CursorIcon::ResizeVertical,
                _ => CursorIcon::ResizeHorizontal,
            },
        }
    }
}

/// The rectangle being edited, in pixels of the whole picture as shown.
#[derive(Clone, Copy)]
pub struct CropEdit {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    grab: Option<Grab>,
}

/// `v` inside `lo` to `hi` (never panics, whatever the order).
fn within(v: f32, lo: f32, hi: f32) -> f32 {
    v.max(lo).min(hi.max(lo))
}

impl CropEdit {
    /// Starts on the crop the page has, else on the picture with a tenth cut off every side. `None` for a page that is not a picture.
    pub fn start(page: &Page) -> Option<Self> {
        let (fw, fh) = page.full_size()?;
        let (fw, fh) = (fw as f32, fh as f32);
        let (x0, y0, x1, y1) = match page.crop {
            Some(c) => (c.x as f32, c.y as f32, (c.x + c.w) as f32, (c.y + c.h) as f32),
            None => (fw * 0.1, fh * 0.1, fw * 0.9, fh * 0.9),
        };
        Some(Self { x0, y0, x1, y1, grab: None })
    }

    fn whole(&mut self, fw: f32, fh: f32) {
        (self.x0, self.y0, self.x1, self.y1) = (0.0, 0.0, fw, fh);
    }

    /// The pointer moved by `d` picture pixels while holding `grab`.
    fn drag(&mut self, grab: Grab, d: Vec2, fw: f32, fh: f32) {
        let min_w = MIN_SIDE.min(fw);
        let min_h = MIN_SIDE.min(fh);
        match grab {
            Grab::Move => {
                let (w, h) = (self.x1 - self.x0, self.y1 - self.y0);
                self.x0 = within(self.x0 + d.x, 0.0, fw - w);
                self.y0 = within(self.y0 + d.y, 0.0, fh - h);
                self.x1 = self.x0 + w;
                self.y1 = self.y0 + h;
            }
            Grab::Edges { left, top, right, bottom } => {
                if left {
                    self.x0 = within(self.x0 + d.x, 0.0, self.x1 - min_w);
                }
                if right {
                    self.x1 = within(self.x1 + d.x, self.x0 + min_w, fw);
                }
                if top {
                    self.y0 = within(self.y0 + d.y, 0.0, self.y1 - min_h);
                }
                if bottom {
                    self.y1 = within(self.y1 + d.y, self.y0 + min_h, fh);
                }
            }
        }
    }

    fn crop(&self, fw: u32, fh: u32) -> Option<Crop> {
        Crop::new(self.x0, self.y0, self.x1, self.y1, fw, fh)
    }
}

/// What the person did this frame.
pub enum Outcome {
    Stay,
    Cancel,
    /// Apply: the part to keep, `None` = the whole picture (no crop).
    Apply(Option<Crop>),
}

/// Where a picture of `w` x `h` px sits in the window, as large as fits in 92 % x 78 % of it with the caption and the
/// buttons below (the layout of the page preview). Returns the picture box and the y of the caption.
pub(super) fn stage(ctx: &egui::Context, w: f32, h: f32) -> (Rect, f32) {
    let screen = ctx.content_rect();
    let avail = vec2(screen.width() * 0.92, screen.height() * 0.78);
    let k = (avail.x / w.max(1.0)).min(avail.y / h.max(1.0));
    let size = vec2((w * k).max(1.0), (h * k).max(1.0));
    let block = size.y + GAP + CAPTION_H + GAP + BUTTON_H;
    let top = (screen.center().y - block / 2.0).max(screen.top() + 4.0);
    let fit = Rect::from_min_size(pos2(screen.center().x - size.x / 2.0, top), size);
    (fit, fit.bottom() + GAP)
}

/// What the pointer at `p` would hold on the rectangle `r` (screen points).
fn hit(r: Rect, p: Pos2) -> Option<Grab> {
    if !r.expand(TOL).contains(p) {
        return None;
    }
    // a side shorter than two tolerances: the nearer edge wins
    let near = |a: f32, b: f32, v: f32| -> (bool, bool) {
        let (da, db) = ((v - a).abs(), (v - b).abs());
        (da <= TOL && da <= db, db <= TOL && db < da)
    };
    let (left, right) = near(r.left(), r.right(), p.x);
    let (top, bottom) = near(r.top(), r.bottom(), p.y);
    if left || right || top || bottom {
        Some(Grab::Edges { left, top, right, bottom })
    } else if r.contains(p) {
        Some(Grab::Move)
    } else {
        None
    }
}

/// Draws the tool over the whole window for `item` (a picture page) and handles it.
pub fn show(ctx: &egui::Context, thumbs: &mut Thumbs, item: &Item, edit: &mut CropEdit) -> Outcome {
    let page = &item.page;
    let (Some((fw, fh)), Some(full)) = (page.full_size(), page.cropped(page.key ^ FULL_KEY, None)) else {
        return Outcome::Cancel;
    };
    let full = Arc::new(full);
    let (fwf, fhf) = (fw as f32, fh as f32);
    let screen = ctx.content_rect();
    // the picture as it is stored, not turned: the crop is in its pixels
    let (fit, cap_y) = stage(ctx, fwf, fhf);
    let scale = fit.width() / fwf.max(1.0);

    thumbs.keep_only(full.key);
    thumbs.want(&[(full.clone(), bucket(fit.width() * ctx.pixels_per_point()))]);
    let thumb = thumbs.get(full.key);
    let failed = thumbs.failed(full.key);

    let mut outcome = Outcome::Stay;
    egui::Area::new(Id::unique("crop area")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::click());
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(5, 7, 10, 224));
        painter.rect(fit, 0.0, Color32::WHITE, Stroke::new(1.0, theme::LINE2), StrokeKind::Outside);
        match thumb {
            Some(t) => draw_thumb(&painter, fit, t, 0),
            None if failed => {
                painter.text(fit.center(), Align2::CENTER_CENTER, "Could not render the picture.", theme::regular(14.0), Color32::from_rgb(0xb0, 0x30, 0x30));
            }
            None => {
                painter.text(fit.center(), Align2::CENTER_CENTER, "Rendering\u{2026}", theme::regular(14.0), Color32::from_gray(120));
            }
        }

        // the rectangle: edges, corners and the inside are held by the pointer
        let zone = fit.expand(TOL);
        let response = ui.interact(zone, ui.make_persistent_id("crop zone"), Sense::drag());
        let to_screen = |x: f32, y: f32| pos2(fit.left() + x * scale, fit.top() + y * scale);
        let current = |e: &CropEdit| Rect::from_min_max(to_screen(e.x0, e.y0), to_screen(e.x1, e.y1));
        if response.drag_started() {
            edit.grab = response.interact_pointer_pos().and_then(|p| hit(current(&*edit), p));
        }
        if response.dragged() {
            if let Some(grab) = edit.grab {
                edit.drag(grab, response.drag_delta() / scale.max(1e-6), fwf, fhf);
            }
        }
        if response.drag_stopped() {
            edit.grab = None;
        }
        let r = current(&*edit);
        let holding = edit.grab.or_else(|| response.hover_pos().and_then(|p| hit(r, p)));
        if let Some(grab) = holding {
            ui.ctx().set_cursor_icon(grab.cursor());
        }

        let dim = Color32::from_black_alpha(150);
        painter.rect_filled(Rect::from_min_max(fit.min, pos2(fit.right(), r.top())), 0.0, dim);
        painter.rect_filled(Rect::from_min_max(pos2(fit.left(), r.bottom()), fit.max), 0.0, dim);
        painter.rect_filled(Rect::from_min_max(pos2(fit.left(), r.top()), pos2(r.left(), r.bottom())), 0.0, dim);
        painter.rect_filled(Rect::from_min_max(pos2(r.right(), r.top()), pos2(fit.right(), r.bottom())), 0.0, dim);
        painter.rect(r, 0.0, Color32::TRANSPARENT, Stroke::new(1.5, Color32::WHITE), StrokeKind::Inside);
        let (cx, cy) = (r.center().x, r.center().y);
        for p in [r.left_top(), pos2(cx, r.top()), r.right_top(), pos2(r.left(), cy), pos2(r.right(), cy), r.left_bottom(), pos2(cx, r.bottom()), r.right_bottom()] {
            painter.rect(Rect::from_center_size(p, vec2(HANDLE, HANDLE)), 2.0, Color32::WHITE, Stroke::new(1.0, theme::ACCENT), StrokeKind::Outside);
        }

        let crop = edit.crop(fw, fh);
        let (cw, ch) = crop.map_or((fw, fh), |c| (c.w, c.h));
        let caption = format!("Crop: keep {cw} \u{d7} {ch} px of {fw} \u{d7} {fh}. Drag an edge, a corner or the inside.");
        painter.text(pos2(screen.center().x, cap_y), Align2::CENTER_TOP, caption, theme::regular(14.0), Color32::WHITE);

        let row: [(&str, Option<Glyph>, &str, Role, u8); 3] = [
            ("Apply", Some(Glyph::Check), "Cut away everything outside the rectangle (Enter). The pixels outside are gone from the page.", Role::Primary, 0),
            ("Whole picture", None, "Put the rectangle on the whole picture; Apply then removes the crop", Role::Secondary, 1),
            ("Cancel", Some(Glyph::X), "Leave the crop tool, nothing changes (Esc)", Role::Secondary, 2),
        ];
        let widths: Vec<f32> = row.iter().map(|(label, icon, ..)| look::width(ui, icon.is_some(), label)).collect();
        let total_w = widths.iter().sum::<f32>() + 8.0 * (row.len() - 1) as f32;
        let mut x = screen.center().x - total_w / 2.0;
        let y = cap_y + CAPTION_H + GAP;
        for ((label, icon, tip, role, which), w) in row.into_iter().zip(widths) {
            let b = Rect::from_min_size(pos2(x, y), vec2(w, BUTTON_H));
            if look::button(ui, b, role, icon, label, tip, true) {
                match which {
                    0 => outcome = Outcome::Apply(crop),
                    1 => edit.whole(fwf, fhf),
                    _ => outcome = Outcome::Cancel,
                }
            }
            x += w + 8.0;
        }
    });
    if matches!(outcome, Outcome::Stay) {
        let (esc, enter) = ctx.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Enter)));
        if esc {
            outcome = Outcome::Cancel;
        } else if enter {
            outcome = Outcome::Apply(edit.crop(fw, fh));
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect::from_min_max(pos2(100.0, 100.0), pos2(300.0, 200.0))
    }

    #[test]
    fn hit_edges_corners_inside() {
        assert_eq!(hit(rect(), pos2(100.0, 150.0)), Some(Grab::Edges { left: true, top: false, right: false, bottom: false }));
        assert_eq!(hit(rect(), pos2(300.0, 200.0)), Some(Grab::Edges { left: false, top: false, right: true, bottom: true }));
        assert_eq!(hit(rect(), pos2(200.0, 150.0)), Some(Grab::Move));
        assert_eq!(hit(rect(), pos2(400.0, 150.0)), None);
    }

    #[test]
    fn drag_stays_inside_and_keeps_size() {
        let mut e = CropEdit { x0: 10.0, y0: 10.0, x1: 60.0, y1: 40.0, grab: None };
        e.drag(Grab::Move, vec2(1000.0, 1000.0), 100.0, 80.0);
        assert_eq!((e.x0, e.y0, e.x1, e.y1), (50.0, 50.0, 100.0, 80.0));
        e.drag(Grab::Edges { left: true, top: false, right: false, bottom: false }, vec2(1000.0, 0.0), 100.0, 80.0);
        assert!(e.x1 - e.x0 >= MIN_SIDE - 1e-3 && e.x0 <= e.x1);
        e.drag(Grab::Edges { left: false, top: false, right: true, bottom: true }, vec2(-1000.0, -1000.0), 100.0, 80.0);
        assert!(e.x1 - e.x0 >= MIN_SIDE - 1e-3 && e.y1 - e.y0 >= MIN_SIDE - 1e-3);
    }
}
