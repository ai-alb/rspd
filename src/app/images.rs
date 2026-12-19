//! Export images: the window, the folder or ZIP pick, the message at the end (html `runImages` / `exportImages`,
//! 1459-1575). Child of `app.rs`; the work itself is `export::imgjob`.

use std::path::PathBuf;
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::thread;

use eframe::egui;

use super::export::{size, with_ext, Export};
use super::App;
use crate::export::imgjob::{self, Dest, Place, Saved};
use crate::export::job::Job;
use crate::export::render::{self, Settings};
use crate::export::{imgs, names};
use crate::model::edit;
use crate::model::page::Page;
use crate::ui::images::{ImagesAnswer, ImagesAsk};

/// What will be made once the folder or file is chosen.
pub struct ImgPlan {
    items: Vec<(Arc<Page>, u16)>,
    names: Vec<String>,
    settings: Settings,
    /// One ZIP (else a folder).
    pub(super) zip: bool,
}

impl ImgPlan {
    /// Starts the worker for the folder or ZIP file the person chose.
    pub(super) fn start(self, chosen: PathBuf, ctx: &egui::Context) -> Job {
        let again = ctx.clone();
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || again.request_repaint());
        let dest = if self.zip { Dest::Zip(with_ext(chosen, "zip")) } else { Dest::Folder(chosen) };
        imgjob::start(imgjob::Plan { items: self.items, names: self.names, settings: self.settings, dest }, repaint)
    }
}

/// Source file name without its last extension (html `replace(/\.[^.]+$/, '')`).
pub(super) fn stem(name: &str) -> &str {
    match name.rfind('.') {
        Some(at) if at + 1 < name.len() => &name[..at],
        _ => name,
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

impl App {
    /// The dock's Export images button: opens the window.
    pub(super) fn open_images(&mut self, ctx: &egui::Context) {
        if self.can_export() {
            let mut ask = ImagesAsk::new(edit::selected(&self.items), self.items.len(), &self.prefs);
            ask.name = self.fname.clone();
            self.images = Some(ask);
            self.start_img_est(ctx);
        }
    }

    /// The dock's primary button in a picture mode: exports with the remembered options, no window (the selected
    /// pages when some are selected, else all). `Export settings` opens the window to change them.
    pub(super) fn start_images_bar(&mut self, ctx: &egui::Context) {
        if !self.can_export() {
            return;
        }
        let mut ask = ImagesAsk::new(edit::selected(&self.items), self.items.len(), &self.prefs);
        ask.name = self.fname.clone();
        self.start_images(ctx, &ask);
    }

    /// Once a frame: the window, if open. Export closes it and opens the folder or Save window.
    pub(super) fn show_images(&mut self, ctx: &egui::Context) {
        if self.images.is_none() {
            return;
        }
        let info = self.image_info(ctx);
        let Some(ask) = &mut self.images else { return };
        match crate::ui::images::show(ctx, ask, &info) {
            ImagesAnswer::Waiting => {}
            ImagesAnswer::Measure => self.start_measure(ctx),
            ImagesAnswer::Cancel => {
                self.stop_img_est();
                if let Some(ask) = self.images.take() {
                    self.remember_images(&ask);
                }
            }
            ImagesAnswer::Go => {
                self.stop_img_est();
                if let Some(ask) = self.images.take() {
                    self.remember_images(&ask);
                    self.start_images(ctx, &ask);
                }
            }
        }
    }

    /// The window's options become the remembered ones (written by `sync_prefs`).
    fn remember_images(&mut self, ask: &ImagesAsk) {
        self.prefs.format = ask.format;
        self.prefs.dpi = ask.dpi;
        self.prefs.quality = ask.quality.round().clamp(50.0, 100.0);
        self.prefs.pattern = ask.pattern.trim().to_owned();
        self.prefs.zip = ask.zip;
    }

    fn start_images(&mut self, ctx: &egui::Context, ask: &ImagesAsk) {
        let only = ask.selected_only && ask.selected > 0;
        let items: Vec<(Arc<Page>, u16)> = self.items.iter().filter(|item| !only || item.sel).map(|item| (item.page.clone(), item.rot)).collect();
        let n = items.len();
        if n == 0 {
            return;
        }
        let base = names::file_name(&ask.name);
        let mut files: Vec<String> = items
            .iter()
            .enumerate()
            .map(|(i, (page, own))| {
                let src = page.source().map_or("", |s| stem(&s.name));
                imgs::image_name(&ask.pattern, &base, i, n, src, page.page_no(), render::ext_of(page, *own, ask.format))
            })
            .collect();
        imgs::unique(&mut files);
        let settings = Settings { format: ask.format, dpi: ask.dpi, quality: ask.quality.round().clamp(1.0, 100.0) as u8 };
        // one picture in a ZIP makes no sense: it goes into a folder (html saves a single image as a plain file)
        let zip = ask.zip && n > 1;
        let dir = items.iter().find_map(|(page, _)| page.source()).and_then(|s| s.path.parent().map(PathBuf::from));
        let zip_name = format!("{base}.zip");
        let (tx, rx) = channel();
        let again = ctx.clone();
        thread::spawn(move || {
            let picked = if zip {
                let mut dialog = rfd::FileDialog::new().set_title("Save ZIP").add_filter("ZIP", &["zip"]).set_file_name(zip_name);
                if let Some(dir) = dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog.save_file()
            } else {
                let mut dialog = rfd::FileDialog::new().set_title("Choose the folder for the images");
                if let Some(dir) = dir {
                    dialog = dialog.set_directory(dir);
                }
                dialog.pick_folder()
            };
            // a closed window gives nothing
            let _ = tx.send(picked);
            again.request_repaint();
        });
        self.export = Some(Export::Images(rx, ImgPlan { items, names: files, settings, zip }));
    }

    /// The status line for a finished image export (html 1572).
    pub(super) fn images_done(&mut self, s: Saved) {
        let n = s.files;
        if s.cancelled {
            let text = if n == 0 {
                "Export cancelled. Nothing was saved.".to_owned()
            } else {
                format!("Export cancelled. {n} image{} already saved in {}.", plural(n), s.path.display())
            };
            self.say(text, false);
            return;
        }
        let mut text = String::new();
        if s.rendered > 0 {
            let r = s.rendered;
            let (have, were) = if r == 1 { ("has", "it was") } else { ("have", "they were") };
            text = format!("{r} of {n} page{} {have} text or several pictures, so {were} rendered as JPEG. ", plural(r));
        }
        text.push_str(&format!("Saved {n} image{}", plural(n)));
        if n > 1 && s.place != Place::Zip {
            text.push_str(&format!(" ({} \u{2026} {})", s.first, s.last));
        }
        text.push_str(&format!(" ({})", size(s.bytes)));
        match s.place {
            Place::Folder => text.push_str(&format!(" to {}.", s.path.display())),
            Place::Zip => text.push_str(&format!(" as {}.", s.path.display())),
            Place::ZipFolder => text.push_str(&format!(". Too big for one ZIP: they are in the folder {}.", s.path.display())),
        }
        if s.renamed > 0 {
            let r = s.renamed;
            text.push_str(&format!(" {r} file{} got a -2, -3 ... name because the folder already had that name.", plural(r)));
        }
        self.say(text, false);
    }
}
