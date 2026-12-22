//! The window that lists what the files tell about who they came from.

use eframe::egui::{self, RichText};

use super::look::{self, Role};
use super::theme;
use crate::export::inspect::{self, Row, KINDS};

pub enum Act {
    None,
    Close,
    /// Leave these kinds out of PDF exports from now on (0 = keep everything).
    Remove(u8),
}

/// Draws the window. `rows` = `None` while the files are being looked at. `ticks` = the boxes; `active` = what exports
/// leave out now.
pub fn show(ctx: &egui::Context, rows: Option<&[Row]>, ticks: &mut u8, active: u8) -> Act {
    let screen = ctx.content_rect();
    let wide = (screen.width() - 96.0).clamp(320.0, 640.0);
    let tall = (screen.height() - 220.0).max(160.0);
    let mut act = Act::None;
    let shown = egui::Modal::new(egui::Id::unique("identifying info")).frame(look::dialog_frame()).show(ctx, |ui| {
        ui.set_width(wide);
        ui.label(RichText::new("Identifying info in your files").font(theme::semibold(16.0)).color(theme::TEXT));
        ui.add_space(8.0);
        egui::ScrollArea::vertical().max_height(tall).auto_shrink([false, true]).show(ui, |ui| match rows {
            None => {
                ui.label(RichText::new("Looking\u{2026}").color(theme::MUTED));
            }
            Some([]) => {
                ui.label(RichText::new("Nothing found. What is visible on the pages is not checked.").color(theme::MUTED));
            }
            Some(rows) => {
                for (kind, title) in KINDS.iter().enumerate() {
                    let of: Vec<&Row> = rows.iter().filter(|r| r.kind == kind).collect();
                    if of.is_empty() {
                        continue;
                    }
                    ui.add_space(8.0);
                    let heading = format!("{title} ({})", of.len());
                    if kind == inspect::LAYER {
                        ui.label(RichText::new(format!("{heading}, cannot be removed yet")).font(theme::semibold(13.0)).color(theme::MUTED));
                    } else {
                        let mut on = *ticks & inspect::bit(kind) != 0;
                        look::check(ui, &mut on, &heading, "Tick to leave these out of PDF exports");
                        *ticks = if on { *ticks | inspect::bit(kind) } else { *ticks & !inspect::bit(kind) };
                    }
                    for r in of {
                        ui.label(RichText::new(&r.value).font(theme::regular(13.0)).color(theme::TEXT));
                        ui.label(RichText::new(&r.file).font(theme::regular(11.5)).color(theme::MUTED));
                    }
                }
            }
        });
        ui.add_space(8.0);
        ui.label(RichText::new("Applies to PDF exports; Picture data also to image exports. Your files are not changed. Removed comments, form answers and signatures disappear from the pages.").font(theme::regular(12.0)).color(theme::MUTED));
        ui.add_space(12.0);
        look::button_row(ui, |ui| {
            if look::flow(ui, Role::Secondary, None, "Done", "Close without changing the choice (Esc)", true) {
                act = Act::Close;
            }
            if look::flow(ui, Role::Danger, None, "Remove everything", "Leave out every kind, listed or not (hidden layers cannot be removed yet)", true) {
                act = Act::Remove(inspect::EVERYTHING);
            }
            if look::flow(ui, Role::Danger, None, "Remove ticked", "Leave out the ticked kinds", *ticks != 0) {
                act = Act::Remove(*ticks);
            }
            if look::flow(ui, Role::Secondary, None, "Keep everything", "Exports keep all of it again", active != 0) {
                act = Act::Remove(0);
            }
        });
    });
    if matches!(act, Act::None) && shown.should_close() {
        act = Act::Close;
    }
    act
}
