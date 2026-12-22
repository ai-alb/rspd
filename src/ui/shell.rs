//! The window around the grid: drop row, status line, password dialog.
//! Html markup 307-438, CSS 38-70, 110-129, 167-173.

use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, Layout, Margin, Rect, RichText, Sense, Shape, Stroke};

use super::look::{self, Role};
use super::{glyph, theme};
use crate::export::imgs::Format;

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
    /// The primary button in PDF mode.
    Create,
    Split,
    /// The primary button in a picture mode.
    Images,
    /// `Export settings`: opens or closes the popover.
    Settings,
}

/// What the bottom bar shows and edits.
pub struct DockArgs<'a> {
    pub status: &'a Status,
    pub show: bool,
    pub can_export: bool,
    /// Size pills (empty = hidden): all pages, selected pages.
    pub all: String,
    pub sel: String,
    /// Pictures instead of one PDF.
    pub images: &'a mut bool,
    /// The picture format (used when `images`).
    pub format: &'a mut Format,
    /// The file name box.
    pub name: &'a mut String,
    /// The settings popover is open: the button gets a blue edge.
    pub open: bool,
    /// Gets the box of the `Export settings` button (the popover opens above it).
    pub settings_at: &'a mut Rect,
    /// Gets the box of the whole bar: a click in it does not close the settings popover.
    pub dock_at: &'a mut Rect,
    /// Muted chip after the button: what the settings are now. Left out when the bar is too narrow.
    pub summary: &'a str,
}

/// Choices of the `Export as` switch, in order: PDF, then the picture formats.
const AS: [(&str, &str); 5] = [
    ("PDF", "One PDF file"),
    ("PNG", "PNG pictures: lossless, large files"),
    ("JPEG", "JPEG pictures: small files"),
    ("WebP", "WebP pictures: smaller than JPEG"),
    ("Originals", "Pictures as they are; a PDF page that is one plain JPEG gives that JPEG, other pages are rendered as JPEG"),
];

