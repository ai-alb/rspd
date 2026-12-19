//! The split tool of the page preview (I12): one line across a picture cuts it into two pages, for a scan of two
//! book pages. Apply gives the card two cropped pages: the pixels outside each half are cut, nothing is only hidden.

use std::sync::Arc;

use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, Id, Key, Order, Rect, Sense, Stroke, StrokeKind};

use super::cropper::{stage, BUTTON_H, CAPTION_H, FULL_KEY, GAP};
use super::glyph::Glyph;
use super::grid::draw_thumb;
use super::look::{self, Role};
use super::theme;
use crate::model::crop::Crop;
use crate::model::page::{Item, Page};
use crate::thumbs::{bucket, Thumbs};

/// Smallest side of a half in picture pixels.
const MIN_SIDE: f32 = 8.0;
/// How far from the line the pointer still shows the resize cursor.
const TOL: f32 = 10.0;

/// The line being edited. `at` = distance in picture pixels from the left (vertical line) or top of the kept part.
#[derive(Clone, Copy)]
pub struct SplitEdit {
    vertical: bool,
    at: f32,
    /// The right (or lower) half becomes the earlier page.
    reverse: bool,
    holding: bool,
}

fn axis_len(r: Crop, vertical: bool) -> f32 {
    if vertical {
        r.w as f32
    } else {
        r.h as f32
    }
}

/// The two pages for a line `at` pixels into `region`, the earlier page first. `None` when the line is not inside.
fn parts(region: Crop, vertical: bool, at: f32, reverse: bool) -> Option<(Crop, Crop)> {
    let (a, b) = region.halves(vertical, at.round().max(0.0) as u32)?;
    Some(if reverse { (b, a) } else { (a, b) })
}

impl SplitEdit {
    /// Starts with the line in the middle of the kept part, across its longer side. `None` for a page that is not a picture.
    pub fn start(page: &Page) -> Option<Self> {
        let r = page.region()?;
        let vertical = r.w >= r.h;
        Some(Self { vertical, at: axis_len(r, vertical) / 2.0, reverse: false, holding: false })
    }

    fn flip(&mut self, r: Crop) {
        self.vertical = !self.vertical;
        self.at = axis_len(r, self.vertical) / 2.0;
    }

    /// Puts the line at `at` pixels, at least `MIN_SIDE` (or half the part when it is smaller) from both edges.
    fn put(&mut self, at: f32, r: Crop) {
        let len = axis_len(r, self.vertical);
        let lo = MIN_SIDE.min(len / 2.0);
        self.at = at.clamp(lo, len - lo);
    }
}

/// What the person did this frame.
pub enum Outcome {
    Stay,
    Cancel,
    /// Apply: the two parts of the picture, the earlier page first.
    Apply(Crop, Crop),
}

