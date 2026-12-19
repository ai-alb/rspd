//! The window around the grid: drop row, status line, password dialog.
//! Html markup 307-438, CSS 38-70, 110-129, 167-173.

use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, Layout, Margin, Rect, RichText, Sense, Shape, Stroke};

use super::look::{self, Role};
use super::{glyph, theme};

/// What the status line says.
#[derive(Default)]
pub struct Status {
    pub text: String,
    pub bad: bool,
}

/// What the person asked for in the drop zone.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Nothing,
    Files,
    Folder,
}

/// What was pressed in the bottom bar.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dock {
    Nothing,
    Create,
    Split,
    Images,
    PdfOptions,
}

/// The bottom bar, shown once there is something to say or there are pages: the status line on the left, then
/// `Split & export...` (html `#split`), `Export images...` and the `Create PDF` button (html `#go`) on the right.
pub fn dock(ui: &mut egui::Ui, status: &Status, show: bool, can_export: bool, size: &str) -> Dock {
    if !show {
        return Dock::Nothing;
    }
    let mut pressed = Dock::Nothing;
    let frame = egui::Frame::new().fill(theme::mix(theme::SURF, theme::BG, 0.94)).inner_margin(Margin::symmetric(20, 12));
    egui::Panel::bottom("dock").frame(frame).show(ui, |ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if look::flow(ui, Role::Primary, None, "Create PDF", "Save all pages as one PDF (Ctrl+S)", can_export) {
                pressed = Dock::Create;
            }
            if look::flow(ui, Role::Secondary, Some(glyph::Glyph::Cols), "Split & export\u{2026}", "Save several PDFs: a new one every N pages, one per source file, or one per page range", can_export) {
                pressed = Dock::Split;
            }
            if look::flow(ui, Role::Secondary, Some(glyph::Glyph::Grid), "Export images\u{2026}", "Save pages as PNG or JPEG pictures, into a folder or one ZIP", can_export) {
                pressed = Dock::Images;
            }
            if look::flow(ui, Role::Secondary, None, "PDF options\u{2026}", "Page size, orientation and margin of picture pages; Original or Compressed JPEG pictures", can_export) {
                pressed = Dock::PdfOptions;
            }
            if !size.is_empty() {
                ui.add_space(8.0);
                let tip = "Rough estimate of the PDF size. Pages of PDFs are counted by what the file holds for them, pictures by their file size";
                ui.label(RichText::new(size).font(theme::regular(13.0)).color(theme::MUTED)).on_hover_text(tip);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let colour = if status.bad { theme::ERR } else { theme::MUTED };
                ui.label(RichText::new(if status.text.is_empty() { " " } else { &status.text }).font(theme::regular(13.0)).color(colour));
            });
        });
    });
    pressed
}

/// The drop row: a click picks files, a click on the link a folder. Html `#drop` in its slim form
/// (`body.has-pages`, CSS 126-129): icon, text and link in one row, 10 px between icon and text, 14 px before
/// the link; the whole group is centred.
pub fn drop_zone(ui: &mut egui::Ui, adding: bool) -> Pick {
    const MAIN: &str = "Drop PDFs or images here, or click to choose";
    const LINK: &str = "or add a folder\u{2026}";
    let width = ui.available_width();
    let (card, response) = ui.allocate_exact_size(vec2(width, 48.0), Sense::click());
    let main_w = ui.painter().layout_no_wrap(MAIN.to_owned(), theme::regular(14.7), theme::TEXT).size().x;
    let link_w = ui.painter().layout_no_wrap(LINK.to_owned(), theme::regular(13.0), theme::TEXT).size().x;
    let left = card.center().x - (20.0 + 10.0 + main_w + 14.0 + link_w) / 2.0;
    let link_left = left + 30.0 + main_w + 14.0;
    let link = Rect::from_min_size(pos2(link_left, card.center().y - 12.0), vec2(link_w, 24.0)).expand2(vec2(6.0, 0.0));
    let link_response = ui.interact(link, ui.scope_id().with("folder link"), Sense::click());
    let hot = response.hovered() && !link_response.hovered();
    let painter = ui.painter();
    let fill = if hot { theme::mix(theme::ACCENT, theme::SURF, 0.10) } else { theme::SURF };
    painter.rect_filled(card, 12.0, fill);
    let edge = if hot { theme::ACCENT_TEXT } else { theme::LINE2 };
    painter.extend(Shape::dashed_line(&rounded_outline(card.shrink(1.0), 11.0), Stroke::new(2.0, edge), 6.0, 4.0));
    glyph::draw(painter, Rect::from_center_size(pos2(left + 10.0, card.center().y), vec2(20.0, 20.0)), glyph::Glyph::Upload, theme::ACCENT_TEXT);
    painter.text(pos2(left + 30.0, card.center().y), Align2::LEFT_CENTER, MAIN, theme::regular(14.7), theme::TEXT);
    let link_colour = if link_response.hovered() { Color32::WHITE } else { theme::ACCENT_TEXT };
    painter.text(pos2(link_left, card.center().y), Align2::LEFT_CENTER, LINK, theme::regular(13.0), link_colour);
    let link_response = link_response.on_hover_text("Add the files directly inside a folder");
    let response = response.on_hover_text("Choose PDFs and images (you can also drop them anywhere on the window)");
    if adding {
        Pick::Nothing
    } else if link_response.clicked() {
        Pick::Folder
    } else if response.clicked() {
        Pick::Files
    } else {
        Pick::Nothing
    }
}

