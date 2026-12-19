//! The Export images window: format, sharpness, names, target (html `fmt`, `dpi`, `q`, `pat`, `zipOpt`, 1459-1575).
//! The rules are in `export/imgs.rs`; the work is done by `export/imgjob.rs`.

use eframe::egui::{self, vec2, Align, Align2, Color32, Layout, Margin, RichText, Stroke};

use super::look::{self, Role};
use super::{busy, theme};
use crate::export::imgs::{Dpi, Format};
use crate::settings::Prefs;

/// The sharpness choices in the list (html `#dpi`).
pub const DPIS: [(Dpi, &str); 8] = [
    (Dpi::Full, "Full size (the picture's own pixels)"),
    (Dpi::Auto, "Auto (long side about 2000 px)"),
    (Dpi::At(72), "72 DPI"),
    (Dpi::At(96), "96 DPI"),
    (Dpi::At(120), "120 DPI"),
    (Dpi::At(150), "150 DPI"),
    (Dpi::At(200), "200 DPI"),
    (Dpi::At(300), "300 DPI"),
];

/// The box while it is open.
pub struct ImagesAsk {
    pub format: Format,
    pub dpi: Dpi,
    /// JPEG quality 50 to 100.
    pub quality: f32,
    /// The `{name}` of the pattern.
    pub name: String,
    pub pattern: String,
    /// One ZIP instead of a folder.
    pub zip: bool,
    /// Only the selected pages.
    pub selected_only: bool,
    pub selected: usize,
    pub total: usize,
}

impl ImagesAsk {
    /// The options start as remembered; the name does not (html same).
    pub fn new(selected: usize, total: usize, prefs: &Prefs) -> Self {
        Self {
            format: prefs.format,
            dpi: prefs.dpi,
            quality: prefs.quality,
            name: "combined".to_owned(),
            pattern: prefs.pattern.clone(),
            zip: prefs.zip,
            selected_only: selected > 0,
            selected,
            total,
        }
    }

    /// How many pages go out.
    pub fn count(&self) -> usize {
        if self.selected_only && self.selected > 0 {
            self.selected
        } else {
            self.total
        }
    }
}

/// What the window shows about the size (made by `app/imgest.rs`).
#[derive(Default)]
pub struct Info {
    /// `Size ≈ 3.2 MB`; empty while the facts of the pages are being read.
    pub size: String,
    /// Amber line: PNG much bigger than the originals.
    pub warn: String,
    /// Sample pages made so far, and how many there will be, while Measure runs.
    pub measuring: Option<(usize, usize)>,
    /// The figure comes from sample pages made with the current options.
    pub measured: bool,
    pub can_measure: bool,
}

pub enum ImagesAnswer {
    Waiting,
    Measure,
    Go,
    Cancel,
}

fn muted(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::regular(13.0)).color(theme::MUTED));
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(text).font(theme::semibold(13.0)).color(theme::TEXT));
    ui.add_space(3.0);
}

