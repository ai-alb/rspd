//! Straighten pages and trim pages: starts the finder (`crate::straighten`), shows its box, then turns the pages it found a
//! tilt on, or crops the pictures it found content on. Child of `app.rs`, which keeps the state.

use std::sync::Arc;

use eframe::egui;

use super::App;
use crate::model::edit;
use crate::straighten::{Mode, Outcome, Run};
use crate::ui::busy::{self, Busy};

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

/// ` Not sure about page 3, 5 (`why`): left as they are.` for the pages the finder could not judge, `""` when there are none.
fn unsure_note(unsure: &[usize], why: &str) -> String {
    if unsure.is_empty() {
        return String::new();
    }
    let shown: Vec<String> = unsure.iter().take(8).map(|i| (i + 1).to_string()).collect();
    let more = if unsure.len() > 8 { ", \u{2026}" } else { "" };
    format!(" Not sure about page{} {}{more} ({why}): left as they are.", plural(unsure.len()), shown.join(", "))
}

impl App {
    /// `Straighten pages` or `Trim pages` in the Select menu: the selected pictures, or every picture when nothing is
    /// selected. Straighten takes PDF pages too, trim only pictures.
    pub(super) fn start_straighten(&mut self, ctx: &egui::Context, mode: Mode) {
        if !self.can_export() {
            return;
        }
        let any = self.items.iter().any(|item| item.sel);
        let pages: Vec<_> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| (item.sel || !any) && if mode == Mode::Trim { item.page.full_size().is_some() } else { item.page.can_straighten() })
            .map(|(i, item)| (i, item.page.clone()))
            .collect();
        if pages.is_empty() {
            self.say(if mode == Mode::Trim { "There is no picture to trim." } else { "There is no page to straighten." }, true);
            return;
        }
        let again = ctx.clone();
        let repaint: Arc<dyn Fn() + Send + Sync> = Arc::new(move || again.request_repaint());
        self.straighten = Some(Run::start(pages, mode, repaint));
    }

    /// Once a frame: takes the result when the finder is done.
    pub(super) fn poll_straighten(&mut self) {
        let Some((mode, out)) = self.straighten.as_ref().and_then(|run| run.poll().map(|out| (run.mode, out))) else { return };
        self.straighten = None;
        match mode {
            Mode::Straighten => self.finish_straighten(&out),
            Mode::Trim => self.finish_trim(&out),
        }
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
        let mut text = String::new();
        if out.stopped {
            text.push_str("Stopped. ");
        }
        text.push_str(&format!("Straightened {turned} page{}.", plural(turned)));
        if out.straight > 0 {
            text.push_str(&format!(" {} already straight.", out.straight));
        }
        text.push_str(&unsure_note(&out.unsure, "no clear lines of text"));
        self.say(text, false);
    }

    /// The pictures with content get a crop (a new page each): one undo step for all.
    fn finish_trim(&mut self, out: &Outcome) {
        let mut trimmed = 0;
        // the page must still be the one that was looked at, and without a crop
        let changes: Vec<_> = out.crops.iter().copied().filter(|&(i, id, _)| self.items.get(i).is_some_and(|item| item.page.id == id && item.page.crop.is_none())).collect();
        if !changes.is_empty() {
            self.history.record(&self.items);
            for &(i, _, crop) in &changes {
                if edit::set_crop(&mut self.items, i, Some(crop), &mut self.next_page_id) {
                    trimmed += 1;
                }
            }
        }
        let mut text = String::new();
        if out.stopped {
            text.push_str("Stopped. ");
        }
        text.push_str(&format!("Trimmed {trimmed} page{}.", plural(trimmed)));
        if out.straight > 0 {
            text.push_str(&format!(" {} already fill{} the picture.", out.straight, if out.straight == 1 { "s" } else { "" }));
        }
        if out.skipped > 0 {
            text.push_str(&format!(" {} already cropped: left as {}.", out.skipped, if out.skipped == 1 { "it is" } else { "they are" }));
        }
        text.push_str(&unsure_note(&out.unsure, "no clear content"));
        self.say(text, false);
    }

    /// The locked window with its box while the finder runs.
    pub(super) fn straighten_overlay(&mut self, ctx: &egui::Context) {
        let Some(run) = &self.straighten else { return };
        let (done, total) = (run.done(), run.total.max(1));
        let detail = if run.cancelled() { "Stopping\u{2026}".to_owned() } else { format!("{done} of {total} pages") };
        let (title, cancel_tip) = match run.mode {
            Mode::Straighten => ("Straightening pages", "Stop and keep the pages straightened so far (Esc)"),
            Mode::Trim => ("Trimming pages", "Stop and keep the pages trimmed so far (Esc)"),
        };
        let box_ = Busy { title, detail: &detail, fraction: Some(done as f32 / total as f32), can_cancel: !run.cancelled(), cancel_tip };
        if busy::show(ctx, &box_) {
            run.cancel();
        }
    }
}
