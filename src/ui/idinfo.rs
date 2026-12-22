//! The window that lists what the files tell about who they came from.

use eframe::egui::{self, RichText};

use super::look::{self, Role};
use super::theme;
use crate::export::inspect::{Row, KINDS};

/// Draws the window. `rows` = `None` while the files are being looked at. Returns true to close it.
pub fn show(ctx: &egui::Context, rows: Option<&[Row]>) -> bool {
    let screen = ctx.content_rect();
    let wide = (screen.width() - 96.0).clamp(320.0, 640.0);
    let tall = (screen.height() - 220.0).max(160.0);
    let mut close = false;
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
                    ui.label(RichText::new(format!("{title} ({})", of.len())).font(theme::semibold(13.0)).color(theme::ACCENT_TEXT));
                    for r in of {
                        ui.label(RichText::new(&r.value).font(theme::regular(13.0)).color(theme::TEXT));
                        ui.label(RichText::new(&r.file).font(theme::regular(11.5)).color(theme::MUTED));
                    }
                }
            }
        });
        ui.add_space(12.0);
        look::button_row(ui, |ui| {
            if look::flow(ui, Role::Secondary, None, "Done", "Close (Esc)", true) {
                close = true;
            }
        });
    });
    close || shown.should_close()
}
