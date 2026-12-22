//! The bar at the top, always shown (dimmed controls until there are pages). Html `.bar` (CSS 110-114, 253-260, markup 336-366):
//! left page count, Select menu, undo / redo, sort menu, thumbnail size; right the buttons for
//! the selected pages (only while something is selected).

use eframe::egui::{self, vec2, Align, Layout, Margin, PopupCloseBehavior, RichText, Sense, Stroke};

use super::glyph::Glyph;
use super::look::{self, Role};
use super::{grid, theme};
use crate::model::edit::Sort;

/// What the bar needs to draw itself.
pub struct Bar<'a> {
    pub pages: usize,
    pub selected: usize,
    pub can_undo: bool,
    pub can_redo: bool,
    /// `Clear all` works (not while files are being added).
    pub can_clear: bool,
    /// Nothing else is running, so `Export selected` works.
    pub can_export: bool,
    /// The OCR run in the background, when there is one.
    pub ocr: Option<Reading>,
    pub zoom: &'a mut f32,
    pub range: &'a mut RangeBox,
}

/// How far the OCR run is.
#[derive(Clone, Copy)]
pub struct Reading {
    pub done: usize,
    pub total: usize,
    /// Stop was pressed; the page in work is finished first.
    pub stopping: bool,
    /// Since the run began.
    pub time: std::time::Duration,
    /// `GPU`, `CPU` or `loading models`.
    pub backend: &'static str,
}

/// The "Pages: 3-7, 10" box of the Select menu.
#[derive(Default)]
pub struct RangeBox {
    pub text: String,
    /// The last text was not a valid list (html `.rng.bad`: red border until typing again).
    pub bad: bool,
}

/// What was pressed this frame.
#[derive(Default)]
pub struct BarAction {
    pub undo: bool,
    pub redo: bool,
    pub toggle_all: bool,
    pub odd: bool,
    pub even: bool,
    pub range: bool,
    /// `Select blank pages` in the Select menu.
    pub scan_blank: bool,
    /// `Select duplicate pages` in the Select menu.
    pub scan_dupes: bool,
    pub sort: Option<Sort>,
    /// The OCR button.
    pub ocr: bool,
    /// Stop next to its progress bar.
    pub ocr_stop: bool,
    pub rot_left: bool,
    pub rot_right: bool,
    pub duplicate: bool,
    pub export_selected: bool,
    pub delete: bool,
    pub clear: bool,
    /// The Help button (opens or closes the help window).
    pub help: bool,
}

fn separator(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(1.0, 22.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, theme::LINE2);
}

/// The progress bar of the OCR run, with the pages done in it.
fn progress(ui: &mut egui::Ui, r: Reading) {
    // shorter in a narrow window
    let wide = if ui.ctx().content_rect().width() < 1200.0 { 180.0 } else { 260.0 };
    let (rect, response) = ui.allocate_exact_size(vec2(wide, 22.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 6.0, theme::SURF2);
    let share = (r.done as f32 / r.total.max(1) as f32).min(1.0);
    let filled = egui::Rect::from_min_size(rect.min, vec2(rect.width() * share, rect.height()));
    painter.rect_filled(filled, 6.0, theme::mix(theme::ACCENT, theme::SURF2, 0.55));
    painter.rect_stroke(rect, 6.0, egui::Stroke::new(1.0, theme::LINE2), egui::StrokeKind::Inside);
    let time = crate::export::ocr::took(r.time);
    let head = if r.stopping { "Stopping\u{2026}".to_owned() } else { format!("OCR {} / {}", r.done, r.total) };
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, format!("{head} \u{b7} {time} \u{b7} {}", r.backend), theme::semibold(12.0), theme::TEXT);
    response.on_hover_text(format!("Reading text: {} of {} pages done. {time} so far. Runs on: {}", r.done, r.total, r.backend));
    // the time runs on between pages
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
}

