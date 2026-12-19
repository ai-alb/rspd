//! The box shown while a job runs: the window below is locked, only Cancel works (S9, html `#progw`).

use eframe::egui::{self, vec2, Align, Align2, Color32, Layout, Margin, Order, Pos2, ProgressBar, RichText, Sense, Stroke};

use super::look::{self, Role};
use super::theme;

pub struct Busy<'a> {
    pub title: &'a str,
    pub detail: &'a str,
    /// 0 to 1; `None` when the amount is not known (no bar).
    pub fraction: Option<f32>,
    pub can_cancel: bool,
    /// Hover text of the Cancel button.
    pub cancel_tip: &'a str,
}

/// Dims the window and takes every click, so a box on top is the only thing that works.
pub fn block(ctx: &egui::Context) {
    egui::Area::new(egui::Id::unique("busy block")).order(Order::Middle).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(ctx.content_rect().size(), Sense::click_and_drag());
        ui.painter().rect_filled(rect, 0.0, Color32::from_black_alpha(110));
    });
}

/// Draws the box over a layer that takes every click. True when Cancel (or Esc) was pressed.
pub fn show(ctx: &egui::Context, busy: &Busy<'_>) -> bool {
    block(ctx);
    let mut cancel = false;
    let shadow = egui::Shadow { offset: [0, 14], blur: 36, spread: 0, color: Color32::from_black_alpha(128) };
    let frame = egui::Frame::new()
        .fill(theme::SURF2)
        .stroke(Stroke::new(1.0, theme::LINE2))
        .corner_radius(12)
        .inner_margin(Margin::symmetric(22, 18))
        .shadow(shadow);
    egui::Window::new("Working")
        .id(egui::Id::unique("busy window"))
        .order(Order::Foreground)
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new(busy.title).font(theme::semibold(16.0)).color(theme::TEXT));
            ui.add_space(6.0);
            ui.label(RichText::new(busy.detail).font(theme::regular(13.0)).color(theme::MUTED));
            if let Some(f) = busy.fraction {
                ui.add_space(10.0);
                ui.add(ProgressBar::new(f.clamp(0.0, 1.0)).desired_width(ui.available_width()).fill(theme::ACCENT).animate(false));
            }
            if busy.can_cancel {
                ui.add_space(14.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    cancel = look::flow(ui, Role::Secondary, None, "Cancel", busy.cancel_tip, true);
                });
            }
        });
    cancel || (busy.can_cancel && ctx.input(|i| i.key_pressed(egui::Key::Escape)))
}