/// The window over a dimmed, locked app. Esc cancels.
pub fn show(ctx: &egui::Context, ask: &mut ImagesAsk, info: &Info) -> ImagesAnswer {
    busy::block(ctx);
    // Esc closes an open sharpness list first (egui reads Esc but does not use it up)
    let list_open = egui::Popup::is_any_open(ctx);
    let mut answer = ImagesAnswer::Waiting;
    let shadow = egui::Shadow { offset: [0, 14], blur: 36, spread: 0, color: Color32::from_black_alpha(128) };
    let frame = egui::Frame::new()
        .fill(theme::SURF2)
        .stroke(Stroke::new(1.0, theme::LINE2))
        .corner_radius(12)
        .inner_margin(Margin::symmetric(22, 18))
        .shadow(shadow);
    egui::Window::new("Export images")
        .id(egui::Id::unique("images window"))
        .order(egui::Order::Foreground)
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(460.0);
            ui.label(RichText::new("Export pages as images").font(theme::semibold(16.0)).color(theme::TEXT));
            if ask.selected > 0 {
                ui.add_space(6.0);
                ui.checkbox(&mut ask.selected_only, format!("Selected pages only ({} of {})", ask.selected, ask.total)).on_hover_text("Untick to export every page");
            }

            heading(ui, "Format");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut ask.format, Format::Jpeg, "JPEG").on_hover_text("Smaller files; a picture that is already a JPEG is saved untouched");
                ui.selectable_value(&mut ask.format, Format::Webp, "WebP").on_hover_text("Smaller files than JPEG; a picture that is already a WebP is saved untouched");
                ui.selectable_value(&mut ask.format, Format::Png, "PNG").on_hover_text("Lossless; bigger files");
                ui.selectable_value(&mut ask.format, Format::Originals, "Originals").on_hover_text("Pictures as they are. A PDF page that is one plain JPEG gives that JPEG; other pages are rendered as JPEG");
            });
            if ask.format != Format::Png {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let kind = if ask.format == Format::Webp { "WebP" } else { "JPEG" };
                    muted(ui, &format!("{kind} quality {}", ask.quality.round()));
                    look::slider(ui, &mut ask.quality, 50.0, 100.0, 180.0, "Quality of rendered pages (a picture that is saved untouched keeps its own)");
                });
                if ask.format == Format::Originals {
                    muted(ui, "Not greyed out: pages that are not a plain picture are rendered as JPEG with this quality.");
                }
            }

            heading(ui, "Sharpness");
            let label = DPIS.iter().find(|(d, _)| *d == ask.dpi).map_or("Full size", |(_, l)| *l);
            egui::ComboBox::from_id_salt("images dpi").selected_text(label).width(300.0).show_ui(ui, |ui| {
                for (d, l) in DPIS {
                    ui.selectable_value(&mut ask.dpi, d, l);
                }
            });
            ui.add_space(2.0);
            muted(ui, "Pictures are never enlarged.");

            heading(ui, "File names");
            ui.horizontal(|ui| {
                muted(ui, "Name");
                ui.add(egui::TextEdit::singleline(&mut ask.name).desired_width(140.0)).on_hover_text("Replaces {name} in the pattern");
                muted(ui, "Pattern");
                ui.add(egui::TextEdit::singleline(&mut ask.pattern).desired_width(f32::INFINITY).hint_text("{name}-{n}")).on_hover_text("Tokens: {name} {n} {page} {src}");
            });
            ui.add_space(2.0);
            muted(ui, "{n} counts pages, {page} is the page number in its PDF, {src} the source file name.");

            heading(ui, "Save to");
            ui.horizontal(|ui| {
                ui.selectable_value(&mut ask.zip, false, "A folder").on_hover_text("Pick a folder. A name already there gets -2, -3 ...; nothing is overwritten");
                ui.selectable_value(&mut ask.zip, true, "One ZIP file").on_hover_text("All images in one ZIP");
            });

            heading(ui, "Size");
            ui.horizontal(|ui| {
                let text = if info.size.is_empty() { "Counting\u{2026}" } else { info.size.as_str() };
                let tip = "Rough, upper-end estimate from page size, sharpness, format and quality. Pictures saved as they are count their exact size. Plain text pages usually come out much smaller";
                ui.label(RichText::new(text).font(theme::regular(13.0)).color(theme::TEXT)).on_hover_text(tip);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = if info.measured { "Re-measure" } else { "Measure" };
                    let tip = "Make a few sample pages with these settings and use their real size to improve the estimate";
                    if look::flow(ui, Role::Secondary, None, label, tip, info.can_measure) {
                        answer = ImagesAnswer::Measure;
                    }
                });
            });
            if let Some((done, total)) = info.measuring {
                ui.add_space(2.0);
                muted(ui, &format!("Measuring sample page {} of {}\u{2026}", (done + 1).min(total), total));
            }
            if !info.warn.is_empty() {
                ui.add_space(2.0);
                ui.label(RichText::new(info.warn.as_str()).font(theme::regular(13.0)).color(theme::WARN));
            }

            ui.add_space(16.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let tip = if ask.zip { "Choose the ZIP file and save" } else { "Choose the folder and save" };
                if look::flow(ui, Role::Primary, None, &format!("Export {}", ask.count()), tip, ask.count() > 0) {
                    answer = ImagesAnswer::Go;
                }
                if look::flow(ui, Role::Secondary, None, "Cancel", "Close without saving (Esc)", true) {
                    answer = ImagesAnswer::Cancel;
                }
            });
        });
    if matches!(answer, ImagesAnswer::Waiting) && !list_open && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        answer = ImagesAnswer::Cancel;
    }
    answer
}
