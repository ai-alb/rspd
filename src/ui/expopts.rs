//! The `Export settings` popover above the bottom bar: the settings of the format chosen in `Export as`.
//! PDF: picture page size, orientation, margin, picture data, quality, cards (html `size`, `orient`, `margin`,
//! `mode`, `q`, `pdfHint`, 400-426). Pictures: quality, sharpness, file names, folder or ZIP, size line
//! (html `fmt`, `dpi`, `q`, `pat`, `zipOpt`, 1459-1575). The values live in `Prefs`, so they are remembered.

use eframe::egui::{self, pos2, Align2, Rect, RichText};

use super::images::{Info, DPIS};
use super::look::{self, Role};
use super::theme;
use crate::export::fit;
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

const ORIENTS: [(Orient, &str, &str); 3] = [(Orient::Auto, "Auto", "The page turns to fit the picture"), (Orient::Portrait, "Portrait", ""), (Orient::Landscape, "Landscape", "")];

const MARGINS: [(u32, &str, &str); 3] = [(0, "None", ""), (18, "Small", ""), (36, "Medium", "")];

const SHRINKS: [(u32, &str, &str); 4] = [(0, "Off", "Scans are copied as they are"), (150, "150 dpi", "Small file, fine for reading on screen"), (200, "200 dpi", "Good for reading and printing"), (300, "300 dpi", "Large file, sharp print")];

const TARGETS: [(u32, &str, &str); 6] = [
    (0, "Off", "The file is as big as the settings above make it"),
    (1_000, "1 MB", "At most 1 000 000 bytes"),
    (2_000, "2 MB", "At most 2 000 000 bytes"),
    (5_000, "5 MB", "At most 5 000 000 bytes"),
    (10_000, "10 MB", "At most 10 000 000 bytes"),
    (20_000, "20 MB", "At most 20 000 000 bytes"),
];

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
    /// The button that downloads the text files.
    pub fetch: bool,
    /// The button that lists identifying info.
    pub inspect: bool,
}

/// Whether the text option can be used.
pub enum TextState {
    Ready,
    /// Files missing (or the last download failed): the reason, shown with the download button.
    Missing(String),
    /// A download runs: what it is doing.
    Busy(String),
}

fn muted(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::regular(13.0)).color(theme::MUTED));
}

/// A setting's title. Every one but the first gets a rule above it.
fn heading(ui: &mut egui::Ui, first: &mut bool, text: &str) {
    if *first {
        ui.add_space(12.0);
        *first = false;
    } else {
        look::divider(ui);
    }
    ui.label(RichText::new(text).font(theme::semibold(13.5)).color(theme::TEXT));
    ui.add_space(6.0);
}

