//! The PDF options window (html `size`, `orient`, `margin`, `mode`, `q`, 400-426). The values live in `Prefs`,
//! so they are remembered (`sync_prefs` writes them); the export reads them when the Save window closes.

use eframe::egui;

use super::App;
use crate::export::pdf::Options;

impl App {
    /// The dock's PDF options button.
    pub(super) fn open_pdfopts(&mut self) {
        if self.can_export() {
            self.pdfopts = true;
        }
    }

    /// Once a frame: the window, if open.
    pub(super) fn show_pdfopts(&mut self, ctx: &egui::Context) {
        if self.pdfopts && crate::ui::pdfopts::show(ctx, &mut self.prefs) {
            self.pdfopts = false;
        }
    }

    /// The options for the export that starts now (html `readOpts`, read once). The title is set per file by the job.
    pub(super) fn pdf_options(&self) -> Options {
        let p = &self.prefs;
        Options { size: p.pdf_size, orient: p.pdf_orient, margin: p.pdf_margin as f32, mode: p.pdf_mode, quality: p.pdf_quality.round().clamp(50.0, 100.0) as u8, ..Options::default() }
    }
}
