//! Straighten pages: starts the finder (`crate::straighten`), shows its box, turns the pages it found a tilt on.
//! Child of `app.rs`, which keeps the state.

use std::sync::Arc;

use eframe::egui;

use super::App;
use crate::model::edit;
use crate::straighten::{Outcome, Run};
use crate::ui::busy::{self, Busy};

impl App {
    /// `Straighten pages` in the Select menu: the selected pictures, or every picture when nothing is selected.
    pub(super) fn start_straighten(&mut self, ctx: &egui::Context) {
        if !self.can_export() {
            return;
        }
        let any = self.items.iter().any(|item| item.sel);
        let pages: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| (item.sel || !any) && item.page.full_size().is_some())
            .map(|(i, item)| (i, item.page.clone()))
            .collect();
        if pages.is_empty() {
            self.say("There is no picture to straighten. Only pictures (not PDF pages) can be straightened.", true);
            return;
        }
        let again = ctx.clone();
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || again.request_repaint());
        self.straighten = Some(Run::start(pages, repaint));
    }

    /// Once a frame: takes the result when the finder is done.
    pub(super) fn poll_straighten(&mut self) {
        let Some(out) = self.straighten.as_ref().and_then(Run::poll) else { return };
        self.straighten = None;
        self.finish_straighten(&out);
    }

    /// The pages with a tilt get a new page each: one undo step for all.
    fn finish_straighten(&mut self, out: &Outcome) {
        let mut turned = 0;
        // a page that has the angle already is not a change (no empty undo step)
        let changes: Vec<(usize, i16)> = out.turns.iter().copied().filter(|&(i, skew)| self.items.get(i).is_some_and(|item| item.page.skew != skew)).collect();
        if !changes.is_empty() {
            self.history.record(&self.items);
            for &(i, skew) in &changes {
                if edit::set_skew(&mut self.items, i, skew, &mut self.next_page_id) && skew != 0 {
                    turned += 1;
                }
            }
        }
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        let mut text = String::new();
        if out.stopped {
            text.push_str("Stopped. ");
        }
        text.push_str(&format!("Straightened {turned} page{}.", plural(turned)));
        if out.straight > 0 {
            text.push_str(&format!(" {} already straight.", out.straight));
        }
        if !out.unsure.is_empty() {
            let shown: Vec<String> = out.unsure.iter().take(8).map(|i| (i + 1).to_string()).collect();
            let more = if out.unsure.len() > 8 { ", \u{2026}" } else { "" };
            text.push_str(&format!(" Not sure about page{} {}{more} (no clear lines of text): left as they are.", plural(out.unsure.len()), shown.join(", ")));
        }
        self.say(text, false);
    }

    /// The locked window with its box while the finder runs.
    pub(super) fn straighten_overlay(&mut self, ctx: &egui::Context) {
        let Some(run) = &self.straighten else { return };
        let (done, total) = (run.done(), run.total.max(1));
        let detail = if run.cancelled() { "Stopping\u{2026}".to_owned() } else { format!("{done} of {total} pages") };
        let box_ = Busy {
            title: "Straightening pages",
            detail: &detail,
            fraction: Some(done as f32 / total as f32),
            can_cancel: !run.cancelled(),
            cancel_tip: "Stop and keep the pages straightened so far (Esc)",
        };
        if busy::show(ctx, &box_) {
            run.cancel();
        }
    }
}
