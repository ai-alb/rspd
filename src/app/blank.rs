//! Select blank pages: starts the scan (`crate::blank`), shows its box, selects what was found (html `selBlank`,
//! 631-673). Child of `app.rs`, which keeps the state.

use std::sync::Arc;

use eframe::egui;

use super::App;
use crate::blank::{Found, Scan};
use crate::model::edit;
use crate::ui::busy::{self, Busy};

impl App {
    /// `Select blank pages` in the Select menu.
    pub(super) fn start_scan(&mut self, ctx: &egui::Context) {
        if !self.can_export() {
            return;
        }
        let pages = self.items.iter().map(|item| item.page.clone()).collect();
        let again = ctx.clone();
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || again.request_repaint());
        self.scan = Some(Scan::start(pages, repaint));
    }

    /// Once a frame: takes the result when the scan is done.
    pub(super) fn poll_scan(&mut self) {
        let Some(found) = self.scan.as_ref().and_then(Scan::poll) else { return };
        self.scan = None;
        self.finish_scan(&found);
    }

    /// `Select duplicate pages` in the Select menu: the pages as they are shown (own turn included).
    pub(super) fn start_dupes(&mut self, ctx: &egui::Context) {
        if !self.can_export() {
            return;
        }
        let items = self.items.iter().map(|item| (item.page.clone(), item.rot)).collect();
        let again = ctx.clone();
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || again.request_repaint());
        self.scan = Some(Scan::start_dupes(items, repaint));
    }

    /// The hits become the selection (the old selection goes), the first one is shown.
    fn finish_scan(&mut self, found: &Found) {
        edit::select_none(&mut self.items);
        for &i in &found.hits {
            if let Some(item) = self.items.get_mut(i) {
                item.sel = true;
            }
        }
        let first = found.hits.first().copied();
        self.anchor = first;
        self.reveal = first;
        let n = found.hits.len();
        let mut text = if let Some(groups) = found.groups {
            let (s, g) = (if n == 1 { "" } else { "s" }, if groups == 1 { "" } else { "s" });
            if n > 0 {
                format!("{}Selected {n} duplicate page{s} in {groups} group{g}. The first page of each group stays. Look through them, then press Delete (Undo brings them back).", if found.stopped { "Stopped. " } else { "" })
            } else if found.stopped {
                "Stopped before finding any duplicate pages.".to_owned()
            } else {
                "No duplicate pages found.".to_owned()
            }
        } else if n > 0 {
            let s = if n == 1 { "" } else { "s" };
            format!("{}Selected {n} blank-looking page{s}. Look through them, then press Delete (Undo brings them back).", if found.stopped { "Stopped. " } else { "" })
        } else if found.stopped {
            "Stopped before finding any blank pages.".to_owned()
        } else {
            "No blank pages found.".to_owned()
        };
        if found.skipped > 0 && !found.stopped {
            let k = found.skipped;
            if found.groups.is_some() {
                text.push_str(&format!(" {k} page{} not checked (empty or blank pages are skipped).", if k == 1 { "" } else { "s" }));
            } else {
                text.push_str(&format!(" {k} page{} not checked (photos are skipped).", if k == 1 { "" } else { "s" }));
            }
        }
        self.say(text, false);
    }

    /// The locked window with its box while the scan runs.
    pub(super) fn scan_overlay(&mut self, ctx: &egui::Context) {
        let Some(scan) = &self.scan else { return };
        let (done, total) = (scan.done(), scan.total.max(1));
        let detail = if scan.cancelled() { "Stopping\u{2026}".to_owned() } else { format!("{done} of {total} pages") };
        let box_ = Busy {
            title: if scan.dupes { "Looking for duplicate pages" } else { "Looking for blank pages" },
            detail: &detail,
            fraction: Some(done as f32 / total as f32),
            can_cancel: !scan.cancelled(),
            cancel_tip: if scan.dupes { "Stop and select the duplicate pages found so far (Esc)" } else { "Stop and select the blank pages found so far (Esc)" },
        };
        if busy::show(ctx, &box_) {
            scan.cancel();
        }
    }
}
