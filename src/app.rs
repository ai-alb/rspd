//! The window state and what happens on each frame.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::Arc;

use eframe::egui;

use crate::io::add::{Adder, Event};
use crate::model::page::{pages_of, Item};
use crate::model::source::Source;
use crate::ui::shell::{self, PasswordAnswer, PasswordAsk, Pick, Status};
use crate::thumbs::Thumbs;
use crate::ui::{grid, theme};

pub struct App {
    items: Vec<Item>,
    next_page_id: u64,
    adder: Adder,
    thumbs: Thumbs,
    /// Files read by the add that is running; their pages go into the list when it is done.
    incoming: Vec<Arc<Source>>,
    status: Status,
    /// A password being asked for, and where the answer goes.
    password: Option<(PasswordAsk, Sender<Option<String>>)>,
    /// Html "Show original file type and size on pages" (a setting later).
    show_orig: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);
        Self {
            items: Vec::new(),
            next_page_id: 1,
            adder: Adder::new(),
            thumbs: Thumbs::new(&cc.egui_ctx),
            incoming: Vec::new(),
            status: Status::default(),
            password: None,
            show_orig: true,
        }
    }

    fn say(&mut self, text: impl Into<String>, bad: bool) {
        self.status = Status { text: text.into(), bad };
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Working(text) => self.say(text, false),
            Event::Source(source) => self.incoming.push(source),
            Event::Password { name, wrong, reply } => {
                self.password = Some((PasswordAsk { name, wrong, text: String::new() }, reply));
            }
            Event::Done { problems } => self.finish_add(problems),
        }
    }

    /// New pages land after the last selected page, else at the end (html `add`).
    fn finish_add(&mut self, problems: Vec<String>) {
        let mut new = Vec::new();
        for source in self.incoming.drain(..) {
            new.extend(pages_of(&source, &mut self.next_page_id));
        }
        let last = self.items.iter().rposition(|item| item.sel);
        let at = last.map_or(self.items.len(), |i| i + 1);
        let count = new.len();
        self.items.splice(at..at, new);
        if !problems.is_empty() {
            let text = format!("{} file(s) skipped. {}", problems.len(), problems.join("  "));
            self.say(text, true);
        } else if last.is_some() && count > 0 {
            let s = if count == 1 { "" } else { "s" };
            self.say(format!("Added {count} page{s} after page {at}."), false);
        } else {
            self.say("", false);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.thumbs.begin_frame();
        for event in self.adder.poll() {
            self.handle(event);
        }
        let dropped: Vec<PathBuf> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() {
            if self.adder.busy() {
                self.say("Wait until the files being added are done, then drop again.", true);
            } else {
                self.adder.add_dropped(&ctx, dropped);
            }
        }
        let hovering = ui.input(|i| !i.raw.hovered_files.is_empty());

        if shell::header(ui, !self.items.is_empty() && !self.adder.busy()) {
            self.items.clear();
            self.thumbs.clear();
            self.say("Cleared all pages.", false);
        }
        if !self.items.is_empty() {
            shell::count_bar(ui, self.items.len());
        }
        shell::dock(ui, &self.status, !self.items.is_empty() || !self.status.text.is_empty());

        let mut pick = Pick::Nothing;
        let frame = egui::Frame::new().fill(theme::BG).inner_margin(egui::Margin::symmetric(20, 0));
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(if self.items.is_empty() { 0.0 } else { 16.0 });
                pick = shell::drop_zone(ui, !self.items.is_empty(), self.adder.busy());
                ui.add_space(16.0);
                grid::show(ui, &self.items, self.show_orig, &mut self.thumbs);
            });
        });
        match pick {
            Pick::Files => self.adder.pick(&ctx),
            Pick::Folder => self.adder.pick_folder(&ctx),
            Pick::Nothing => {}
        }

        if let Some((ask, reply)) = &mut self.password {
            let answer = match shell::password(&ctx, ask) {
                PasswordAnswer::Waiting => None,
                PasswordAnswer::Given(text) => Some(Some(text)),
                PasswordAnswer::Cancelled => Some(None),
            };
            if let Some(answer) = answer {
                let _ = reply.send(answer);
                self.password = None;
            }
        }
        if hovering {
            shell::drop_overlay(&ctx);
        }
    }
}
