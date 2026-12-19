//! The window state and what happens on each frame.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::Arc;

use eframe::egui;

use crate::io::add::{Adder, Event};
use crate::model::edit;
use crate::model::history::History;
use crate::model::page::{pages_of, Item};
use crate::model::source::Source;
use crate::ui::shell::{self, PasswordAnswer, PasswordAsk, Pick, Status};
use crate::thumbs::Thumbs;
use crate::ui::grid::{self, Action};
use crate::ui::theme;

pub struct App {
    items: Vec<Item>,
    next_page_id: u64,
    adder: Adder,
    thumbs: Thumbs,
    history: History,
    /// The card clicked last, start of a Shift+click range.
    anchor: Option<usize>,
    /// Thumbnail card width (html zoom slider).
    zoom: f32,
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
            history: History::default(),
            anchor: None,
            zoom: grid::ZOOM_DEFAULT,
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
        if count > 0 {
            self.history.record(&self.items);
        }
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

impl App {
    fn undo(&mut self) {
        if let Some(list) = self.history.undo(&self.items) {
            self.items = list;
            self.anchor = None;
            self.say("Undone.", false);
        }
    }

    fn redo(&mut self) {
        if let Some(list) = self.history.redo(&self.items) {
            self.items = list;
            self.anchor = None;
            self.say("Redone.", false);
        }
    }

    /// Keyboard and wheel: Ctrl+Z, Ctrl+Y / Ctrl+Shift+Z, Ctrl+A, Esc, Ctrl+wheel for the thumbnail size.
    /// Not while a text box has the keys (the password box).
    fn keys(&mut self, ui: &egui::Ui, ctx: &egui::Context) {
        let zoom_step = ui.input(|i| i.zoom_delta());
        if zoom_step > 1.0 {
            self.zoom = (self.zoom + 10.0).min(grid::ZOOM_MAX);
        } else if zoom_step < 1.0 {
            self.zoom = (self.zoom - 10.0).max(grid::ZOOM_MIN);
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (undo, redo, all, esc) = ui.input(|i| {
            let cmd = i.modifiers.command;
            let z = i.key_pressed(egui::Key::Z);
            (
                cmd && !i.modifiers.shift && z,
                cmd && ((i.modifiers.shift && z) || i.key_pressed(egui::Key::Y)),
                cmd && i.key_pressed(egui::Key::A),
                i.key_pressed(egui::Key::Escape),
            )
        });
        if undo {
            self.undo();
        } else if redo {
            self.redo();
        } else if all {
            edit::select_all(&mut self.items);
        } else if esc {
            edit::select_none(&mut self.items);
        }
    }

    /// One change from a card: the undo step is recorded first (html `snap`).
    fn apply(&mut self, action: Action) {
        let len = self.items.len();
        match action {
            Action::Click { index, ctrl, shift } => edit::click(&mut self.items, index, ctrl, shift, &mut self.anchor),
            Action::Earlier(i) if i > 0 && i < len => self.move_page(i, i - 1),
            Action::Later(i) if i + 1 < len => self.move_page(i, i + 1),
            Action::Rotate(i, quarters) if i < len => {
                self.history.record(&self.items);
                edit::rotate(&mut self.items[i], quarters);
            }
            Action::Duplicate(i) if i < len => {
                self.history.record(&self.items);
                edit::duplicate(&mut self.items, i, &mut self.next_page_id);
                self.anchor = None;
            }
            Action::Remove(i) if i < len => {
                self.history.record(&self.items);
                edit::remove(&mut self.items, i);
                self.anchor = None;
            }
            _ => {}
        }
    }

    fn move_page(&mut self, from: usize, to: usize) {
        self.history.record(&self.items);
        edit::move_to(&mut self.items, from, to);
        self.anchor = None;
        let text = format!("Page {} moved to position {} of {}.", from + 1, to + 1, self.items.len());
        self.say(text, false);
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

        self.keys(ui, &ctx);
        if shell::header(ui, !self.items.is_empty() && !self.adder.busy()) {
            self.history.record(&self.items);
            self.items.clear();
            self.anchor = None;
            self.thumbs.clear();
            self.say("Cleared all pages.", false);
        }
        if !self.items.is_empty() {
            let bar = shell::count_bar(ui, self.items.len(), self.history.can_undo(), self.history.can_redo(), &mut self.zoom);
            if bar.undo {
                self.undo();
            }
            if bar.redo {
                self.redo();
            }
        }
        shell::dock(ui, &self.status, !self.items.is_empty() || !self.status.text.is_empty());

        let mut pick = Pick::Nothing;
        let mut act = None;
        let frame = egui::Frame::new().fill(theme::BG).inner_margin(egui::Margin::symmetric(20, 0));
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(if self.items.is_empty() { 0.0 } else { 16.0 });
                pick = shell::drop_zone(ui, !self.items.is_empty(), self.adder.busy());
                ui.add_space(16.0);
                act = grid::show(ui, &self.items, self.show_orig, &mut self.thumbs, self.zoom);
            });
        });
        if let Some(action) = act {
            self.apply(action);
        }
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
