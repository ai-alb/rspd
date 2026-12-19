//! Closing the window while pages are loaded asks first (html `beforeunload`, 1433). Child of `app.rs`.

use eframe::egui::{self, vec2, Align, Align2, Color32, Layout, Margin, RichText, Stroke};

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
        let shadow = egui::Shadow { offset: [0, 14], blur: 36, spread: 0, color: Color32::from_black_alpha(128) };
        let frame = egui::Frame::new()
            .fill(theme::SURF2)
            .stroke(Stroke::new(1.0, theme::LINE2))
            .corner_radius(12)
            .inner_margin(Margin::symmetric(22, 18))
            .shadow(shadow);
        let mut answer = None;
        // a close in the middle of a write leaves a cut file under its final name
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
                ui.set_width(380.0);
                ui.label(RichText::new("Close the window?").font(theme::semibold(16.0)).color(theme::TEXT));
                ui.add_space(6.0);
                ui.label(RichText::new("The page list and its order are lost. Your PDFs and images are not changed.").font(theme::regular(13.0)).color(theme::MUTED));
                if running {
                    ui.add_space(6.0);
                    ui.label(RichText::new("An export is running. If you close now, the file being written stays incomplete.").font(theme::regular(13.0)).color(theme::TEXT));
                }
                ui.add_space(14.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if look::flow(ui, Role::Danger, None, "Close", "Close the window and lose the page list", true) {
                        answer = Some(Leave::Confirmed);
                    }
                    if look::flow(ui, Role::Secondary, None, "Stay", "Keep working (Esc)", true) {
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