/// Draws the tool over the whole window for `item` (a picture page) and handles it.
pub fn show(ctx: &egui::Context, thumbs: &mut Thumbs, item: &Item, edit: &mut SplitEdit) -> Outcome {
    let page = &item.page;
    let (Some((fw, fh)), Some(full), Some(region)) = (page.full_size(), page.cropped(page.key ^ FULL_KEY, None), page.region()) else {
        return Outcome::Cancel;
    };
    let full = Arc::new(full);
    let (fwf, fhf) = (fw as f32, fh as f32);
    let screen = ctx.content_rect();
    let (fit, cap_y) = stage(ctx, fwf, fhf);
    let scale = (fit.width() / fwf.max(1.0)).max(1e-6);

    thumbs.keep_only(full.key);
    thumbs.want(&[(full.clone(), bucket(fit.width() * ctx.pixels_per_point()))]);
    let thumb = thumbs.get(full.key);
    let failed = thumbs.failed(full.key);

    let to_screen = |x: f32, y: f32| pos2(fit.left() + x * scale, fit.top() + y * scale);
    let kept = Rect::from_min_max(to_screen(region.x as f32, region.y as f32), to_screen((region.x + region.w) as f32, (region.y + region.h) as f32));

    let mut outcome = Outcome::Stay;
    let mut flip = false;
    egui::Area::new(Id::unique("split area")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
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

        // the line follows the pointer while it is pressed inside the kept part
        let response = ui.interact(kept.expand(TOL), ui.make_persistent_id("split zone"), Sense::click_and_drag());
        if response.drag_started() || response.clicked() {
            edit.holding = true;
        }
        if response.drag_stopped() || response.clicked() {
            // a click moves the line once, then lets go
            if let Some(p) = response.interact_pointer_pos() {
                let at = if edit.vertical { (p.x - kept.left()) / scale } else { (p.y - kept.top()) / scale };
                if edit.holding {
                    edit.put(at, region);
                }
            }
            edit.holding = false;
        } else if response.dragged() && edit.holding {
            if let Some(p) = response.interact_pointer_pos() {
                edit.put(if edit.vertical { (p.x - kept.left()) / scale } else { (p.y - kept.top()) / scale }, region);
            }
        }
        if response.hovered() || edit.holding {
            ui.ctx().set_cursor_icon(if edit.vertical { CursorIcon::ResizeHorizontal } else { CursorIcon::ResizeVertical });
        }

        // the dimmed part outside the crop, the two halves, the line
        let dim = Color32::from_black_alpha(150);
        painter.rect_filled(Rect::from_min_max(fit.min, pos2(fit.right(), kept.top())), 0.0, dim);
        painter.rect_filled(Rect::from_min_max(pos2(fit.left(), kept.bottom()), fit.max), 0.0, dim);
        painter.rect_filled(Rect::from_min_max(pos2(fit.left(), kept.top()), pos2(kept.left(), kept.bottom())), 0.0, dim);
        painter.rect_filled(Rect::from_min_max(pos2(kept.right(), kept.top()), pos2(fit.right(), kept.bottom())), 0.0, dim);
        painter.rect(kept, 0.0, Color32::TRANSPARENT, Stroke::new(1.0, Color32::from_white_alpha(160)), StrokeKind::Inside);
        let line_at = edit.at * scale;
        let (first, second, line) = if edit.vertical {
            let x = kept.left() + line_at;
            (
                Rect::from_min_max(kept.min, pos2(x, kept.bottom())),
                Rect::from_min_max(pos2(x, kept.top()), kept.max),
                [pos2(x, kept.top()), pos2(x, kept.bottom())],
            )
        } else {
            let y = kept.top() + line_at;
            (
                Rect::from_min_max(kept.min, pos2(kept.right(), y)),
                Rect::from_min_max(pos2(kept.left(), y), kept.max),
                [pos2(kept.left(), y), pos2(kept.right(), y)],
            )
        };
        let (n_first, n_second) = if edit.reverse { ("2", "1") } else { ("1", "2") };
        for (half, n) in [(first, n_first), (second, n_second)] {
            let c = half.center();
            painter.circle_filled(c, 15.0, Color32::from_rgba_unmultiplied(14, 17, 22, 220));
            painter.text(c, Align2::CENTER_CENTER, n, theme::semibold(15.0), Color32::WHITE);
        }
        painter.line_segment(line, Stroke::new(3.0, Color32::BLACK.gamma_multiply(0.5)));
        painter.line_segment(line, Stroke::new(1.5, Color32::WHITE));

        let split = parts(region, edit.vertical, edit.at, edit.reverse);
        let caption = match split {
            Some((a, b)) => format!("Split: page 1 is {} \u{d7} {} px, page 2 is {} \u{d7} {} px. Press or drag to move the line.", a.w, a.h, b.w, b.h),
            None => "This picture is too small to split.".to_owned(),
        };
        painter.text(pos2(screen.center().x, cap_y), Align2::CENTER_TOP, caption, theme::regular(14.0), Color32::WHITE);

        let (cut, first_label) = if edit.vertical {
            ("Cut: left | right", if edit.reverse { "First: right" } else { "First: left" })
        } else {
            ("Cut: top | bottom", if edit.reverse { "First: bottom" } else { "First: top" })
        };
        let row: [(&str, Option<Glyph>, &str, Role, u8); 4] = [
            (cut, None, "Switch between a vertical and a horizontal line", Role::Secondary, 0),
            (first_label, None, "Which half becomes the earlier page (right to left books: the other one)", Role::Secondary, 1),
            ("Apply", Some(Glyph::Check), "Cut the picture in two pages (Enter). The pixels outside each half are gone from that page.", Role::Primary, 2),
            ("Cancel", Some(Glyph::X), "Leave the split tool, nothing changes (Esc)", Role::Secondary, 3),
        ];
        let widths: Vec<f32> = row.iter().map(|(label, icon, ..)| look::width(ui, icon.is_some(), label)).collect();
        let total_w = widths.iter().sum::<f32>() + 8.0 * (row.len() - 1) as f32;
        let mut x = screen.center().x - total_w / 2.0;
        let y = cap_y + CAPTION_H + GAP;
        for ((label, icon, tip, role, which), w) in row.into_iter().zip(widths) {
            let b = Rect::from_min_size(pos2(x, y), vec2(w, BUTTON_H));
            if look::button(ui, b, role, icon, label, tip, which != 2 || split.is_some()) {
                match which {
                    0 => flip = true,
                    1 => edit.reverse = !edit.reverse,
                    2 => {
                        if let Some((a, b)) = split {
                            outcome = Outcome::Apply(a, b);
                        }
                    }
                    _ => outcome = Outcome::Cancel,
                }
            }
            x += w + 8.0;
        }
    });
    if flip {
        edit.flip(region);
    }
    if matches!(outcome, Outcome::Stay) {
        let (esc, enter) = ctx.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Enter)));
        if esc {
            outcome = Outcome::Cancel;
        } else if enter {
            if let Some((a, b)) = parts(region, edit.vertical, edit.at, edit.reverse) {
                outcome = Outcome::Apply(a, b);
            }
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_in_order() {
        let r = Crop { x: 10, y: 0, w: 100, h: 50 };
        let (a, b) = parts(r, true, 40.4, false).unwrap();
        assert_eq!((a, b), (Crop { x: 10, y: 0, w: 40, h: 50 }, Crop { x: 50, y: 0, w: 60, h: 50 }));
        assert_eq!(parts(r, true, 40.4, true), Some((b, a)));
        assert_eq!(parts(r, false, 0.0, false), None);
    }

    #[test]
    fn line_stays_inside() {
        let r = Crop { x: 0, y: 0, w: 100, h: 6 };
        let mut e = SplitEdit { vertical: true, at: 50.0, reverse: false, holding: false };
        e.put(-5.0, r);
        assert_eq!(e.at, MIN_SIDE);
        e.put(500.0, r);
        assert_eq!(e.at, 92.0);
        e.flip(r);
        assert!(!e.vertical && e.at == 3.0);
        e.put(1.0, r);
        assert_eq!(e.at, 3.0);
    }
}
