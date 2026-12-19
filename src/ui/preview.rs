//! The page preview: one big page over a dark layer, caption, Save image / Prev / Next / Close
//! (html `dialog.pv`, 849-882, CSS 217-219). Esc and a click beside the page close it, Left and Right step.

use eframe::egui::{self, pos2, vec2, Align2, Color32, Id, Order, Rect, Sense, Stroke, StrokeKind};

use super::glyph::Glyph;
use super::grid::draw_thumb;
use super::look::{self, Role};
use super::theme;
use crate::model::page::{Item, PageSrc};
use crate::thumbs::{bucket, Thumbs};

/// What the person did this frame.
pub enum Answer {
    Waiting,
    Close,
    /// Another page: -1 earlier, 1 later (the app keeps the number inside the list).
    Step(i64),
    Save,
}

const CAPTION_H: f32 = 20.0;
const BUTTON_H: f32 = 30.0;
const GAP: f32 = 12.0;

/// Draws the preview of `item` (card `index` of `total`) over the whole window.
pub fn show(ctx: &egui::Context, thumbs: &mut Thumbs, item: &Item, index: usize, total: usize, saving: bool) -> Answer {
    let screen = ctx.content_rect();
    let page = &item.page;
    let caption = match page.pdf_page_no() {
        Some(n) => format!("{} \u{b7} p.{}  ({} of {})", page.name(), n, index + 1, total),
        None => format!("{}  ({} of {})", page.name(), index + 1, total),
    };
    // the page as turned, as large as fits in 92 % x 78 % of the window (html max-width / max-height)
    let turned = item.rot % 180 == 90;
    let (pw, ph) = if turned { (page.h, page.w) } else { (page.w, page.h) };
    let avail = vec2(screen.width() * 0.92, screen.height() * 0.78);
    let k = (avail.x / pw.max(1.0)).min(avail.y / ph.max(1.0));
    let size = vec2((pw * k).max(1.0), (ph * k).max(1.0));
    let block = size.y + GAP + CAPTION_H + GAP + BUTTON_H;
    let top = (screen.center().y - block / 2.0).max(screen.top() + 4.0);
    let image = Rect::from_min_size(pos2(screen.center().x - size.x / 2.0, top), size);

    // the picture: rendered at the pixels the box has on the screen (one big texture at a time)
    let blank = matches!(page.src, PageSrc::Blank { .. });
    if !blank {
        let unturned_w = if turned { image.height() } else { image.width() };
        thumbs.keep_only(page.key);
        thumbs.want(&[(page.clone(), bucket(unturned_w * ctx.pixels_per_point()))]);
    }
    let thumb = if blank { None } else { thumbs.get(page.key) };
    let failed = !blank && thumbs.failed(page.key);

    let mut answer = Answer::Waiting;
    egui::Area::new(Id::unique("preview area")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let (rect, bg) = ui.allocate_exact_size(screen.size(), Sense::click());
        let painter = ui.painter().clone();
        painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(5, 7, 10, 224));
        painter.rect(image, 0.0, Color32::WHITE, Stroke::new(1.0, theme::LINE2), StrokeKind::Outside);
        match thumb {
            Some(t) => draw_thumb(&painter, image, t, item.rot),
            None if failed => {
                painter.text(image.center(), Align2::CENTER_CENTER, "Could not render the preview.", theme::regular(14.0), Color32::from_rgb(0xb0, 0x30, 0x30));
            }
            None if !blank => {
                painter.text(image.center(), Align2::CENTER_CENTER, "Rendering\u{2026}", theme::regular(14.0), Color32::from_gray(120));
            }
            None => {}
        }
        let cap_y = image.bottom() + GAP;
        painter.text(pos2(screen.center().x, cap_y), Align2::CENTER_TOP, caption, theme::regular(14.0), Color32::WHITE);

        // html order: Save image, Prev, Next, Close
        let row: [(&str, Glyph, &str, bool, Answer); 4] = [
            ("Save image", Glyph::Download, "Save this page as an image (Export images window format and sharpness)", !saving, Answer::Save),
            ("Prev", Glyph::Prev, "Previous page (Left arrow)", index > 0, Answer::Step(-1)),
            ("Next", Glyph::Next, "Next page (Right arrow)", index + 1 < total, Answer::Step(1)),
            ("Close", Glyph::X, "Close the preview (Esc)", true, Answer::Close),
        ];
        let widths: Vec<f32> = row.iter().map(|(label, ..)| look::width(ui, true, label)).collect();
        let total_w = widths.iter().sum::<f32>() + 8.0 * (row.len() - 1) as f32;
        let mut x = screen.center().x - total_w / 2.0;
        let y = cap_y + CAPTION_H + GAP;
        for ((label, icon, tip, enabled, result), w) in row.into_iter().zip(widths) {
            let r = Rect::from_min_size(pos2(x, y), vec2(w, BUTTON_H));
            if look::button(ui, r, Role::Secondary, Some(icon), label, tip, enabled) {
                answer = result;
            }
            x += w + 8.0;
        }
        // a click beside the page and the buttons closes (html: the click must hit the dialog itself)
        if bg.clicked() && matches!(answer, Answer::Waiting) {
            if let Some(p) = bg.interact_pointer_pos() {
                if !image.contains(p) && p.y < y {
                    answer = Answer::Close;
                }
            }
        }
    });
    if matches!(answer, Answer::Waiting) {
        let (esc, left, right) = ctx.input(|i| (i.key_pressed(egui::Key::Escape), i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
        if esc {
            answer = Answer::Close;
        } else if left {
            answer = Answer::Step(-1);
        } else if right {
            answer = Answer::Step(1);
        }
    }
    answer
}
