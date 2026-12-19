//! The window around the grid: header, page count bar, drop zone, status line, password dialog.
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

/// Header with the brand and `Clear all`. True when `Clear all` was clicked.
pub fn header(ui: &mut egui::Ui, can_clear: bool) -> bool {
    let frame = egui::Frame::new().fill(theme::SURF).inner_margin(Margin::symmetric(20, 12));
    let mut clear = false;
    egui::Panel::top("header").frame(frame).show(ui, |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let (icon, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
            glyph::draw(ui.painter(), icon.shrink(2.0), glyph::Glyph::Layers, theme::ACCENT_TEXT);
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new("PDF Page Sorter & Image to PDF").font(theme::semibold(17.6)).color(theme::TEXT));
                ui.label(RichText::new("Works offline. Nothing is uploaded.").font(theme::regular(11.5)).color(theme::MUTED));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                clear = look::flow(ui, Role::Danger, Some(glyph::Glyph::Trash), "Clear all", "Remove all pages from the list", can_clear);
            });
        });
    });
    clear
}

/// What was pressed in the count bar.
#[derive(Default)]
pub struct BarAction {
    pub undo: bool,
    pub redo: bool,
}

/// The bar under the header once there are pages: the page count, undo and redo, the thumbnail size slider.
pub fn count_bar(ui: &mut egui::Ui, pages: usize, can_undo: bool, can_redo: bool, zoom: &mut f32) -> BarAction {
    let frame = egui::Frame::new().fill(theme::mix(theme::SURF, theme::BG, 0.94)).inner_margin(Margin::symmetric(20, 6));
    let mut action = BarAction::default();
    egui::Panel::top("count bar").frame(frame).show(ui, |ui| {
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let s = if pages == 1 { "" } else { "s" };
            ui.label(RichText::new(format!("{pages} page{s}")).font(theme::semibold(14.4)).color(theme::TEXT));
            ui.add_space(12.0);
            action.undo = look::icon_flow(ui, glyph::Glyph::Undo, "Undo (Ctrl+Z)", can_undo);
            action.redo = look::icon_flow(ui, glyph::Glyph::Redo, "Redo (Ctrl+Shift+Z)", can_redo);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let slider = egui::Slider::new(zoom, super::grid::ZOOM_MIN..=super::grid::ZOOM_MAX).show_value(false);
                ui.add_sized(vec2(110.0, 20.0), slider).on_hover_text("Thumbnail size (Ctrl + mouse wheel)");
                let (icon, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                glyph::draw(ui.painter(), icon, glyph::Glyph::Grid, theme::MUTED);
            });
        });
    });
    action
}

/// The status line at the bottom, shown once there is something to say or there are pages.
pub fn dock(ui: &mut egui::Ui, status: &Status, show: bool) {
    if !show {
        return;
    }
    let frame = egui::Frame::new().fill(theme::mix(theme::SURF, theme::BG, 0.94)).inner_margin(Margin::symmetric(20, 12));
    egui::Panel::bottom("dock").frame(frame).show(ui, |ui| {
        let colour = if status.bad { theme::ERR } else { theme::MUTED };
        ui.label(RichText::new(if status.text.is_empty() { " " } else { &status.text }).font(theme::regular(13.0)).color(colour));
    });
}

/// The hero text (empty list only) and the drop zone. A click on the card picks files, a click on the link a folder.
pub fn drop_zone(ui: &mut egui::Ui, has_pages: bool, adding: bool) -> Pick {
    let width = ui.available_width();
    if !has_pages {
        let (hero, _) = ui.allocate_exact_size(vec2(width, 126.0), Sense::hover());
        let p = ui.painter();
        p.text(pos2(hero.center().x, hero.top() + 58.0), Align2::CENTER_CENTER, "Sort, rotate and merge pages", theme::semibold(30.4), theme::TEXT);
        p.text(
            pos2(hero.center().x, hero.top() + 94.0),
            Align2::CENTER_CENTER,
            "Add PDFs and images, arrange the pages the way you want, then save one PDF or a set of images.",
            theme::regular(14.4),
            theme::MUTED,
        );
    }
    let height = if has_pages { 48.0 } else { 190.0 };
    let (card, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let link = if has_pages {
        Rect::from_center_size(pos2(card.right() - 100.0, card.center().y), vec2(150.0, 24.0))
    } else {
        Rect::from_center_size(pos2(card.center().x, card.top() + 160.0), vec2(150.0, 24.0))
    };
    let link_response = ui.interact(link, ui.scope_id().with("folder link"), Sense::click());
    let hot = response.hovered() && !link_response.hovered();
    let radius = if has_pages { 12.0 } else { 16.0 };
    let painter = ui.painter();
    let fill = if hot { theme::mix(theme::ACCENT, theme::SURF, 0.10) } else { theme::SURF };
    painter.rect_filled(card, radius, fill);
    let edge = if hot { theme::ACCENT_TEXT } else { theme::LINE2 };
    painter.extend(Shape::dashed_line(&rounded_outline(card.shrink(1.0), radius - 1.0), Stroke::new(2.0, edge), 6.0, 4.0));
    if has_pages {
        let icon = Rect::from_center_size(pos2(card.center().x - 150.0, card.center().y), vec2(20.0, 20.0));
        glyph::draw(painter, icon, glyph::Glyph::Upload, theme::ACCENT_TEXT);
        painter.text(
            pos2(card.center().x, card.center().y),
            Align2::CENTER_CENTER,
            "Drop PDFs or images here, or click to choose",
            theme::regular(14.7),
            theme::TEXT,
        );
    } else {
        let x = card.center().x;
        glyph::draw(painter, Rect::from_center_size(pos2(x, card.top() + 58.0), vec2(44.0, 44.0)), glyph::Glyph::Upload, theme::ACCENT_TEXT);
        painter.text(pos2(x, card.top() + 100.0), Align2::CENTER_CENTER, "Drop PDFs or images here, or click to choose", theme::semibold(17.6), theme::TEXT);
        painter.text(
            pos2(x, card.top() + 128.0),
            Align2::CENTER_CENTER,
            "PDF \u{b7} JPEG \u{b7} PNG \u{b7} WebP \u{b7} GIF \u{b7} BMP \u{2014} you can mix them",
            theme::regular(14.0),
            theme::MUTED,
        );
    }
    let link_colour = if link_response.hovered() { Color32::WHITE } else { theme::ACCENT_TEXT };
    painter.text(link.center(), Align2::CENTER_CENTER, "or add a folder\u{2026}", theme::regular(13.0), link_colour);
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
