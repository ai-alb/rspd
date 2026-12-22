//! Create PDF, Export selected, Split & export: the Save window, then the worker (`export::job`) with a locked
//! window and a Cancel box. Child of `app.rs`, which keeps the state.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread;

use eframe::egui;

use super::images::ImgPlan;
use super::App;
use crate::export::job::{Job, Made, Outcome, Part, Target};
use crate::export::{names, ocr, split};
use crate::model::page::Page;
use crate::model::source::SourceKind;
use crate::ui::busy::{self, Busy};
use crate::ui::split::{SplitAnswer, SplitAsk};

/// Where an export stands.
pub enum Export {
    /// The Save window is open; the pages are as they were when the button was pressed.
    Choosing(Receiver<Option<PathBuf>>, Plan),
    /// The folder (or ZIP) window of an image export is open.
    Images(Receiver<Option<PathBuf>>, ImgPlan),
    Running(Job),
}

/// What will be saved once the file is chosen.
pub struct Plan {
    groups: Vec<Group>,
    /// Several PDFs: they go into one ZIP.
    zip: bool,
}

/// The pages of one PDF; `src` = name of the source file (split by file only), added to the part name.
struct Group {
    list: Vec<(Arc<Page>, u16)>,
    src: Option<String>,
}

impl App {
    /// Create PDF button or Ctrl+S: all pages as one PDF (html `go`, 1429-1457).
    pub(super) fn start_export(&mut self, ctx: &egui::Context) {
        if !self.can_export() {
            return;
        }
        let list = self.items.iter().map(|item| (item.page.clone(), item.rot)).collect();
        let name = format!("{}.pdf", names::file_name(&self.fname));
        self.ask_for_file(ctx, Plan { groups: vec![Group { list, src: None }], zip: false }, &name);
    }

    /// Export selected: the selected pages as one PDF (html `expSel`, 1632).
    pub(super) fn start_selected(&mut self, ctx: &egui::Context) {
        let list: Vec<_> = self.items.iter().filter(|item| item.sel).map(|item| (item.page.clone(), item.rot)).collect();
        if list.is_empty() || !self.can_export() {
            return;
        }
        let name = format!("{}-selected.pdf", names::file_name(&self.fname));
        self.ask_for_file(ctx, Plan { groups: vec![Group { list, src: None }], zip: false }, &name);
    }

    /// The dock's Split button: opens the Split window.
    pub(super) fn open_split(&mut self) {
        if self.can_export() {
            self.split = Some(SplitAsk::new());
        }
    }

    /// Once a frame: the Split window, if open. Good text closes it and opens the Save window.
    pub(super) fn show_split(&mut self, ctx: &egui::Context) {
        let Some(ask) = &mut self.split else { return };
        match crate::ui::split::show(ctx, ask) {
            SplitAnswer::Waiting => {}
            SplitAnswer::Cancel => self.split = None,
            SplitAnswer::Go(text) => match self.split_plan(&text) {
                Ok(plan) => {
                    self.split = None;
                    let base = names::file_name(&self.fname);
                    let name = if plan.zip { format!("{base}.zip") } else { split::part_name(&base, 0, 1, plan.groups.first().and_then(|g| g.src.as_deref())) };
                    self.ask_for_file(ctx, plan, &name);
                }
                Err(e) => {
                    if let Some(ask) = &mut self.split {
                        ask.error = Some(e);
                    }
                }
            },
        }
    }

    /// The groups the text asks for (html `splitWith`, 1618-1643).
    fn split_plan(&self, text: &str) -> Result<Plan, String> {
        let how = split::parse(text, self.items.len())?;
        let sources: Vec<Option<u64>> = self.items.iter().map(|item| item.page.source().map(|s| s.id)).collect();
        let by_file = how == split::How::PerFile;
        let groups: Vec<Group> = split::groups(&how, &sources)
            .into_iter()
            .map(|g| {
                let items = &self.items[g.at];
                let src = if by_file { items.iter().find_map(|item| item.page.source()).map(|s| s.name.clone()) } else { None };
                Group { list: items.iter().map(|item| (item.page.clone(), item.rot)).collect(), src }
            })
            .collect();
        let zip = groups.len() > 1;
        Ok(Plan { groups, zip })
    }

    /// Nothing is running and there are pages.
    pub(super) fn can_export(&self) -> bool {
        !self.items.is_empty() && self.export.is_none() && self.split.is_none() && self.scan.is_none() && !self.adder.busy()
    }

