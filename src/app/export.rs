//! Create PDF: the Save window, then the worker (`export::job`) with a locked window and a Cancel box.
//! Child of `app.rs`, which keeps the state.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread;

use eframe::egui;

use super::App;
use crate::export::job::{Job, Outcome};
use crate::model::page::Page;
use crate::ui::busy::{self, Busy};

/// Where an export stands.
pub enum Export {
    /// The Save window is open; the pages are as they were when the button was pressed.
    Choosing(Receiver<Option<PathBuf>>, Vec<(Arc<Page>, u16)>),
    Running(Job),
}

impl App {
    /// Create PDF button or Ctrl+S: ask for the file, then build it (html `go`, 1429-1457).
    pub(super) fn start_export(&mut self, ctx: &egui::Context) {
        if self.items.is_empty() || self.export.is_some() || self.adder.busy() {
            return;
        }
        let list: Vec<(Arc<Page>, u16)> = self.items.iter().map(|item| (item.page.clone(), item.rot)).collect();
        // the Save window starts in the folder of the first file (design S8)
        let dir = self.items.iter().find_map(|item| item.page.source()).and_then(|s| s.path.parent().map(PathBuf::from));
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new().set_title("Save PDF").add_filter("PDF", &["pdf"]).set_file_name("combined.pdf");
            if let Some(dir) = dir {
                dialog = dialog.set_directory(dir);
            }
            // a closed window gives nothing
            let _ = tx.send(dialog.save_file());
            ctx.request_repaint();
        });
        self.export = Some(Export::Choosing(rx, list));
    }

    /// Once a frame: moves the export on and reports the end.
    pub(super) fn poll_export(&mut self, ctx: &egui::Context) {
        match self.export.take() {
            None => {}
            Some(Export::Choosing(rx, list)) => match rx.try_recv() {
                Ok(Some(path)) => {
                    let again = ctx.clone();
                    let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || again.request_repaint());
                    self.export = Some(Export::Running(Job::start(list, with_pdf(path), repaint)));
                }
                Ok(None) => {}
                Err(TryRecvError::Empty) => self.export = Some(Export::Choosing(rx, list)),
                Err(TryRecvError::Disconnected) => self.say("The Save window did not open.", true),
            },
            Some(Export::Running(job)) => match job.poll() {
                None => self.export = Some(Export::Running(job)),
                Some(outcome) => self.export_done(outcome),
            },
        }
    }

    fn export_done(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Saved { path, pages, bytes } => {
                let s = if pages == 1 { "" } else { "s" };
                let note = if self.items.iter().any(|item| item.page.pdf_page_no().is_some()) {
                    " Bookmarks, form fields and links of the source PDFs are not carried over."
                } else {
                    ""
                };
                self.say(format!("Saved {pages} page{s} ({}) to {}.{note}", size(bytes), path.display()), false);
            }
            Outcome::Cancelled => self.say("Export cancelled. Nothing was saved.", false),
            Outcome::Failed(text) => self.say(text, true),
        }
    }

    /// The locked window with its box while an export runs.
    pub(super) fn export_overlay(&mut self, ctx: &egui::Context) {
        let Some(export) = &self.export else { return };
        let cancel = match export {
            Export::Choosing(..) => {
                let busy = Busy { title: "Save PDF", detail: "Choose the file in the window that opened.", fraction: None, can_cancel: false };
                busy::show(ctx, &busy)
            }
            Export::Running(job) => {
                let (done, total) = (job.done(), job.total.max(1));
                let detail = if job.cancelled() { "Cancelling\u{2026}".to_owned() } else { format!("{done} of {total} pages") };
                let busy = Busy { title: "Creating PDF", detail: &detail, fraction: Some(done as f32 / total as f32), can_cancel: !job.cancelled() };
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

/// The name always ends in `.pdf` (html adds it to the file name box).
fn with_pdf(path: PathBuf) -> PathBuf {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        return path;
    }
    let mut text = path.into_os_string();
    text.push(".pdf");
    PathBuf::from(text)
}

/// File size for the status line.
fn size(bytes: usize) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else {
        format!("{:.0} KB", (b / KB).max(1.0))
    }
}
