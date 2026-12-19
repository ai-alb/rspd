//! The Split window (html `ask`, 1596-1600): what to split by. The rules are in `export/split.rs`.

use eframe::egui::{self, vec2, Align2, RichText};

use super::look::{self, Role};
use super::{busy, theme};

/// The box while it is open.
pub struct SplitAsk {
    pub text: String,
    /// What was wrong with the last text (red line until typing again).
    pub error: Option<String>,
}

impl SplitAsk {
    pub fn new() -> Self {
        Self { text: "10".to_owned(), error: None }
    }
}

pub enum SplitAnswer {
    Waiting,
    Go(String),
    Cancel,
}

/// The window over a dimmed, locked app. Enter splits, Esc cancels.
pub fn show(ctx: &egui::Context, ask: &mut SplitAsk) -> SplitAnswer {
    busy::block(ctx);
    let mut answer = SplitAnswer::Waiting;
    let frame = look::dialog_frame();
    egui::Window::new("Split")
        .id(egui::Id::unique("split window"))
        .order(egui::Order::Foreground)
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new("Split into several PDFs").font(theme::semibold(16.0)).color(theme::TEXT));
            ui.add_space(8.0);
            for line in [
                "Type a number N for a new PDF every N pages (for example 10),",
                "or \"file\" for one PDF per source file,",
                "or page ranges such as 1-3, 5, 8-10 (one PDF per range).",
            ] {
                ui.label(RichText::new(line).font(theme::regular(13.0)).color(theme::MUTED));
            }
            ui.add_space(4.0);
            ui.label(RichText::new("More than one PDF is saved together as a single ZIP.").font(theme::regular(13.0)).color(theme::MUTED));
            ui.add_space(10.0);
            let response = look::text_field(ui, "split", &mut ask.text, f32::INFINITY, 0, "10, file, or 1-3, 5, 8-10", false);
            if response.changed() {
                ask.error = None;
            }
            if !response.has_focus() {
                response.request_focus();
            }
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if let Some(error) = &ask.error {
                ui.add_space(4.0);
                ui.label(RichText::new(error).font(theme::regular(13.0)).color(theme::ERR));
            }
            ui.add_space(14.0);
            let mut go = enter;
            look::button_row(ui, |ui| {
                go |= look::flow(ui, Role::Primary, None, "Split", "Choose the file and save (Enter)", true);
                if look::flow(ui, Role::Secondary, None, "Cancel", "Close without saving (Esc)", true) {
                    answer = SplitAnswer::Cancel;
                }
            });
            if go {
                answer = SplitAnswer::Go(ask.text.clone());
            }
        });
    if matches!(answer, SplitAnswer::Waiting) && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        answer = SplitAnswer::Cancel;
    }
    answer
}