pub fn show(ui: &mut egui::Ui, bar: Bar<'_>) -> BarAction {
    let frame = egui::Frame::new().fill(theme::SURF).inner_margin(Margin::symmetric(20, 10));
    let mut a = BarAction::default();
    let Bar { pages, selected, can_undo, can_redo, can_clear, can_export, ocr, zoom, range } = bar;
    egui::Panel::top("count bar").frame(frame).show(ui, |ui| {
        let mut below = false;
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let s = if pages == 1 { "" } else { "s" };
            ui.label(RichText::new(format!("{pages} page{s}")).font(theme::semibold(14.4)).color(theme::TEXT));
            separator(ui);
            // no pages yet: the controls that need pages stay in view, dimmed (html hid the whole bar)
            ui.add_enabled_ui(pages > 0, |ui| select_menu(ui, pages, selected, range, can_export, &mut a));
            separator(ui);
            a.undo = look::icon_flow(ui, Glyph::Undo, "Undo (Ctrl+Z)", can_undo);
            a.redo = look::icon_flow(ui, Glyph::Redo, "Redo (Ctrl+Shift+Z)", can_redo);
            separator(ui);
            ui.add_enabled_ui(pages > 0, |ui| sort_menu(ui, &mut a));
            a.ocr = look::flow(ui, Role::Secondary, None, "OCR", "Read the text of all pages that have none (scans and pictures), so it can be selected and searched", can_export && pages > 0 && ocr.is_none());
            if let Some(r) = ocr {
                progress(ui, r);
                a.ocr_stop = look::flow(ui, Role::Secondary, None, "Stop", "Stop OCR. Pages already read stay read", !r.stopping);
            }
            let (icon, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
            super::glyph::draw(ui.painter(), icon, Glyph::Grid, theme::MUTED);
            look::slider(ui, zoom, grid::ZOOM_MIN, grid::ZOOM_MAX, 110.0, "Thumbnail size (Ctrl + mouse wheel)");
            // the buttons of the right end go here when there is room for them, else into a row of their own (R115)
            if ui.available_width() >= right_width(ui, selected) {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| right_end(ui, pages, selected, can_clear, can_export, &mut a));
            } else {
                below = true;
            }
        });
        if below {
            ui.add_space(8.0);
            let size = vec2(ui.available_width(), look::HEIGHT);
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| right_end(ui, pages, selected, can_clear, can_export, &mut a));
        }
    });
    a
}

fn selected_labels(selected: usize) -> (String, String) {
    (format!("Delete selected ({selected})"), format!("Export selected ({selected})"))
}

/// The width `right_end` needs: its buttons and the gaps between them.
fn right_width(ui: &egui::Ui, selected: usize) -> f32 {
    let gap = ui.spacing().item_spacing.x;
    let mut need = look::width(ui, true, "Help") + look::width(ui, true, "Clear all") + 2.0 * gap;
    if selected > 0 {
        let (delete, export) = selected_labels(selected);
        need += 1.0 + look::width(ui, true, &delete) + look::width(ui, true, &export) + 3.0 * look::HEIGHT + 6.0 * gap;
    }
    need
}

/// Html header: Clear all, then Help at the right end; the buttons for the selected pages left of them. Laid out right
/// to left.
fn right_end(ui: &mut egui::Ui, pages: usize, selected: usize, can_clear: bool, can_export: bool, a: &mut BarAction) {
    a.help = look::flow(ui, Role::Warn, Some(Glyph::Help), "Help", "How it works and the shortcuts (? or F1)", true);
    a.clear = look::flow(ui, Role::Danger, Some(Glyph::Trash), "Clear all", "Remove all pages from the list", can_clear && pages > 0);
    if selected > 0 {
        separator(ui);
        let (delete, export) = selected_labels(selected);
        a.delete = look::flow(ui, Role::Danger, Some(Glyph::Trash), &delete, "Remove the selected pages (Delete)", true);
        a.export_selected = look::flow(ui, Role::Secondary, Some(Glyph::Down), &export, "Save the selected pages as one PDF", can_export);
        a.duplicate = look::icon_flow(ui, Glyph::Copy, "Duplicate selected pages (D)", true);
        a.rot_right = look::icon_flow(ui, Glyph::RotR, "Rotate selected pages clockwise (R)", true);
        a.rot_left = look::icon_flow(ui, Glyph::RotL, "Rotate selected pages counter-clockwise (Shift+R)", true);
    }
}