    /// The OCR button: reads every page without text, with the options of Export settings, OCR.
    pub(super) fn start_ocr(&mut self, ctx: &egui::Context) {
        if !self.can_export() || self.ocr_job.is_some() {
            return;
        }
        let cfg = match self.ocr_config() {
            Ok(cfg) => cfg,
            Err(e) => {
                self.say(format!("{e} Download them in Export settings, OCR."), true);
                return;
            }
        };
        let list = self.items.iter().map(|it| (it.page.clone(), it.rot)).collect();
        let again = ctx.clone();
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || again.request_repaint());
        self.ocr_job = Some(ocr::start_all(list, cfg, repaint));
    }

    /// Once a frame: the background OCR run. It stops when the list is emptied.
    fn poll_ocr(&mut self) {
        let Some(job) = &self.ocr_job else { return };
        if self.items.is_empty() {
            job.cancel();
        }
        if let Some(outcome) = job.poll() {
            self.ocr_job = None;
            self.export_done(outcome);
        }
    }

    /// Opens the Save window in a thread (S8: starts in the folder of the first file).
    fn ask_for_file(&mut self, ctx: &egui::Context, plan: Plan, default_name: &str) {
        self.stop_estimate();
        let dir = plan.groups.iter().flat_map(|g| g.list.iter()).find_map(|(page, _)| page.source()).and_then(|s| s.path.parent().map(PathBuf::from));
        let zip = plan.zip;
        let default_name = default_name.to_owned();
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let base = if zip {
                rfd::FileDialog::new().set_title("Save ZIP").add_filter("ZIP", &["zip"])
            } else {
                rfd::FileDialog::new().set_title("Save PDF").add_filter("PDF", &["pdf"])
            };
            let mut dialog = base.set_file_name(default_name);
            if let Some(dir) = dir {
                dialog = dialog.set_directory(dir);
            }
            // a closed window gives nothing
            let _ = tx.send(dialog.save_file());
            ctx.request_repaint();
        });
        self.export = Some(Export::Choosing(rx, plan));
    }

    /// Once a frame: moves the export on and reports the end.
    pub(super) fn poll_export(&mut self, ctx: &egui::Context) {
        self.poll_ocr();
        match self.export.take() {
            None => {}
            Some(Export::Choosing(rx, plan)) => match rx.try_recv() {
                Ok(Some(path)) => {
                    let again = ctx.clone();
                    let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || again.request_repaint());
                    let (parts, target) = plan.into_job(path);
                    // an existing file is never overwritten (the writer refuses too): say so before the build, not after it
                    let (Target::Pdf(chosen) | Target::Zip(chosen)) = &target;
                    if chosen.exists() {
                        let name = chosen.file_name().map_or_else(|| chosen.display().to_string(), |n| n.to_string_lossy().into_owned());
                        self.say(format!("\"{name}\" already exists. Nothing was saved. Choose another name."), true);
                        return;
                    }
                    let options = match self.export_options() {
                        Ok(options) => options,
                        Err(e) => {
                            self.say(e, true);
                            return;
                        }
                    };
                    self.export = Some(Export::Running(Job::start(parts, target, options, repaint)));
                }
                Ok(None) => {}
                Err(TryRecvError::Empty) => self.export = Some(Export::Choosing(rx, plan)),
                Err(TryRecvError::Disconnected) => self.say("The Save window did not open.", true),
            },
            Some(Export::Images(rx, plan)) => match rx.try_recv() {
                Ok(Some(path)) => self.export = Some(Export::Running(plan.start(path, ctx))),
                Ok(None) => {}
                Err(TryRecvError::Empty) => self.export = Some(Export::Images(rx, plan)),
                Err(TryRecvError::Disconnected) => self.say("The window did not open.", true),
            },
            Some(Export::Running(job)) => match job.poll() {
                None => self.export = Some(Export::Running(job)),
                Some(outcome) => {
                    self.export_done(outcome);
                }
            },
        }
    }

    fn export_done(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Saved { path, pages, files, bytes, made, dropped, notes, signs, over } => {
                let s = if pages == 1 { "" } else { "s" };
                let mut note = String::new();
                // R81: comments and drawings that are not in the saved file
                if notes > 0 {
                    note.push_str(&format!(" {notes} comment{s2}, drawing{s2} or form field{s2} left out (the export has a black box, or it cannot be carried).", s2 = if notes == 1 { "" } else { "s" }));
                }
                if signs > 0 {
                    note.push_str(&format!(" {signs} signature{} kept as a picture only: no longer valid in this file.", if signs == 1 { "" } else { "s" }));
                }
                // I2: links that point to a page that is not in the file, or that do something other than open a page or an address
                if dropped > 0 {
                    note.push_str(&format!(" {dropped} link{} left out (page not in the file, not allowed, or under a black box).", if dropped == 1 { "" } else { "s" }));
                }
                // I21: said, never silent
                if over > 0 {
                    let which = if files == 1 { "The file is".to_owned() } else { format!("{over} of {files} PDFs are") };
                    note.push_str(&format!(" {which} still over the target size: this is the smallest that could be made. Only scans and pictures can be made smaller."));
                }
                // R29: a password PDF was opened with its password; its pages are saved without it
                if self.items.iter().any(|item| item.page.source().is_some_and(|s| matches!(s.kind, SourceKind::Pdf { locked: true, .. }))) {
                    note.push_str(" Output is not encrypted.");
                }
                let text = match made {
                    Made::Pdf => format!("Saved {pages} page{s} ({}) to {}.{note}", size(bytes), path.display()),
                    Made::Zip => format!("Saved {} with {files} PDFs, {pages} page{s} ({}).{note}", path.display(), size(bytes)),
                    Made::Folder => format!("Too big for one ZIP: saved {files} PDFs, {pages} page{s} ({}) into the folder {}.{note}", size(bytes), path.display()),
                };
                self.say(text, false);
            }
            Outcome::Images(saved) => self.images_done(saved),
            Outcome::Read { read, want, secs, cancelled } => {
                let took = if secs < 60 { format!("{secs} s") } else { format!("{} min {} s", secs / 60, secs % 60) };
                let on = match ocr::backend() {
                    b @ ("GPU" | "CPU") if read > 0 => format!(" on the {b}"),
                    _ => String::new(),
                };
                let s = if read == 1 { "" } else { "s" };
                let text = if cancelled {
                    format!("OCR stopped after {took}{on}: {read} of {want} pages read. They stay read.")
                } else if want == 0 {
                    "OCR: nothing to read. Every page has text already.".to_owned()
                } else {
                    format!("OCR read {read} page{s} in {took}{on}. Select text in the preview; an exported PDF is searchable.")
                };
                self.say(text, false);
            }
            Outcome::Cancelled => self.say("Export cancelled. Nothing was saved.", false),
            Outcome::Failed(text) => self.say(text, true),
        }
    }

    /// The locked window with its box while an export runs.
    pub(super) fn export_overlay(&mut self, ctx: &egui::Context) {
        let Some(export) = &self.export else { return };
        let cancel = match export {
            Export::Choosing(_, plan) => {
                let title = if plan.zip { "Save ZIP" } else { "Save PDF" };
                let busy = Busy { title, detail: "Choose the file in the window that opened.", fraction: None, can_cancel: false, cancel_tip: "" };
                busy::show(ctx, &busy)
            }
            Export::Images(_, plan) => {
                let (title, detail) = if plan.zip { ("Save ZIP", "Choose the ZIP file in the window that opened.") } else { ("Choose folder", "Choose the folder in the window that opened.") };
                let busy = Busy { title, detail, fraction: None, can_cancel: false, cancel_tip: "" };
                busy::show(ctx, &busy)
            }
            Export::Running(job) => {
                let (done, total) = (job.done(), job.total.max(1));
                let per = job.per_page.max(1);
                let detail = if job.cancelled() {
                    "Cancelling\u{2026}".to_owned()
                } else if per > 1 && done == 0 && self.ocr_job.is_some() {
                    "Waiting for OCR to finish (see the top bar)".to_owned()
                } else if per > 1 {
                    let time = ocr::took(job.began.elapsed());
                    let on = if done < total / per { format!(" \u{b7} {}", ocr::backend()) } else { String::new() };
                    format!("{} of {} pages (reading text first) \u{b7} {time}{on}", done / per, total / per)
                } else {
                    format!("{done} of {total} pages")
                };
                let tip = match job.title {
                    "Creating images" => "Stop. Images already saved in a folder stay",
                    _ => "Stop and save nothing (Esc)",
                };
                let busy = Busy { title: job.title, detail: &detail, fraction: Some(done as f32 / total as f32), can_cancel: !job.cancelled(), cancel_tip: tip };
                busy::show(ctx, &busy)
            }
        };
        if cancel {
            if let Some(Export::Running(job)) = &self.export {
                job.cancel();
            }
        }
    }
}