/// Dim the window and say where to drop (html `#drop.over`).
pub fn drop_overlay(ctx: &egui::Context) {
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop overlay"));
    let painter = ctx.layer_painter(layer);
    let r = ctx.content_rect().shrink(10.0);
    painter.rect_filled(r, 16.0, Color32::from_rgba_unmultiplied(18, 30, 56, 191));
    painter.extend(Shape::dashed_line(&rounded_outline(r.shrink(1.0), 15.0), Stroke::new(2.0, theme::ACCENT_TEXT), 6.0, 4.0));
    painter.text(r.center(), Align2::CENTER_CENTER, "Drop PDFs and images here", theme::semibold(16.8), theme::TEXT);
}

/// A password being asked for.
pub struct PasswordAsk {
    pub name: String,
    pub wrong: bool,
    pub text: String,
}

pub enum PasswordAnswer {
    Waiting,
    Given(String),
    Cancelled,
}

/// The password box. Enter opens, Esc cancels.
pub fn password(ctx: &egui::Context, ask: &mut PasswordAsk) -> PasswordAnswer {
    let mut answer = PasswordAnswer::Waiting;
    let shadow = egui::Shadow { offset: [0, 14], blur: 36, spread: 0, color: Color32::from_black_alpha(128) };
    let frame = egui::Frame::new()
        .fill(theme::SURF2)
        .stroke(Stroke::new(1.0, theme::LINE2))
        .corner_radius(12)
        .inner_margin(Margin::symmetric(22, 18))
        .shadow(shadow);
    egui::Window::new("Password")
        .id(egui::Id::unique("password window"))
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new("Password needed").font(theme::semibold(16.0)).color(theme::TEXT));
            ui.add_space(6.0);
            ui.label(RichText::new(format!("\"{}\" is password-protected.", ask.name)).font(theme::regular(13.0)).color(theme::MUTED));
            if ask.wrong {
                ui.add_space(4.0);
                ui.label(RichText::new("That password did not work. Try again.").font(theme::regular(13.0)).color(theme::ERR));
            }
            ui.add_space(10.0);
            let edit = egui::TextEdit::singleline(&mut ask.text).password(true).desired_width(f32::INFINITY).hint_text("Password");
            let response = ui.add(edit);
            if !response.has_focus() {
                response.request_focus();
            }
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(14.0);
            let mut open = enter;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                open |= look::flow(ui, Role::Primary, None, "Open", "Open the PDF with this password", true);
                if look::flow(ui, Role::Secondary, None, "Cancel", "Skip this file (Esc)", true) {
                    answer = PasswordAnswer::Cancelled;
                }
            });
            if open {
                answer = PasswordAnswer::Given(std::mem::take(&mut ask.text));
            }
        });
    if matches!(answer, PasswordAnswer::Waiting) && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        answer = PasswordAnswer::Cancelled;
    }
    answer
}

/// Closed path round a rounded rectangle, for the dashed border.
fn rounded_outline(r: Rect, radius: f32) -> Vec<egui::Pos2> {
    const STEPS: u8 = 8;
    // corner centres clockwise from the top right, each with the angle its arc starts at
    let corners = [
        (pos2(r.right() - radius, r.top() + radius), -90.0_f32),
        (pos2(r.right() - radius, r.bottom() - radius), 0.0),
        (pos2(r.left() + radius, r.bottom() - radius), 90.0),
        (pos2(r.left() + radius, r.top() + radius), 180.0),
    ];
    let mut path = Vec::new();
    for (centre, start) in corners {
        for i in 0..=STEPS {
            let a = (start + 90.0 * f32::from(i) / f32::from(STEPS)).to_radians();
            path.push(centre + radius * vec2(a.cos(), a.sin()));
        }
    }
    if let Some(&first) = path.first() {
        path.push(first);
    }
    path
}
