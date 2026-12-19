//! The help window (html `.help-pop`, CSS 73-98, markup 313-335): how it works, file types, shortcuts, two notes.
//! Opened by the Help button, `?` or F1; closed by the same, the X or Esc. Only says what this build does.

use eframe::egui::{self, vec2, Align, Align2, Color32, Layout, Margin, RichText, Sense, Stroke};

use super::glyph::{self, Glyph};
use super::look;
use super::theme;

/// Rows of the shortcut list: the keys (`+` is drawn as plain text) and what they do.
const KEYS: [(&[&str], &str); 18] = [
    (&["Drag"], "on empty space: select pages"),
    (&["Drag"], "a page: move it (all selected pages together)"),
    (&["Shift", "+", "Click"], "select a range"),
    (&["Ctrl", "+", "Click"], "add or remove one page"),
    (&["Arrows"], "move between pages"),
    (&["Space"], "select the page in focus"),
    (&["Alt", "+", "Arrows"], "move the page in focus"),
    (&["Delete"], "remove selected pages"),
    (&["R"], "rotate right (Shift+R: left)"),
    (&["D"], "duplicate selected pages"),
    (&["Ctrl", "+", "A"], "select all"),
    (&["Ctrl", "+", "Z"], "undo (Ctrl+Y: redo)"),
    (&["Ctrl", "+", "V"], "paste copied files or a picture"),
    (&["Ctrl", "+", "S"], "create the PDF"),
    (&["Ctrl", "+", "Wheel"], "thumbnails bigger or smaller"),
    (&["Esc"], "cancel a drag, clear the selection"),
    (&["?"], "this help"),
    (&["F1"], "this help"),
];

/// Draws the window. True when it should close.
pub fn show(ctx: &egui::Context) -> bool {
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    let shadow = egui::Shadow { offset: [0, 14], blur: 36, spread: 0, color: Color32::from_black_alpha(128) };
    let frame = egui::Frame::new()
        .fill(theme::SURF2)
        .stroke(Stroke::new(1.0, theme::LINE2))
        .corner_radius(12)
        .inner_margin(Margin::symmetric(18, 16))
        .shadow(shadow);
    let tall = (ctx.content_rect().height() - 120.0).max(200.0);
    egui::Window::new("Help")
        .id(egui::Id::unique("help window"))
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(520.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("How it works").font(theme::semibold(16.8)).color(theme::TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if look::icon_flow(ui, Glyph::X, "Close (Esc)", true) {
                        close = true;
                    }
                    badge(ui, "Private \u{b7} runs on your device");
                });
            });
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(tall).auto_shrink([false, true]).show(ui, |ui| {
                steps(ui);
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    for kind in ["PDF", "JPG", "PNG", "WebP", "GIF", "BMP"] {
                        chip(ui, kind);
                    }
                });
                section(ui, "Shortcuts");
                egui::Grid::new("help keys").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                    for (keys, what) in KEYS {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for key in keys {
                                if *key == "+" {
                                    ui.label(RichText::new("+").font(theme::regular(13.0)).color(theme::MUTED));
                                } else {
                                    kbd(ui, key);
                                }
                            }
                        });
                        ui.label(RichText::new(what).font(theme::regular(13.0)).color(theme::MUTED));
                        ui.end_row();
                    }
                });
                ui.add_space(4.0);
                callout(ui, theme::ACCENT_TEXT, "New files land after the selected page, or at the end if nothing is selected.");
                callout(ui, Color32::from_rgb(0xf5, 0xb9, 0x4a), "Password-protected PDF? You are asked for the password when you add it.");
            });
        });
    close
}

/// The three steps side by side (html `.steps`).
fn steps(ui: &mut egui::Ui) {
    let set: [(Glyph, &str, &str); 3] = [
        (Glyph::Upload, "1 \u{b7} Add", "Drop, pick or paste PDFs, images or a folder."),
        (Glyph::Grid, "2 \u{b7} Arrange", "Drag to reorder, rotate, delete, duplicate."),
        (Glyph::FileP, "3 \u{b7} Save", "One PDF (Ctrl+S), or each page as an image."),
    ];
    ui.columns(3, |columns| {
        for (column, (icon, title, text)) in columns.iter_mut().zip(set) {
            egui::Frame::new()
                .fill(theme::SURF)
                .stroke(Stroke::new(1.0, theme::LINE))
                .corner_radius(12)
                .inner_margin(Margin::same(10))
                .show(column, |ui| {
                    ui.set_width(ui.available_width());
                    let (rect, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
                    ui.painter().rect_filled(rect, 10.0, theme::fade(theme::ACCENT, 0.2));
                    glyph::draw(ui.painter(), rect.shrink(8.0), icon, theme::ACCENT_TEXT);
                    ui.add_space(4.0);
                    ui.label(RichText::new(title).font(theme::semibold(13.6)).color(theme::TEXT));
                    ui.label(RichText::new(text).font(theme::regular(12.5)).color(theme::MUTED));
                });
        }
    });
}

/// Small caps heading (html `.hp-sec`).
fn section(ui: &mut egui::Ui, text: &str) {
    ui.add_space(14.0);
    ui.label(RichText::new(text.to_uppercase()).font(theme::semibold(11.2)).color(theme::MUTED));
    ui.add_space(6.0);
}

/// The green pill (html `.badge`).
fn badge(ui: &mut egui::Ui, text: &str) {
    let green = Color32::from_rgb(0x5f, 0xd3, 0x8a);
    egui::Frame::new()
        .fill(theme::mix(green, theme::SURF2, 0.13))
        .stroke(Stroke::new(1.0, theme::mix(green, theme::SURF2, 0.35)))
        .corner_radius(99)
        .inner_margin(Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).font(theme::semibold(12.0)).color(green));
        });
}

/// A file type tag (html `.chips span`).
fn chip(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(theme::SURF)
        .stroke(Stroke::new(1.0, theme::LINE2))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).font(theme::semibold(11.5)).color(theme::MUTED));
        });
}

/// A key cap (html `kbd`).
fn kbd(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(theme::SURF3)
        .stroke(Stroke::new(1.0, theme::LINE2))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(7, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).font(theme::semibold(12.0)).color(theme::TEXT));
        });
}

/// A note box tinted with `colour` (html `.cal`).
fn callout(ui: &mut egui::Ui, colour: Color32, text: &str) {
    ui.add_space(6.0);
    egui::Frame::new()
        .fill(theme::mix(colour, theme::SURF2, 0.11))
        .stroke(Stroke::new(1.0, theme::mix(colour, theme::SURF2, 0.32)))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(11, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).font(theme::regular(13.0)).color(theme::TEXT));
        });
}
