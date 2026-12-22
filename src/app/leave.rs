//! Closing the window while an export runs asks first. With no export it closes at once (user s166). Child of `app.rs`.

use eframe::egui::{self, vec2, Align2, RichText};

use super::App;
use crate::ui::look::{self, Role};
use crate::ui::{busy, theme};

/// Where the close stands.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Leave {
    #[default]
    No,
    /// The box is open.
    Asking,
    /// The person said close.
    Confirmed,
}

impl App {
    /// Once a frame: a close request during an export opens the box instead of closing.
    pub(super) fn leave_guard(&mut self, ctx: &egui::Context) {
        // a close in the middle of a write leaves an unfinished file (a single PDF: `<name>.rspdf-tmp`, R8)
        let running = matches!(self.export, Some(super::export::Export::Running(_)));
        let temp_file = matches!(&self.export, Some(super::export::Export::Running(job)) if job.temp_file);
        if ctx.input(|i| i.viewport().close_requested()) && self.leave != Leave::Confirmed && running {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.leave = Leave::Asking;
        }
        if self.leave != Leave::Asking {
            return;
        }
        busy::block(ctx);
        let frame = look::dialog_frame();
        let mut answer = None;
        egui::Window::new("Close")
            .id(egui::Id::unique("leave window"))
            .order(egui::Order::Foreground)
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(400.0);
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.label(RichText::new("Close the window?").font(theme::semibold(16.0)).color(theme::TEXT));
                ui.add_space(6.0);
                let warning = if temp_file {
                    "An export is running. If you close now, an unfinished file ending .rspdf-tmp stays next to the PDF."
                } else {
                    "An export is running. If you close now, it stops and the saved files may be incomplete."
                };
                ui.label(RichText::new(warning).font(theme::regular(13.0)).color(theme::TEXT));
                ui.add_space(16.0);
                look::button_row(ui, |ui| {
                    if look::dialog_button(ui, Role::Danger, "Close", "Close the window and stop the export") {
                        answer = Some(Leave::Confirmed);
                    }
                    if look::dialog_button(ui, Role::Secondary, "Stay", "Keep working (Esc)") {
                        answer = Some(Leave::No);
                    }
                });
            });
        if answer.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            answer = Some(Leave::No);
        }
        match answer {
            Some(Leave::Confirmed) => {
                self.leave = Leave::Confirmed;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Some(state) => self.leave = state,
            None => {}
        }
    }
}