/// A row of choices in one box (html `.seg`). Sets `value` to the one clicked.
fn choose<T: Copy + PartialEq>(ui: &mut egui::Ui, list: &[(T, &str, &str)], value: &mut T) {
    let items: Vec<(&str, &str)> = list.iter().map(|(_, label, tip)| (*label, *tip)).collect();
    let at = list.iter().position(|(v, _, _)| v == value).unwrap_or(0);
    if let Some(i) = look::segmented(ui, &items, at) {
        *value = list[i].0;
    }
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
        let fit = if p.pdf_fit && !matches!(p.pdf_size, Size::FitA4 | Size::Fit) { " \u{b7} PDF pages resized" } else { "" };
        let text = if p.pdf_ocr { " \u{b7} OCR text added" } else { "" };
        let info = if p.meta_strip { " \u{b7} no document info" } else { "" };
        let cap = if p.pdf_target > 0 { format!(" \u{b7} max {} MB", fit::show_mb(p.pdf_target)) } else { String::new() };
        return format!("{size} \u{b7} {margin} \u{b7} {data}{fit}{text}{info}{cap}");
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
/// Esc, a click outside it and outside the bottom bar (`bar`), and Done close it. A click in the bar (another
/// format, the file name) keeps it open; the `Export settings` button itself toggles it.
pub fn show(ctx: &egui::Context, prefs: &mut Prefs, name: &str, at: Rect, bar: Rect, info: &Info, text: &TextState) -> Out {
    // Esc and clicks belong to an open list (sharpness, size) first
    let list_open = egui::Popup::is_any_open(ctx);
    let screen = ctx.content_rect();
    let width = 560.0_f32.min(screen.width() - 24.0).max(320.0);
    let left = at.left().min(screen.right() - width - 12.0).max(12.0);
    let room = (at.top() - 8.0 - 130.0).max(160.0);
    let mut out = Out { close: false, measure: false, fetch: false, inspect: false };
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
                        out.fetch = pdf(ui, prefs, text, &mut out.inspect);
                    }
                });
                ui.add_space(14.0);
                let d = Prefs::default();
                let changed = if prefs.bar_images {
                    prefs.dpi != d.dpi || prefs.quality != d.quality || prefs.pattern != d.pattern || prefs.zip != d.zip
                } else {
                    prefs.pdf_size != d.pdf_size || prefs.pdf_orient != d.pdf_orient || prefs.pdf_margin != d.pdf_margin || prefs.pdf_mode != d.pdf_mode || prefs.pdf_quality != d.pdf_quality || prefs.pdf_shrink != d.pdf_shrink || prefs.shrink_quality != d.shrink_quality || prefs.shrink_text != d.shrink_text || prefs.pdf_target != d.pdf_target || prefs.pdf_fit != d.pdf_fit || prefs.pdf_ocr != d.pdf_ocr || prefs.ocr_cpu != d.ocr_cpu || prefs.ocr_medium != d.ocr_medium
                };
                look::button_row(ui, |ui| {
                    if look::flow(ui, Role::Secondary, None, "Done", "Close; the settings are remembered (Esc)", true) {
                        out.close = true;
                    }
                    let (tip, reset) = if prefs.bar_images {
                        ("Back to the default size, quality, name pattern and target", true)
                    } else {
                        ("Back to the default page size, orientation, margin, PDF pages, picture data, quality, shrink, target size and text", false)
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
                            prefs.pdf_shrink = d.pdf_shrink;
                            prefs.shrink_quality = d.shrink_quality;
                            prefs.shrink_text = d.shrink_text;
                            prefs.pdf_target = d.pdf_target;
                            prefs.pdf_fit = d.pdf_fit;
                            prefs.pdf_ocr = d.pdf_ocr;
                            prefs.ocr_cpu = d.ocr_cpu;
                            prefs.ocr_medium = d.ocr_medium;
                        }
                    }
                });
            });
        });
    let rect = shown.response.rect;
    if !list_open {
        let outside = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p) && !at.contains(p) && !bar.contains(p)));
        if outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            out.close = true;
        }
    }
    out
}