/// Html `#selAll`, `#selOdd`, `#selEven`, `#selBlank`, the page box.
fn select_menu(ui: &mut egui::Ui, pages: usize, selected: usize, range: &mut RangeBox, can_scan: bool, a: &mut BarAction) {
    let response = look::menu_flow(ui, Some(Glyph::Check), "Select", "");
    egui::Popup::menu(&response).close_behavior(PopupCloseBehavior::CloseOnClickOutside).frame(look::pop_frame()).width(250.0).show(|ui| {
        ui.set_min_width(250.0);
        let all = if selected > 0 && selected == pages { "Select none" } else { "Select all" };
        if look::menu_item(ui, Some(Glyph::Check), all, "", true) {
            a.toggle_all = true;
            ui.close();
        }
        if look::menu_item(ui, Some(Glyph::Cols), "Odd pages", "Select pages 1, 3, 5, \u{2026}", true) {
            a.odd = true;
            ui.close();
        }
        if look::menu_item(ui, Some(Glyph::Cols), "Even pages", "Select pages 2, 4, 6, \u{2026}", true) {
            a.even = true;
            ui.close();
        }
        if look::menu_item(ui, Some(Glyph::FileP), "Select blank pages", "Finds PDF pages that look empty and selects them (nothing is deleted)", can_scan) {
            a.scan_blank = true;
            ui.close();
        }
        if look::menu_item(ui, Some(Glyph::Copy), "Select duplicate pages", "Finds pages that look the same (also a re-scan of one sheet) and selects all but the first of each; nothing is deleted", can_scan) {
            a.scan_dupes = true;
            ui.close();
        }
        ui.add_space(4.0);
        let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
        ui.painter().rect_filled(line, 0.0, theme::LINE);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if range.bad {
                let v = ui.visuals_mut();
                v.widgets.inactive.bg_stroke = Stroke::new(1.0, theme::ERR);
                v.widgets.hovered.bg_stroke = Stroke::new(1.0, theme::ERR);
                v.selection.stroke = Stroke::new(1.0, theme::ERR);
            }
            let edit = egui::TextEdit::singleline(&mut range.text)
                .hint_text("Pages: 3-7, 10")
                .font(theme::regular(14.0))
                .margin(Margin::symmetric(10, 0))
                .align(egui::Align2::LEFT_CENTER)
                .min_size(vec2(0.0, look::HEIGHT))
                .desired_width(ui.available_width() - 6.0 - look::width(ui, false, "Select"));
            let response = ui.add(edit);
            if response.changed() {
                range.bad = false;
            }
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if enter {
                response.request_focus();
            }
            let go = look::flow(ui, Role::Secondary, None, "Select", "Select the pages typed in the box (Enter)", true);
            if go || enter {
                a.range = true;
            }
        });
    });
}

/// Html `#sort`: a list of orders; applies at once. Sorts only the selected pages when 2 or more are selected.
fn sort_menu(ui: &mut egui::Ui, a: &mut BarAction) {
    // (group, rows): html `#sort` options, grouped
    const GROUPS: [(&str, &[(Sort, &str, &str)]); 3] = [
        ("By name", &[(Sort::NameAz, "A \u{2192} Z", ""), (Sort::NameZa, "Z \u{2192} A", "")]),
        ("By date", &[(Sort::Oldest, "Oldest first", ""), (Sort::Newest, "Newest first", "")]),
        (
            "Reorder",
            &[
                (Sort::Reverse, "Reverse order", ""),
                (Sort::Interleave, "Interleave halves", "A1, B1, A2, B2 \u{2026}"),
                (Sort::InterleaveRev, "Interleave, 2nd half reversed", "For double-sided scans"),
            ],
        ),
    ];
    let response = look::menu_flow(ui, None, "Sort / reorder\u{2026}", "Sorts only the selected pages when 2 or more are selected");
    egui::Popup::menu(&response).frame(look::pop_frame()).width(300.0).show(|ui| {
        ui.set_min_width(300.0);
        for (i, (caption, rows)) in GROUPS.iter().enumerate() {
            if i > 0 {
                ui.add_space(4.0);
            }
            look::menu_caption(ui, caption);
            for (how, title, sub) in rows.iter() {
                if look::menu_row(ui, title, sub, false) {
                    a.sort = Some(*how);
                }
            }
        }
    });
}

