//! The `Export settings` popover above the bottom bar: the settings of the format chosen in `Export as`.
//! PDF: picture page size, orientation, margin, picture data, quality, cards (html `size`, `orient`, `margin`,
//! `mode`, `q`, `pdfHint`, 400-426). Pictures: quality, sharpness, file names, folder or ZIP, size line
//! (html `fmt`, `dpi`, `q`, `pat`, `zipOpt`, 1459-1575). The values live in `Prefs`, so they are remembered.

use eframe::egui::{self, pos2, Align2, Rect, RichText};

use super::images::{Info, DPIS};
use super::look::{self, Role};
use super::theme;
use crate::export::imgs::{self, Dpi, Format};
use crate::export::names;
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

/// Click-to-insert pieces of the file name pattern, with what each one stands for.
const TOKENS: [(&str, &str); 4] = [
    ("{name}", "The Filename box"),
    ("{n}", "Counts the pages: 1, 2, 3 ..."),
    ("{page}", "The page number in its own PDF"),
    ("{src}", "The source file name without its extension"),
];

/// Longest pattern text (same cap as the settings file).
const PATTERN_MAX: usize = 200;

/// What the popover asks for.
pub struct Out {
    /// Esc, a click outside, or Done.
    pub close: bool,
    /// The Measure button.
    pub measure: bool,
}

fn muted(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::regular(13.0)).color(theme::MUTED));
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(text).font(theme::semibold(13.0)).color(theme::TEXT));
    ui.add_space(3.0);
}

/// The muted chip after the `Export settings` button: what the settings are now.
pub fn summary(p: &Prefs, name: &str) -> String {
    if !p.bar_images {
        let size = match p.pdf_size {
            Size::FitA4 => "Fit (max A4)",
            Size::Fit => "Fit",
            Size::A4 => "A4",
            Size::Letter => "US Letter",
            Size::IndianLegal => "Indian Legal",
        };
        let margin = match p.pdf_margin {
            0 => "No margin",
            18 => "Small margin",
            _ => "Medium margin",
        };
        let data = if p.pdf_mode == Mode::Jpeg { format!("JPEG q{}", p.pdf_quality.round()) } else { "Original".to_owned() };
        return format!("{size} \u{b7} {margin} \u{b7} {data}");
    }
    let mut parts: Vec<String> = Vec::new();
    if p.format == Format::Originals {
        parts.push("Originals".to_owned());
    }
    parts.push(match p.dpi {
        Dpi::Full => "Full size".to_owned(),
        Dpi::Auto => "Auto".to_owned(),
        Dpi::At(n) => format!("{n} DPI"),
    });
    if p.format != Format::Png {
        parts.push(format!("q{}", p.quality.round()));
    }
    let base = names::file_name(name);
    let shown = if p.pattern.trim().is_empty() { "{name}-{n}" } else { p.pattern.trim() };
    parts.push(shown.replace("{name}", &base));
    parts.join(" \u{b7} ")
}

/// The popover, opening above `at` (the `Export settings` button). Edits `prefs` in place.
/// Esc, a click outside it and outside the button, and Done close it.
pub fn show(ctx: &egui::Context, prefs: &mut Prefs, name: &str, at: Rect, info: &Info) -> Out {
    // Esc and clicks belong to an open list (sharpness, size) first
    let list_open = egui::Popup::is_any_open(ctx);
    let screen = ctx.content_rect();
    let width = 560.0_f32.min(screen.width() - 24.0).max(320.0);
    let left = at.left().min(screen.right() - width - 12.0).max(12.0);
    let room = (at.top() - 8.0 - 130.0).max(160.0);
    let mut out = Out { close: false, measure: false };
    let shown = egui::Area::new(egui::Id::unique("export settings popover"))
        .order(egui::Order::Foreground)
        .pivot(Align2::LEFT_BOTTOM)
        .fixed_pos(pos2(left, at.top() - 8.0))
        .show(ctx, |ui| {
            look::dialog_frame().show(ui, |ui| {
                ui.set_width(width - 40.0);
                let title = if !prefs.bar_images {
                    "PDF settings"
                } else {
                    match prefs.format {
                        Format::Png => "PNG settings",
                        Format::Jpeg => "JPEG settings",
                        Format::Webp => "WebP settings",
                        Format::Originals => "Originals settings",
                    }
                };
                ui.label(RichText::new(title).font(theme::semibold(16.0)).color(theme::TEXT));
                egui::ScrollArea::vertical().max_height(room).auto_shrink([false, true]).show(ui, |ui| {
                    if prefs.bar_images {
                        out.measure = pictures(ui, prefs, name, info);
                    } else {
                        pdf(ui, prefs);
                    }
                });
                ui.add_space(14.0);
                let d = Prefs::default();
                let changed = if prefs.bar_images {
                    prefs.dpi != d.dpi || prefs.quality != d.quality || prefs.pattern != d.pattern || prefs.zip != d.zip
                } else {
                    prefs.pdf_size != d.pdf_size || prefs.pdf_orient != d.pdf_orient || prefs.pdf_margin != d.pdf_margin || prefs.pdf_mode != d.pdf_mode || prefs.pdf_quality != d.pdf_quality
                };
                look::button_row(ui, |ui| {
                    if look::flow(ui, Role::Secondary, None, "Done", "Close; the settings are remembered (Esc)", true) {
                        out.close = true;
                    }
                    let (tip, reset) = if prefs.bar_images {
                        ("Back to Full size, quality 92, pattern {name}-{n}, a folder", true)
                    } else {
                        ("Back to Fit to image (max A4), Auto, Small, Original, 92", false)
                    };
                    if look::flow(ui, Role::Danger, None, "Reset", tip, changed) {
                        if reset {
                            prefs.dpi = d.dpi;
                            prefs.quality = d.quality;
                            prefs.pattern = d.pattern;
                            prefs.zip = d.zip;
                        } else {
                            prefs.pdf_size = d.pdf_size;
                            prefs.pdf_orient = d.pdf_orient;
                            prefs.pdf_margin = d.pdf_margin;
                            prefs.pdf_mode = d.pdf_mode;
                            prefs.pdf_quality = d.pdf_quality;
                        }
                    }
                });
            });
        });
    let rect = shown.response.rect;
    if !list_open {
        let outside = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p) && !at.contains(p)));
        if outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            out.close = true;
        }
    }
    out
}

