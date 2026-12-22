//! The Export settings popover (html `size`, `orient`, `margin`, `mode`, `q`, 400-426 and `fmt`, `dpi`, `q`, `pat`,
//! `zipOpt`, 1459-1575). The values live in `Prefs`, so they are remembered (`sync_prefs` writes them); the export
//! reads them when it starts. Child of `app.rs`.

use eframe::egui;

use crate::export::inspect;
use super::App;
use crate::export::ocr;
use crate::export::ocr_fetch::{Fetch, State};
use crate::export::pdf::{Meta, Options};
use crate::ui::expopts::TextState;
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
        let info = if self.prefs.bar_images { self.image_info() } else { Info::default() };
        let text = self.text_state(ctx);
        let out = crate::ui::expopts::show(ctx, &mut self.prefs, &self.fname, self.settings_at, self.dock_at, &info, &text);
        if out.fetch {
            self.start_text_fetch(ctx);
        }
        if out.measure {
            self.start_measure(ctx);
        }
        if out.close || out.inspect {
            self.close_xopts();
        }
        if out.inspect {
            self.open_idinfo(ctx);
        }
    }

    /// Whether the text option can be used, looked at while the popover is open; follows a running download.
    fn text_state(&mut self, ctx: &egui::Context) -> TextState {
        if let Some(f) = &self.text_fetch {
            match f.state() {
                State::Running(what) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(300));
                    return TextState::Busy(format!("{what} ..."));
                }
                State::Done => self.text_err = None,
                State::Failed(e) => self.text_err = Some(e),
            }
            self.text_fetch = None;
        }
        match ocr::find(self.ocr_model(), !self.prefs.ocr_cpu) {
            Ok(_) => TextState::Ready,
            Err(why) => TextState::Missing(match &self.text_err {
                Some(e) => format!("{e} {why}"),
                None => why,
            }),
        }
    }

    fn start_text_fetch(&mut self, ctx: &egui::Context) {
        if self.text_fetch.is_some() {
            return;
        }
        if let Some((dir, lack)) = ocr::lacking(self.ocr_model()) {
            if !lack.is_empty() {
                self.text_err = None;
                self.text_fetch = Some(Fetch::start(dir, lack));
                ctx.request_repaint();
            }
        }
    }

    /// Picture data (GPS, camera, dates) is left out of exports.
    pub(super) fn scrubs_pictures(&self) -> bool {
        self.prefs.meta_strip || self.remove & inspect::bit(inspect::PICTURE) != 0
    }

    /// The options for the export that starts now (html `readOpts`, read once). The title is set per file by the job.
    pub(super) fn pdf_options(&self) -> Options {
        let p = &self.prefs;
        let mut remove = self.remove;
        if p.meta_strip {
            remove |= inspect::bit(inspect::DOC) | inspect::bit(inspect::PICTURE);
        }
        Options { remove, target: u64::from(p.pdf_target) * 1_000_000, size: p.pdf_size, orient: p.pdf_orient, margin: p.pdf_margin as f32, mode: p.pdf_mode, quality: p.pdf_quality.round().clamp(50.0, 100.0) as u8, fit_pdf: p.pdf_fit,
            shrink: (p.pdf_shrink > 0).then(|| crate::export::shrink::Shrink { dpi: p.pdf_shrink, quality: p.shrink_quality.round().clamp(50.0, 100.0) as u8, text: p.shrink_text }),
            meta: Meta { title: clean(&p.meta_title), author: clean(&p.meta_author), subject: clean(&p.meta_subject), keywords: clean(&p.meta_keywords), strip: remove & inspect::bit(inspect::DOC) != 0 },
            ..Options::default()
        }
    }

    fn ocr_model(&self) -> ocr::Model {
        if self.prefs.ocr_medium {
            ocr::Model::Medium
        } else {
            ocr::Model::Small
        }
    }

    pub(super) fn ocr_config(&self) -> Result<ocr::Cfg, String> {
        ocr::find(self.ocr_model(), !self.prefs.ocr_cpu)
    }

    /// The options of a PDF export, with the text step when it is on. `Err` = the text step cannot run (runtime or model files
    /// missing): the export does not start, so the person never gets a file without the text they asked for. With the
    /// option off, pages read already (OCR button, preview) keep their text.
    pub(super) fn export_options(&self) -> Result<Options, String> {
        let mut o = self.pdf_options();
        if self.prefs.pdf_ocr {
            o.ocr = Some(self.ocr_config().map_err(|e| format!("{e} Nothing was saved. Switch off the OCR option in Export settings to export without it."))?);
        } else {
            o.text = Some(ocr::stored_source());
        }
        Ok(o)
    }
}

/// A document info field as written to the file: no control characters, no outer spaces, at most `META_MAX` characters.
fn clean(text: &str) -> String {
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    text.trim().chars().take(crate::settings::META_MAX).collect()
}