/// PDF mode. Pages from PDFs keep their own size; these apply to picture pages.
fn pdf(ui: &mut egui::Ui, prefs: &mut Prefs, text: &TextState, inspect: &mut bool) -> bool {
    let mut first = true;
    let mut fetch = false;
    muted(ui, "Size, orientation and margin apply to pictures. Pages from PDFs keep their size unless you resize them below.");

    heading(ui, &mut first, "Image page size");
    let labels: Vec<&str> = SIZES.iter().map(|(_, l)| *l).collect();
    let at = SIZES.iter().position(|(s, _)| *s == prefs.pdf_size).unwrap_or(0);
    if let Some(i) = look::select(ui, "xo pdf size", 320.0, SIZES[at].1, &labels, at) {
        prefs.pdf_size = SIZES[i].0;
    }
    ui.add_space(4.0);
    muted(ui, "Fit to image: each page takes its picture's size. Max A4 shrinks big scans so no page is larger than A4.");

    heading(ui, &mut first, "Image orientation");
    let fit = matches!(prefs.pdf_size, Size::FitA4 | Size::Fit);
    ui.add_enabled_ui(!fit, |ui| choose(ui, &ORIENTS, &mut prefs.pdf_orient));
    ui.add_space(4.0);
    muted(ui, if fit { "Not used with Fit to image: the page follows its picture." } else { "Auto turns the page to fit the picture." });

    heading(ui, &mut first, "Image margin");
    choose(ui, &MARGINS, &mut prefs.pdf_margin);

    heading(ui, &mut first, "PDF pages");
    ui.add_enabled_ui(!fit, |ui| {
        look::check(ui, &mut prefs.pdf_fit, "Resize pages from PDFs to this size", "Each PDF page is scaled to the page size, orientation and margin above and centred; its links move with it");
    });
    ui.add_space(4.0);
    muted(ui, if fit { "Needs a fixed page size (A4, US Letter or Indian Legal)." } else { "Scales up and down, keeps the shape of each page. The content is not changed." });

    heading(ui, &mut first, "Image data");
    choose(
        ui,
        &[
            (Mode::Original, "Original", "PNG and JPEG pictures are kept as they are, other types are stored lossless"),
            (Mode::Jpeg, "Compressed JPEG", "Every picture is saved again as a JPEG: smaller file, some quality loss"),
        ],
        &mut prefs.pdf_mode,
    );
    let jpeg = prefs.pdf_mode == Mode::Jpeg;
    ui.add_space(6.0);
    ui.add_enabled_ui(jpeg, |ui| quality_row(ui, "JPEG quality", &mut prefs.pdf_quality, "Used only with Compressed JPEG"));
    if !jpeg {
        muted(ui, "Quality is used only with Compressed JPEG.");
    }

    heading(ui, &mut first, "Shrink scans");
    choose(ui, &SHRINKS, &mut prefs.pdf_shrink);
    ui.add_space(6.0);
    let shrink = prefs.pdf_shrink > 0;
    ui.add_enabled_ui(shrink, |ui| quality_row(ui, "Scan quality", &mut prefs.shrink_quality, "JPEG quality of the shrunk pictures"));
    ui.add_space(4.0);
    ui.add_enabled_ui(shrink, |ui| {
        look::check(ui, &mut prefs.shrink_text, "Text scan: sharp text, small file", "The text is saved as a sharp black-and-white mask over a low resolution background. Much smaller for pages of text; a page that is a photo keeps the plain shrink. Check the result by eye");
    });
    ui.add_space(4.0);
    muted(ui, "Scanned pages (a PDF page that is one picture, and picture files) are shrunk to no more than this many pixels per inch and never bigger than before. Other pages are not changed by this setting.");

    heading(ui, &mut first, "Target size");
    target_row(ui, &mut prefs.pdf_target);
    ui.add_space(4.0);
    muted(ui, if prefs.pdf_target == 0 { "Each PDF can be held under a size. Detail of scans and pictures is lowered step by step until it fits." } else { "Scans and pictures lose detail step by step until the file fits. Takes longer. The size shown at the bottom is before this." });

    heading(ui, &mut first, "OCR");
    ui.add_enabled_ui(matches!(text, TextState::Ready), |ui| {
        look::check(ui, &mut prefs.pdf_ocr, "Add searchable text (OCR) to pages without text", "Reads scans and pictures and adds invisible text over them, so the PDF can be searched and selected. Pages that have text are left alone");
    });
    ui.add_space(4.0);
    match text {
        TextState::Missing(why) => {
            muted(ui, why);
            ui.add_space(6.0);
            if look::dialog_button(ui, Role::Primary, "Download OCR files", "About 50 MB for the small model, 140 MB more for the medium model. Needs the internet, once") {
                fetch = true;
            }
        }
        TextState::Busy(what) => muted(ui, what),
        TextState::Ready if prefs.pdf_ocr => {
            choose(ui, &[(false, "Graphics card if there is one", "Fastest; falls back to the processor"), (true, "Processor only", "Slower, needs no graphics card")], &mut prefs.ocr_cpu);
            ui.add_space(6.0);
            choose(ui, &[(false, "Small model", "Fast, about 0.3 s a page on a graphics card"), (true, "Medium model", "Slower, a little more memory")], &mut prefs.ocr_medium);
            ui.add_space(4.0);
            muted(ui, "English text. Pages that are resized get no text yet. Reading takes a few seconds a page.");
        }
        TextState::Ready => muted(ui, "Off. Turn on to make scans searchable (OCR)."),
    }

    heading(ui, &mut first, "Document info");
    if look::dialog_button(ui, Role::Secondary, "Show identifying info", "List what your files tell about who they came from") {
        *inspect = true;
    }
    ui.add_space(6.0);
    look::check(ui, &mut prefs.meta_strip, "Remove all document info", "The file gets no title, author, subject, keywords or program name. Location, camera and dates are taken out of JPEG pictures");
    ui.add_space(6.0);
    ui.add_enabled_ui(!prefs.meta_strip, |ui| {
        for (label, hint, value, salt) in [
            ("Title", "file name", &mut prefs.meta_title, "xo meta title"),
            ("Author", "as in the source PDF", &mut prefs.meta_author, "xo meta author"),
            ("Subject", "as in the source PDF", &mut prefs.meta_subject, "xo meta subject"),
            ("Keywords", "as in the source PDF", &mut prefs.meta_keywords, "xo meta keywords"),
        ] {
            muted(ui, label);
            look::text_field(ui, salt, value, f32::INFINITY, crate::settings::META_MAX, hint, false);
            ui.add_space(4.0);
        }
    });
    muted(ui, if prefs.meta_strip { "Off: nothing is written." } else { "Empty fields: the title is the file name; author, subject and keywords are copied when all PDF pages come from one file. The title is not remembered." });

    heading(ui, &mut first, "Cards");
    look::check(ui, &mut prefs.show_orig, "Show original file type and size on pages", "A badge on each card: the picture's file type and size");

    ui.add_space(12.0);
    look::note(ui, "Links, bookmarks, comments and drawings of source PDFs are kept with their page and so are form fields (none of these in a file with a black box). Form scripts and button actions are not kept.", true);
    fetch
}