/// PDF mode. Pages from PDFs keep their own size; these apply to picture pages.
fn pdf(ui: &mut egui::Ui, prefs: &mut Prefs) {
    muted(ui, "These apply to picture pages only. Pages from PDFs keep their original size.");

    heading(ui, "Image page size");
    let label = SIZES.iter().find(|(s, _)| *s == prefs.pdf_size).map_or("", |(_, l)| *l);
    egui::ComboBox::from_id_salt("xo pdf size").selected_text(label).width(300.0).show_ui(ui, |ui| {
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
    muted(ui, if fit { "Not used with Fit to image: the page follows its picture." } else { "Auto turns the page to fit the picture." });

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
    let jpeg = prefs.pdf_mode == Mode::Jpeg;
    ui.add_enabled_ui(jpeg, |ui| {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            muted(ui, &format!("JPEG quality {}", prefs.pdf_quality.round()));
            look::slider(ui, &mut prefs.pdf_quality, 50.0, 100.0, 180.0, "Used only with Compressed JPEG");
        });
    });
    if !jpeg {
        muted(ui, "Quality is used only with Compressed JPEG.");
    }

    heading(ui, "Cards");
    ui.checkbox(&mut prefs.show_orig, "Show original file type and size on pages").on_hover_text("A badge on each card: the picture's file type and size");

    ui.add_space(10.0);
    ui.label(RichText::new("Links and bookmarks of source PDFs are kept when their page is in the file. Form fields are not carried over.").font(theme::regular(13.0)).color(theme::WARN));
}

/// Picture modes. True when Measure was pressed.
fn pictures(ui: &mut egui::Ui, prefs: &mut Prefs, name: &str, info: &Info) -> bool {
    let mut measure = false;
    let png = prefs.format == Format::Png;

    heading(ui, "Quality");
    ui.add_enabled_ui(!png, |ui| {
        ui.horizontal(|ui| {
            let kind = if prefs.format == Format::Webp { "WebP" } else { "JPEG" };
            muted(ui, &format!("{kind} quality {}", prefs.quality.round()));
            look::slider(ui, &mut prefs.quality, 50.0, 100.0, 180.0, "Quality of rendered pages (a picture that is saved untouched keeps its own)");
        });
    });
    if png {
        muted(ui, "PNG is lossless: there is no quality to set.");
    } else if prefs.format == Format::Originals {
        muted(ui, "Not greyed out: pages that are not a plain picture are rendered as JPEG with this quality.");
    }

    heading(ui, "Sharpness");
    let label = DPIS.iter().find(|(d, _)| *d == prefs.dpi).map_or("Full size", |(_, l)| *l);
    egui::ComboBox::from_id_salt("xo dpi").selected_text(label).width(300.0).show_ui(ui, |ui| {
        for (d, l) in DPIS {
            ui.selectable_value(&mut prefs.dpi, d, l);
        }
    });
    ui.add_space(2.0);
    muted(ui, "Pictures are never enlarged.");

    heading(ui, "File names");
    ui.add(egui::TextEdit::singleline(&mut prefs.pattern).desired_width(f32::INFINITY).char_limit(PATTERN_MAX).hint_text("{name}-{n}")).on_hover_text("Tokens: {name} {n} {page} {src}");
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        for (token, tip) in TOKENS {
            if ui.small_button(token).on_hover_text(tip).clicked() && prefs.pattern.chars().count() + token.len() <= PATTERN_MAX {
                prefs.pattern.push_str(token);
            }
        }
    });
    let base = names::file_name(name);
    let example = imgs::image_name(&prefs.pattern, &base, 0, 12, "scan", 1, prefs.format.ext());
    muted(ui, &format!("Example: {example}. {{name}} is the Filename box."));

    heading(ui, "Save to");
    ui.horizontal(|ui| {
        ui.selectable_value(&mut prefs.zip, false, "A folder").on_hover_text("Pick a folder. A name already there gets -2, -3 ...; nothing is overwritten");
        ui.selectable_value(&mut prefs.zip, true, "One ZIP file").on_hover_text("All images in one ZIP");
    });

    heading(ui, "Size");
    ui.horizontal(|ui| {
        let text = if info.size.is_empty() { "Counting\u{2026}" } else { info.size.as_str() };
        let tip = "Rough, upper-end estimate from page size, sharpness, format and quality. Pictures saved as they are count their exact size. Plain text pages usually come out much smaller";
        ui.label(RichText::new(text).font(theme::regular(13.0)).color(theme::TEXT)).on_hover_text(tip);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = if info.measured { "Re-measure" } else { "Measure" };
            let tip = "Make a few sample pages with these settings and use their real size to improve the estimate";
            if look::flow(ui, Role::Secondary, None, label, tip, info.can_measure) {
                measure = true;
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
    measure
}
