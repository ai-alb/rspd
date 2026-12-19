//! Closing the window while pages are loaded asks first (html `beforeunload`, 1433). Child of `app.rs`.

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
    /// Once a frame: a close request with pages loaded opens the box instead of closing.
    pub(super) fn leave_guard(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().close_requested()) && self.leave != Leave::Confirmed && !self.items.is_empty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.leave = Leave::Asking;
        }
        if self.leave != Leave::Asking {
            return;
        }
        busy::block(ctx);
        let frame = look::dialog_frame();
        let mut answer = None;
        // a close in the middle of a write leaves the temporary file `<name>.rspdf-tmp` next to the target (R8)
        let running = matches!(self.export, Some(super::export::Export::Running(_)));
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
                ui.label(RichText::new("The page list and its order are lost. Your PDFs and images are not changed.").font(theme::regular(13.0)).color(theme::MUTED));
                if running {
                    ui.add_space(6.0);
                    ui.label(RichText::new("An export is running. If you close now, an unfinished file ending .rspdf-tmp stays next to the PDF.").font(theme::regular(13.0)).color(theme::TEXT));
                }
                ui.add_space(16.0);
                look::button_row(ui, |ui| {
                    if look::dialog_button(ui, Role::Danger, "Close", "Close the window and lose the page list") {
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