/// The preset sizes and a box for any other one, in MB.
fn target_row(ui: &mut egui::Ui, value: &mut u32) {
    let items: Vec<(&str, &str)> = TARGETS.iter().map(|(_, label, tip)| (*label, *tip)).collect();
    // a typed size that is no preset highlights none of them
    let at = TARGETS.iter().position(|(v, _, _)| v == value).unwrap_or(usize::MAX);
    if let Some(i) = look::segmented(ui, &items, at) {
        *value = TARGETS[i].0;
    }
    ui.add_space(6.0);
    let id = egui::Id::unique("xo target text");
    // what is typed is kept as it is while it still says the value (`1.` on the way to `1.5`)
    let mut text = ui.data(|d| d.get_temp::<(u32, String)>(id)).filter(|(v, _)| v == value).map_or_else(|| fit::show_mb(*value), |(_, t)| t);
    ui.horizontal(|ui| {
        if look::text_field(ui, "xo target box", &mut text, 90.0, 8, "other", false).on_hover_text("Any other size in MB, for example 1.5").changed() {
            *value = fit::parse_mb(&text);
        }
        ui.label(RichText::new("MB").font(theme::semibold(13.0)).color(theme::TEXT));
    });
    ui.data_mut(|d| d.insert_temp(id, (*value, text)));
}

/// A slider with its figure after it.
fn quality_row(ui: &mut egui::Ui, label: &str, value: &mut f32, tip: &str) {
    ui.horizontal(|ui| {
        look::slider(ui, value, 50.0, 100.0, 240.0, tip);
        ui.label(RichText::new(format!("{} {}", label, value.round())).font(theme::semibold(13.0)).color(theme::TEXT));
    });
}

/// Picture modes. True when Measure was pressed.
fn pictures(ui: &mut egui::Ui, prefs: &mut Prefs, name: &str, info: &Info) -> bool {
    let mut measure = false;
    let mut first = true;
    let png = prefs.format == Format::Png;

    heading(ui, &mut first, "Quality");
    let kind = if prefs.format == Format::Webp { "WebP quality" } else { "JPEG quality" };
    ui.add_enabled_ui(!png, |ui| quality_row(ui, kind, &mut prefs.quality, "Quality of rendered pages (a picture that is saved untouched keeps its own)"));
    ui.add_space(4.0);
    if png {
        muted(ui, "PNG is lossless: there is no quality to set.");
    } else if prefs.format == Format::Originals {
        muted(ui, "Not greyed out: pages that are not a plain picture are rendered as JPEG with this quality.");
    }

    heading(ui, &mut first, "Sharpness");
    let labels: Vec<&str> = DPIS.iter().map(|(_, l)| *l).collect();
    let at = DPIS.iter().position(|(d, _)| *d == prefs.dpi).unwrap_or(0);
    if let Some(i) = look::select(ui, "xo dpi", 320.0, DPIS[at].1, &labels, at) {
        prefs.dpi = DPIS[i].0;
    }
    ui.add_space(4.0);
    muted(ui, "Pictures are never enlarged.");

    heading(ui, &mut first, "File names");
    look::text_field(ui, "pattern", &mut prefs.pattern, f32::INFINITY, PATTERN_MAX, "{name}-{n}", false).on_hover_text("Tokens: {name} {n} {page} {src}");
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        for (token, tip) in TOKENS {
            if ui.small_button(token).on_hover_text(tip).clicked() && prefs.pattern.chars().count() + token.len() <= PATTERN_MAX {
                prefs.pattern.push_str(token);
            }
        }
    });
    ui.add_space(4.0);
    let base = names::file_name(name);
    let example = imgs::image_name(&prefs.pattern, &base, 0, 12, "scan", 1, prefs.format.ext());
    muted(ui, &format!("Example: {example}. {{name}} is the Filename box."));

    heading(ui, &mut first, "Save to");
    choose(
        ui,
        &[
            (false, "A folder", "Pick a folder. A name already there gets -2, -3 ...; nothing is overwritten"),
            (true, "One ZIP file", "All images in one ZIP"),
        ],
        &mut prefs.zip,
    );

    heading(ui, &mut first, "Size");
    ui.horizontal(|ui| {
        let text = if info.size.is_empty() { "Counting\u{2026}" } else { info.size.as_str() };
        let tip = "Rough, upper-end estimate from page size, sharpness, format and quality. Pictures saved as they are count their exact size. Plain text pages usually come out much smaller";
        ui.label(RichText::new(text).font(theme::semibold(13.0)).color(theme::TEXT)).on_hover_text(tip);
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
        ui.add_space(8.0);
        look::note(ui, info.warn.as_str(), true);
    }
    measure
}
