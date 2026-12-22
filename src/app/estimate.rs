//! The size shown in the dock (html `updEst`, 1090-1266): the PDF for all pages and for the selected pages.
//! A list or selection change starts a new run 0.3 s later on a thread; a newer change stops the older run.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui;

use super::App;
use crate::export::estimate;
use crate::export::pdf::Mode;
use crate::model::edit;
use crate::model::page::{Item, Page};
use crate::ui::grid::fmt_size;

const WAIT: Duration = Duration::from_millis(300);

/// Above this many bytes of source files no figure is made: the run copies the whole output in memory (R34).
const MAX_SOURCE_BYTES: u64 = 512 << 20;

/// What a run sends: the signature it was made for, that of the pages alone, the size of all pages, of the selected ones.
type Answer = (u64, u64, Option<u64>, Option<u64>);

pub struct Estimate {
    /// Signature of the list now, and when it last changed.
    key: u64,
    changed: Instant,
    /// A run for `key` has been started (or there is nothing to run).
    started: bool,
    cancel: Option<Arc<AtomicBool>>,
    rx: Option<Receiver<Answer>>,
    all: Option<u64>,
    /// The pages (no selection) `all` was made for: a selection change keeps it (R103).
    all_for: u64,
    sel: Option<u64>,
}

impl Default for Estimate {
    fn default() -> Self {
        Self { key: 0, changed: Instant::now(), started: true, cancel: None, rx: None, all: None, all_for: 0, sel: None }
    }
}

/// The part of the signature that decides the size of all pages: the same without the selection.
fn pages_signature(items: &[Item], jpeg: bool, quality: u8) -> u64 {
    let mut h = DefaultHasher::new();
    jpeg.hash(&mut h);
    if jpeg {
        quality.hash(&mut h);
    }
    items.len().hash(&mut h);
    for item in items {
        item.page.id.hash(&mut h);
    }
    h.finish()
}

/// Page order, selection and the picture mode of the PDF options decide the size; the turn does not.
fn signature(items: &[Item], jpeg: bool, quality: u8) -> u64 {
    let mut h = DefaultHasher::new();
    jpeg.hash(&mut h);
    if jpeg {
        quality.hash(&mut h);
    }
    items.len().hash(&mut h);
    for item in items {
        item.page.id.hash(&mut h);
        item.sel.hash(&mut h);
    }
    h.finish()
}

impl App {
    /// An export or a split starts: a run in flight stops and starts again after it (R49).
    pub(super) fn stop_estimate(&mut self) {
        let e = &mut self.est;
        if let Some(cancel) = e.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
            e.started = false;
            e.changed = Instant::now();
        }
    }

    /// Once a frame: takes a finished run, notices a change, starts a run when the list has been still for 0.3 s.
    pub(super) fn update_estimate(&mut self, ctx: &egui::Context) {
        let o = self.pdf_options();
        let (jpeg, quality) = (o.mode == Mode::Jpeg, o.quality);
        let sig = signature(&self.items, jpeg, quality);
        let e = &mut self.est;
        if let Some(rx) = &e.rx {
            while let Ok((key, pages, all, sel)) = rx.try_recv() {
                if key == e.key {
                    e.all = all;
                    e.all_for = pages;
                    e.sel = sel;
                }
            }
        }
        if sig != e.key {
            e.key = sig;
            e.changed = Instant::now();
            e.started = false;
            if let Some(cancel) = e.cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        if self.items.is_empty() {
            e.all = None;
            e.sel = None;
            e.started = true;
            return;
        }
        if e.started {
            return;
        }
        let waited = e.changed.elapsed();
        if waited < WAIT {
            ctx.request_repaint_after(WAIT - waited);
            return;
        }
        // no run beside an export or a split: both copy the pages in memory (R49)
        if self.export.is_some() || self.split.is_some() {
            ctx.request_repaint_after(WAIT);
            return;
        }
        e.started = true;
        let (mut seen, mut total) = (HashSet::new(), 0_u64);
        for item in &self.items {
            if let Some(source) = item.page.source() {
                if seen.insert(source.id) {
                    total += source.bytes;
                }
            }
        }
        if total > MAX_SOURCE_BYTES {
            e.all = None;
            e.sel = None;
            return;
        }
        let all: Vec<(Arc<Page>, u16)> = self.items.iter().map(|item| (item.page.clone(), item.rot)).collect();
        let sel: Vec<(Arc<Page>, u16)> = self.items.iter().filter(|item| item.sel).map(|item| (item.page.clone(), item.rot)).collect();
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let (key, again, stop) = (e.key, ctx.clone(), cancel.clone());
        e.cancel = Some(cancel);
        e.rx = Some(rx);
        let pages = pages_signature(&self.items, jpeg, quality);
        let known = e.all.filter(|_| e.all_for == pages);
        std::thread::spawn(move || {
            let stopped = || stop.load(Ordering::Relaxed);
            let a = known.or_else(|| estimate::pdf_bytes(&all, jpeg, quality, &stopped));
            let s = if sel.is_empty() || stopped() { None } else { estimate::pdf_bytes(&sel, jpeg, quality, &stopped) };
            if !stopped() {
                let _ = tx.send((key, pages, a, s));
                again.request_repaint();
            }
        });
    }

    /// The size pills of the dock: all pages, selected pages. Empty while there is no figure yet. A picture format has
    /// its figures from `imgest.rs`, the PDF from the run above.
    pub(super) fn estimate_parts(&self) -> (String, String) {
        if self.prefs.bar_images {
            let Some((all, sel)) = self.image_totals() else { return (String::new(), String::new()) };
            let sel = sel.map_or_else(String::new, |size| format!("Selected \u{2248} {}", fmt_size(size)));
            return (format!("All \u{2248} {}", fmt_size(all)), sel);
        }
        let Some(all) = self.est.all else { return (String::new(), String::new()) };
        let sel = match (self.est.sel, edit::selected(&self.items) > 0) {
            (Some(size), true) => format!("Selected \u{2248} {}", fmt_size(size)),
            _ => String::new(),
        };
        // the dry run copies the pictures as they are: say so when the export will make them smaller (R102)
        let o = self.pdf_options();
        let before = if o.shrink.is_some() || o.target > 0 { " before shrink" } else { "" };
        (format!("All \u{2248} {}{before}", fmt_size(all)), sel)
    }
}