/// The bottom bar (html `.dock`, CSS 167-201): one row with `Export as` switch, file name, `Export settings`, then the
/// size pills, `Split & export...` and the primary button on the right. The status line is in the row where there is room, else above.
pub fn dock(ui: &mut egui::Ui, args: DockArgs<'_>) -> Dock {
    let DockArgs { status, show, can_export, all, sel, images, format, name, open, settings_at, dock_at, summary } = args;
    if !show {
        *dock_at = Rect::NOTHING;
        return Dock::Nothing;
    }
    let mut pressed = Dock::Nothing;
    let frame = egui::Frame::new().fill(theme::mix(theme::SURF, theme::BG, 0.94)).inner_margin(Margin::symmetric(20, 12));
    let bar = egui::Panel::bottom("dock").frame(frame).show(ui, |ui| {
        let width = ui.available_width();
        // the status sits in the free room of the button row; a narrow window and an error give it its own line
        let inline = !status.bad && width >= 1500.0;
        if !status.text.is_empty() && !inline {
            let colour = if status.bad { theme::ERR } else { theme::MUTED };
            ui.add(egui::Label::new(RichText::new(&status.text).font(theme::regular(13.0)).color(colour)).truncate());
            ui.add_space(8.0);
        }
        // a narrow window: the settings on one row, the size pills and the export buttons on the next (R115)
        let tight = width < 1350.0;
        let mut settings = |ui: &mut egui::Ui, pressed: &mut Dock, images: &mut bool, format: &mut Format| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.label(RichText::new("Export as").font(theme::regular(12.8)).color(theme::MUTED));
            let at = if *images {
                match *format {
                    Format::Png => 1,
                    Format::Jpeg => 2,
                    Format::Webp => 3,
                    Format::Originals => 4,
                }
            } else {
                0
            };
            if let Some(i) = look::segmented(ui, &AS, at) {
                *images = i > 0;
                match i {
                    1 => *format = Format::Png,
                    2 => *format = Format::Jpeg,
                    3 => *format = Format::Webp,
                    4 => *format = Format::Originals,
                    _ => {}
                }
            }
            ui.add_space(4.0);
            ui.label(RichText::new("Filename").font(theme::regular(12.8)).color(theme::MUTED));
            look::text_field(ui, "filename", &mut *name, 130.0, 80, "", false).on_hover_text("Name of the file (a PDF), of the ZIP, or the {name} of the picture names. Characters Windows does not allow are removed");
            let ext = match *format {
                _ if !*images => ".pdf",
                Format::Png => ".png",
                Format::Jpeg => ".jpg",
                Format::Webp => ".webp",
                Format::Originals => "(own types)",
            };
            ui.label(RichText::new(ext).font(theme::regular(13.0)).color(theme::MUTED));
            ui.add_space(4.0);
            let size = vec2(look::width(ui, true, "Export settings"), look::HEIGHT);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            *settings_at = rect;
            if look::button(ui, rect, Role::Secondary, Some(glyph::Glyph::Sliders), "Export settings", "Page size and margin, picture quality, sharpness and file names", can_export) {
                *pressed = Dock::Settings;
            }
            if open {
                ui.painter().rect(rect, 8.0, Color32::TRANSPARENT, Stroke::new(1.5, theme::ACCENT_TEXT), egui::StrokeKind::Inside);
            }
            ui.add_space(6.0);
            if !summary.is_empty() && ui.available_width() > look::chip_width(ui, summary) + 8.0 {
                look::chip(ui, summary, "The export settings now (open Export settings to change them)");
            }
            if inline && !status.text.is_empty() {
                ui.add_space(8.0);
                ui.add(egui::Label::new(RichText::new(&status.text).font(theme::regular(13.0)).color(theme::MUTED)).truncate());
            }
        };
        if tight {
            ui.horizontal(|ui| settings(ui, &mut pressed, &mut *images, &mut *format));
            ui.add_space(8.0);
        }
        ui.allocate_ui_with_layout(vec2(width, 38.0), Layout::right_to_left(Align::Center), |ui| {
            let (label, tip) = if !*images {
                ("Create PDF", "Save all pages as one PDF (Ctrl+S)")
            } else {
                match *format {
                    Format::Png => ("Export PNGs", "Save the pages as PNG pictures (the selected ones when some are selected)"),
                    Format::Jpeg => ("Export JPEGs", "Save the pages as JPEG pictures (the selected ones when some are selected)"),
                    Format::Webp => ("Export WebPs", "Save the pages as WebP pictures (the selected ones when some are selected)"),
                    Format::Originals => ("Export originals", "Save the pictures as they are (the selected ones when some are selected)"),
                }
            };
            if look::flow(ui, Role::Primary, None, label, tip, can_export) {
                pressed = if *images { Dock::Images } else { Dock::Create };
            }
            if look::flow(ui, Role::Secondary, Some(glyph::Glyph::Cols), "Split & export\u{2026}", "Save several PDFs: a new one every N pages, one per source file, or one per page range", can_export) {
                pressed = Dock::Split;
            }
            // size pills sit in the same row, left of the buttons
            let tip = if *images {
                "Rough, upper-end estimate of the saved pictures from page size, sharpness, format and quality. Pictures saved as they are count their exact size. Export settings can measure sample pages for a better figure"
            } else {
                "Rough estimate of the PDF size. Pages of PDFs are counted by what the file holds for them, pictures by their file size"
            };
            if !sel.is_empty() {
                look::pill(ui, &sel, true, tip);
            }
            if !all.is_empty() {
                look::pill(ui, &all, false, tip);
            }
            if !tight {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| settings(ui, &mut pressed, &mut *images, &mut *format));
            }
        });
    });
    *dock_at = bar.response.rect;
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
            let response = look::text_field(ui, "password", &mut ask.text, f32::INFINITY, 0, "Password", true);
            if !response.has_focus() {
                response.request_focus();
            }
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(14.0);
            let mut open = enter;
            look::button_row(ui, |ui| {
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
