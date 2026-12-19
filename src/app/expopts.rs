//! The Export settings popover (html `size`, `orient`, `margin`, `mode`, `q`, 400-426 and `fmt`, `dpi`, `q`, `pat`,
//! `zipOpt`, 1459-1575). The values live in `Prefs`, so they are remembered (`sync_prefs` writes them); the export
//! reads them when it starts. Child of `app.rs`.

use eframe::egui;

use super::App;
use crate::export::pdf::Options;
use crate::ui::images::Info;

impl App {
    /// The dock's `Export settings` button: opens the popover, or closes it when it is open.
    pub(super) fn toggle_xopts(&mut self) {
        if self.xopts {
            self.close_xopts();
        } else if self.can_export() {
            self.xopts = true;
        }
    }

    fn close_xopts(&mut self) {
        self.xopts = false;
        self.stop_img_est();
    }

    /// Once a frame: the popover, if open. It closes itself when an export starts or the pages are gone.
    pub(super) fn show_xopts(&mut self, ctx: &egui::Context) {
        if !self.xopts {
            return;
        }
        if !self.can_export() {
            self.close_xopts();
            return;
        }
        let pictures = self.prefs.bar_images;
        if pictures && (self.img_est.is_none() || self.img_est_stale()) {
            self.start_img_est(ctx);
        } else if !pictures && self.img_est.is_some() {
            self.stop_img_est();
        }
        let info = if pictures { self.image_info(ctx) } else { Info::default() };
        let out = crate::ui::expopts::show(ctx, &mut self.prefs, &self.fname, self.settings_at, self.dock_at, &info);
        if out.measure {
            self.start_measure(ctx);
        }
        if out.close {
            self.close_xopts();
        }
    }

    /// The options for the export that starts now (html `readOpts`, read once). The title is set per file by the job.
    pub(super) fn pdf_options(&self) -> Options {
        let p = &self.prefs;
        Options { size: p.pdf_size, orient: p.pdf_orient, margin: p.pdf_margin as f32, mode: p.pdf_mode, quality: p.pdf_quality.round().clamp(50.0, 100.0) as u8, fit_pdf: p.pdf_fit, ..Options::default() }
    }
}