impl Plan {
    /// The parts and the target for the file the person chose. One PDF: exactly that file. Several: a ZIP, the
    /// parts named `base-001[-source].pdf` after the chosen name (html `splitWith`).
    fn into_job(self, chosen: PathBuf) -> (Vec<Part>, Target) {
        if !self.zip {
            let path = with_ext(chosen, "pdf");
            let name = path.file_name().map_or_else(|| "combined.pdf".to_owned(), |n| n.to_string_lossy().into_owned());
            let parts = self.groups.into_iter().map(|g| Part { name: name.clone(), list: g.list }).collect();
            return (parts, Target::Pdf(path));
        }
        let path = with_ext(chosen, "zip");
        let base = names::file_name(&path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
        let count = self.groups.len();
        let parts = self.groups.into_iter().enumerate().map(|(k, g)| Part { name: split::part_name(&base, k, count, g.src.as_deref()), list: g.list }).collect();
        (parts, Target::Zip(path))
    }
}

/// The name always ends in `ext` (html adds it to the file name box).
pub(super) fn with_ext(path: PathBuf, ext: &str) -> PathBuf {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
        return path;
    }
    let mut text = path.into_os_string();
    text.push(".");
    text.push(ext);
    PathBuf::from(text)
}

/// File size for the status line.
pub(super) fn size(bytes: usize) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else {
        format!("{:.0} KB", (b / KB).max(1.0))
    }
}
