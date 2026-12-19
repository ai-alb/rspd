//! The PDF options window: size, orientation and margin of picture pages, picture data and quality
//! (html `size`, `orient`, `margin`, `mode`, `q`, `pdfHint`, 400-426). Pages from PDFs keep their own size.

use eframe::egui::{self, vec2, Align, Align2, Color32, Layout, Margin, RichText, Stroke};

use super::look::{self, Role};
use super::{busy, theme};
use crate::export::pdf::{Mode, Orient, Size};
use crate::settings::Prefs;

const SIZES: [(Size, &str); 5] = [
    (Size::FitA4, "Fit to image (max A4)"),
    (Size::Fit, "Fit to image (actual size)"),
    (Size::A4, "A4"),
    (Size::Letter, "US Letter"),
    (Size::IndianLegal, "Indian Legal (215 \u{d7} 345 mm)"),
];

const ORIENTS: [(Orient, &str); 3] = [(Orient::Auto, "Auto"), (Orient::Portrait, "Portrait"), (Orient::Landscape, "Landscape")];

const MARGINS: [(u32, &str); 3] = [(0, "None"), (18, "Small"), (36, "Medium")];

fn muted(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::regular(13.0)).color(theme::MUTED));
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(text).font(theme::semibold(13.0)).color(theme::TEXT));
    ui.add_space(3.0);
}

/// Shows the window over a dimmed, locked app and edits `prefs` in place. True when it is closed (Done or Esc).
pub fn show(ctx: &egui::Context, prefs: &mut Prefs) -> bool {
    busy::block(ctx);
    // Esc closes an open size list first (egui reads Esc but does not use it up)
    let list_open = egui::Popup::is_any_open(ctx);
    let mut close = false;
    let shadow = egui::Shadow { offset: [0, 14], blur: 36, spread: 0, color: Color32::from_black_alpha(128) };
    let frame = egui::Frame::new()
        .fill(theme::SURF2)
        .stroke(Stroke::new(1.0, theme::LINE2))
        .corner_radius(12)
        .inner_margin(Margin::symmetric(22, 18))
        .shadow(shadow);
    egui::Window::new("PDF options")
        .id(egui::Id::unique("pdf options window"))
        .order(egui::Order::Foreground)
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new("PDF options").font(theme::semibold(16.0)).color(theme::TEXT));
            ui.add_space(2.0);
            muted(ui, "These apply to picture pages only. Pages from PDFs keep their original size.");

            heading(ui, "Image page size");
            let label = SIZES.iter().find(|(s, _)| *s == prefs.pdf_size).map_or("", |(_, l)| *l);
            egui::ComboBox::from_id_salt("pdf size").selected_text(label).width(300.0).show_ui(ui, |ui| {
                for (s, l) in SIZES {
                    ui.selectable_value(&mut prefs.pdf_size, s, l);
                }
            });
            ui.add_space(2.0);
            muted(ui, "Fit to image: each page takes its picture's size. Max A4 shrinks big scans so no page is larger than A4.");

            heading(ui, "Image orientation");
            let fit = matches!(prefs.pdf_size, Size::FitA4 | Size::Fit);
            ui.add_enabled_ui(!fit, |ui| {
                ui.horizontal(|ui| {
                    for (o, l) in ORIENTS {
                        ui.selectable_value(&mut prefs.pdf_orient, o, l);
                    }
                });
            });
            ui.add_space(2.0);
            muted(ui, "Only matters with A4, US Letter or Indian Legal.");

            heading(ui, "Image margin");
            ui.horizontal(|ui| {
                for (m, l) in MARGINS {
                    ui.selectable_value(&mut prefs.pdf_margin, m, l);
                }
            });

            heading(ui, "Image data");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut prefs.pdf_mode, Mode::Original, "Original").on_hover_text("PNG and JPEG pictures are kept as they are");
                ui.selectable_value(&mut prefs.pdf_mode, Mode::Jpeg, "Compressed JPEG").on_hover_text("Every picture is saved again as a JPEG: smaller file, some quality loss");
            });
            ui.add_enabled_ui(prefs.pdf_mode == Mode::Jpeg, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    muted(ui, &format!("JPEG quality {}", prefs.pdf_quality.round()));
                    look::slider(ui, &mut prefs.pdf_quality, 50.0, 100.0, 180.0, "Used only with Compressed JPEG");
                });
            });

            heading(ui, "Cards");
            ui.checkbox(&mut prefs.show_orig, "Show original file type and size on pages").on_hover_text("A badge on each card: the picture's file type and size");

            ui.add_space(10.0);
            ui.label(RichText::new("Bookmarks, form fields and links in source PDFs are not carried over.").font(theme::regular(13.0)).color(theme::WARN));

            ui.add_space(16.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if look::flow(ui, Role::Primary, None, "Done", "Close; the options are remembered (Esc)", true) {
                    close = true;
                }
                let d = Prefs::default();
                let changed = prefs.pdf_size != d.pdf_size || prefs.pdf_orient != d.pdf_orient || prefs.pdf_margin != d.pdf_margin || prefs.pdf_mode != d.pdf_mode || prefs.pdf_quality != d.pdf_quality;
                if look::flow(ui, Role::Secondary, None, "Reset options", "Back to Fit to image (max A4), Auto, Small, Original, 92", changed) {
                    prefs.pdf_size = d.pdf_size;
                    prefs.pdf_orient = d.pdf_orient;
                    prefs.pdf_margin = d.pdf_margin;
                    prefs.pdf_mode = d.pdf_mode;
                    prefs.pdf_quality = d.pdf_quality;
                }
            });
        });
    if !list_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close = true;
    }
    close
}
