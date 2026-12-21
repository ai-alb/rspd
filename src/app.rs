//! The window state and what happens on each frame.
//! Over 500 lines on purpose: state, keys and the frame loop belong together; the export code is in `app/export.rs`.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::sync::Arc;

use eframe::egui;

use crate::io::add::{Adder, Event};
use crate::keys::{self, Act, KeyMap};
use crate::model::edit;
use crate::model::history::History;
use crate::model::page::{pages_of, Item};
use crate::model::source::Source;
use crate::ui::shell::{self, Dock, PasswordAnswer, PasswordAsk, Pick, Status};
use crate::ui::split::SplitAsk;
use crate::settings::{self, Prefs};
use crate::thumbs::Thumbs;
use crate::ui::drag::Mouse;
use crate::ui::grid::{self, Action, Nav};
use crate::ui::help;
use crate::ui::theme;
use crate::ui::toolbar::{self, Bar, BarAction, RangeBox};

mod badges;
mod blank;
mod estimate;
mod export;
mod expopts;
mod flatten;
mod images;
mod leave;
mod straighten;
mod imgest;
mod preview;

pub struct App {
    items: Vec<Item>,
    next_page_id: u64,
    adder: Adder,
    thumbs: Thumbs,
    history: History,
    /// The card clicked last, start of a Shift+click range.
    anchor: Option<usize>,
    /// The card the arrow keys work from, and whether its focus ring shows (html `:focus-visible`).
    focus: Option<usize>,
    ring: bool,
    /// Scroll this card into view on the next frame.
    reveal: Option<usize>,
    /// Cards per row at the last frame, for the Up and Down keys.
    cols: usize,
    /// The page box of the Select menu.
    range: RangeBox,
    /// Thumbnail card width (html zoom slider).
    zoom: f32,
    /// Files read by the add that is running; their pages go into the list when it is done.
    incoming: Vec<Arc<Source>>,
    status: Status,
    /// A password being asked for, and where the answer goes.
    password: Option<(PasswordAsk, Sender<Option<String>>)>,
    /// The help window is open.
    help: bool,
    help_ui: help::HelpState,
    /// Shortcut keys, and what `keys.txt` holds now.
    keys: KeyMap,
    keys_saved: KeyMap,
    /// Card drag and marquee in progress.
    mouse: Mouse,
    /// Create PDF in progress (Save window or worker); the window is locked meanwhile.
    export: Option<export::Export>,
    /// The Split window is open.
    split: Option<SplitAsk>,
    /// The Export settings popover is open.
    xopts: bool,
    /// Download of the text files (models, runtime) in progress, started from the popover.
    text_fetch: Option<crate::export::ocr_fetch::Fetch>,
    /// Why the last download failed (shown in the popover until the next try).
    text_err: Option<String>,
    /// Where the dock drew the `Export settings` button (the popover opens above it).
    settings_at: egui::Rect,
    /// The whole bottom bar (clicks in it keep the settings popover open).
    dock_at: egui::Rect,
    /// The file name box of the bottom bar.
    fname: String,
    /// Page facts and Measure of the Export settings popover (picture modes).
    img_est: Option<imgest::ImgEst>,
    /// Closing the window with pages loaded asks first.
    leave: leave::Leave,
    /// The blank page finder is running.
    scan: Option<crate::blank::Scan>,
    /// The straighten finder is running.
    straighten: Option<crate::straighten::Run>,
    /// A PDF page is being drawn as a picture (crop tool, Picture mode).
    flatten: Option<flatten::Flatten>,
    /// Remembered options, and what `settings.txt` holds now.
    prefs: Prefs,
    saved: Prefs,
    /// Card the preview shows, and the textures and Save image of it.
    preview: Option<usize>,
    pv_thumbs: Thumbs,
    /// The small pages of the preview's pages panel (its own queue: the grid and the big page keep theirs).
    pg_thumbs: Thumbs,
    /// Zoom and pan of the page in the preview.
    pv_view: crate::ui::preview::PvView,
    pv_save: Option<preview::PvSave>,
    /// The size figure of the dock.
    est: estimate::Estimate,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);
        let prefs = settings::load();
        let keys = keys::load();
        Self {
            items: Vec::new(),
            next_page_id: 1,
            adder: Adder::new(),
            thumbs: Thumbs::new(&cc.egui_ctx),
            history: History::default(),
            anchor: None,
            focus: None,
            ring: false,
            reveal: None,
            cols: 1,
            range: RangeBox::default(),
            zoom: prefs.zoom,
            incoming: Vec::new(),
            status: Status::default(),
            password: None,
            help: false,
            help_ui: help::HelpState::default(),
            keys_saved: keys.clone(),
            keys,
            mouse: Mouse::default(),
            export: None,
            split: None,
            xopts: false,
            text_fetch: None,
            text_err: None,
            settings_at: egui::Rect::NOTHING,
            dock_at: egui::Rect::NOTHING,
            fname: "combined".to_owned(),
            img_est: None,
            leave: leave::Leave::default(),
            scan: None,
            straighten: None,
            flatten: None,
            saved: prefs.clone(),
            prefs,
            preview: None,
            pv_thumbs: Thumbs::with_workers(&cc.egui_ctx, 1),
            pg_thumbs: Thumbs::with_workers(&cc.egui_ctx, 1),
            pv_view: crate::ui::preview::PvView::default(),
            pv_save: None,
            est: estimate::Estimate::default(),
        }
    }

    /// Writes `settings.txt` when an option changed. A slider drag changes the zoom every frame: wait for the button.
    fn sync_prefs(&mut self, ctx: &egui::Context) {
        self.prefs.zoom = self.zoom;
        if self.keys != self.keys_saved {
            self.keys_saved = self.keys.clone();
            if let Err(e) = keys::save(&self.keys) {
                self.say(format!("Could not save the keys: {e}"), true);
            }
        }
        if self.prefs == self.saved || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        self.saved = self.prefs.clone();
        if let Err(e) = settings::save(&self.prefs) {
            self.say(format!("Could not save the settings: {e}"), true);
        }
    }

    /// Whether files may be added now. If not, the status line says why (`again` = the word that ends the line).
    fn can_add(&mut self, again: &str) -> bool {
        if self.preview.is_some() {
            self.say(format!("Close the preview, then {again} again."), true);
        } else if self.export.is_some() || self.split.is_some() || self.scan.is_some() || self.straighten.is_some() {
            self.say(format!("Wait until the PDF is saved, then {again} again."), true);
        } else if self.adder.busy() {
            self.say(format!("Wait until the files being added are done, then {again} again."), true);
        } else {
            return true;
        }
        false
    }

    /// Ctrl+C / Ctrl+Insert / Ctrl+X: shortcuts are off (main.rs), so the widgets get their copy and cut from here.
    fn copy_cut(&self, ctx: &egui::Context) {
        ctx.input_mut(|i| {
            let m = i.modifiers;
            if !m.command || m.shift || m.alt {
                return;
            }
            if i.key_pressed(egui::Key::C) || i.key_pressed(egui::Key::Insert) {
                i.events.push(egui::Event::Copy);
            } else if i.key_pressed(egui::Key::X) {
                i.events.push(egui::Event::Cut);
            }
        });
    }

    /// What was copied this frame goes to the Windows clipboard (egui has no clipboard of its own here).
    fn to_clipboard(&mut self, ctx: &egui::Context) {
        let text = ctx.output(|o| {
            o.commands.iter().rev().find_map(|c| match c {
                egui::OutputCommand::CopyText(t) => Some(t.clone()),
                _ => None,
            })
        });
        if let Some(t) = text {
            if arboard::Clipboard::new().and_then(|mut b| b.set_text(t)).is_err() {
                self.say("The text could not be copied to the clipboard.", true);
            }
        }
    }

    /// Ctrl+V (also Shift+Insert, as egui-winit does): in a text box it pastes text; else it adds the copied files or picture (html `paste`).
    fn paste(&mut self, ui: &egui::Ui, ctx: &egui::Context) {
        let pressed = ui.input(|i| {
            let m = i.modifiers;
            (m.command && !m.shift && !m.alt && i.key_pressed(egui::Key::V)) || (m.shift && !m.command && !m.alt && i.key_pressed(egui::Key::Insert))
        });
        if !pressed {
            return;
        }
        if ctx.egui_wants_keyboard_input() {
            // shortcuts are off (main.rs), so the text box gets its text from here
            let text = arboard::Clipboard::new().and_then(|mut b| b.get_text()).unwrap_or_default().replace("\r\n", "\n");
            if !text.is_empty() {
                ctx.input_mut(|i| i.events.push(egui::Event::Paste(text)));
            }
        } else if self.can_add("paste") {
            self.adder.paste(ctx);
        }
    }

    /// `Reset keys and settings` of the Help window: keys, thumbnail size and every remembered option (written by `sync_prefs`).
    fn reset_all(&mut self) {
        self.prefs = Prefs::default();
        self.zoom = self.prefs.zoom;
        self.keys.reset_all();
        crate::ui::texteditor::style::forget();
        self.say("Keys and settings are back to the defaults.", false);
    }

    fn say(&mut self, text: impl Into<String>, bad: bool) {
        self.status = Status { text: text.into(), bad };
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Working(text) => self.say(text, false),
            Event::Source(source) => self.incoming.push(source),
            Event::Stopped(text) => self.say(text, true),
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
            theme::want_scripts(&source.name);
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

    /// Keyboard and wheel (html `keydown`, 674-690 and 946-955): Ctrl+Z, Ctrl+Y / Ctrl+Shift+Z, Ctrl+A, Esc,
    /// Delete / Backspace, R / Shift+R, D, arrows, Space / Enter, Alt+arrows, Ctrl+wheel for the thumbnail size.
    /// Not while a text box has the keys (password, page box) or the password box is open.
    fn keys(&mut self, ui: &egui::Ui, ctx: &egui::Context) {
        use egui::Key;
        // the open preview zooms on the same Ctrl+wheel / pinch: the grid size stays (R46)
        let zoom_step = if self.preview.is_some() { 1.0 } else { ui.input(|i| i.zoom_delta()) };
        if zoom_step > 1.0 {
            self.zoom = (self.zoom + 10.0).min(grid::ZOOM_MAX);
        } else if zoom_step < 1.0 {
            self.zoom = (self.zoom - 10.0).max(grid::ZOOM_MIN);
        }
        // an open menu has the keys too (its Esc closes it, html: Esc clears the selection only with no menu open)
        if ctx.egui_wants_keyboard_input() || self.password.is_some() || self.help || self.export.is_some() || self.split.is_some() || self.xopts || self.scan.is_some() || self.straighten.is_some() || self.preview.is_some() || self.leave == leave::Leave::Asking || egui::Popup::is_any_open(ctx) {
            return;
        }
        let k = ui.input(|i| {
            let m = i.modifiers;
            let cmd = m.command;
            let plain = !cmd && !m.alt;
            let p = |key| i.key_pressed(key);
            let h = |act: Act| keys::hit(i, self.keys.get(act));
            Pressed {
                undo: cmd && !m.shift && h(Act::Undo),
                redo: cmd && ((m.shift && p(Key::Z)) || h(Act::Redo)),
                all: cmd && h(Act::All),
                export: cmd && !m.shift && h(Act::Export),
                esc: p(Key::Escape),
                delete: h(Act::Delete) || p(Key::Backspace),
                rotate: (plain && h(Act::Rotate)).then_some(m.shift),
                duplicate: plain && h(Act::Duplicate),
                select: h(Act::Select) || p(Key::Enter),
                alt: m.alt,
                step: if h(Act::Left) {
                    -1
                } else if h(Act::Right) {
                    1
                } else if h(Act::Up) {
                    -(self.cols as i64)
                } else if h(Act::Down) {
                    self.cols as i64
                } else {
                    0
                },
            }
        });
        let selected = edit::selected(&self.items) > 0;
        if k.undo {
            self.undo();
        } else if k.redo {
            self.redo();
        } else if k.export {
            self.start_export(ctx);
        } else if k.all {
            edit::select_all(&mut self.items);
        } else if k.delete && selected {
            self.delete_selected();
        } else if let (Some(left), true) = (k.rotate, selected) {
            self.rotate_selected(if left { 3 } else { 1 });
        } else if k.duplicate && selected {
            self.duplicate_selected();
        } else if k.esc && self.mouse.drag.is_some() {
            self.mouse.drag = None; // Esc cancels a drag, as in the browser
        } else if k.esc {
            edit::select_none(&mut self.items);
        } else if k.step != 0 {
            self.step_focus(k.step, k.alt);
        } else if k.select {
            if let Some(i) = self.focus.filter(|&i| i < self.items.len()) {
                self.items[i].sel = !self.items[i].sel;
                self.anchor = Some(i);
            }
        }
    }

    /// Arrow keys: focus moves by `step` cards (a row for Up and Down). With Alt and Left or Right the
    /// page moves instead and the focus goes with it (html: `Alt+arrows move the page`).
    fn step_focus(&mut self, step: i64, alt: bool) {
        let len = self.items.len() as i64;
        if len == 0 {
            return;
        }
        self.ring = true;
        let Some(from) = self.focus.filter(|&i| (i as i64) < len) else {
            // nothing focused yet: the first press only focuses (the last clicked card, else the first)
            let at = self.anchor.filter(|&i| (i as i64) < len).unwrap_or(0);
            self.focus = Some(at);
            self.reveal = Some(at);
            return;
        };
        let to = from as i64 + step;
        if to < 0 || to >= len {
            return;
        }
        let to = to as usize;
        if alt && step.abs() == 1 {
            self.move_page(from, to);
        }
        self.focus = Some(to);
        self.reveal = Some(to);
    }

    fn rotate_selected(&mut self, quarters: u16) {
        if edit::selected(&self.items) == 0 {
            return;
        }
        self.history.record(&self.items);
        edit::rotate_selected(&mut self.items, quarters);
        self.say("Rotated selected pages.", false);
    }

    fn duplicate_selected(&mut self) {
        if edit::selected(&self.items) == 0 {
            return;
        }
        self.history.record(&self.items);
        edit::duplicate_selected(&mut self.items, &mut self.next_page_id);
        self.anchor = None;
        self.say("Duplicated selected pages.", false);
    }

    fn delete_selected(&mut self) {
        let n = edit::selected(&self.items);
        if n == 0 {
            return;
        }
        self.history.record(&self.items);
        edit::delete_selected(&mut self.items);
        self.anchor = None;
        let s = if n == 1 { "" } else { "s" };
        self.say(format!("Removed {n} page{s}."), false);
    }

    /// Select by the numbers typed in the Select menu (html `doRange`).
    fn select_range(&mut self) {
        let text = self.range.text.trim().to_owned();
        let len = self.items.len();
        if text.is_empty() || len == 0 {
            return;
        }
        match edit::parse_ranges(&text, len) {
            None => {
                self.range.bad = true;
                self.say(format!("Type page numbers like 3-7, 10 (this list has pages 1 to {len})."), true);
            }
            Some(at) => {
                self.range.bad = false;
                let first = edit::select_at(&mut self.items, &at);
                self.anchor = first;
                self.reveal = first;
                let s = if at.len() == 1 { "" } else { "s" };
                self.say(format!("Selected {} page{s}.", at.len()), false);
            }
        }
    }

    /// What was pressed in the bar.
    fn bar_action(&mut self, a: BarAction, ctx: &egui::Context) {
        if a.export_selected {
            self.start_selected(ctx);
            return;
        }
        if a.help {
            self.help = !self.help;
        }
        if a.clear {
            self.history.record(&self.items);
            self.items.clear();
            self.anchor = None;
            self.mouse = Mouse::default();
            self.thumbs.clear();
            self.say("Cleared all pages.", false);
            return;
        }
        if a.undo {
            self.undo();
        }
        if a.redo {
            self.redo();
        }
        if a.toggle_all {
            edit::toggle_all(&mut self.items);
        }
        if a.odd {
            edit::select_parity(&mut self.items, true);
        }
        if a.even {
            edit::select_parity(&mut self.items, false);
        }
        if a.range {
            self.select_range();
        }
        if a.scan_blank {
            self.start_scan(ctx);
            return;
        }
        if a.scan_dupes {
            self.start_dupes(ctx);
            return;
        }
        if a.straighten {
            self.start_straighten(ctx, crate::straighten::Mode::Straighten);
            return;
        }
        if a.trim {
            self.start_straighten(ctx, crate::straighten::Mode::Trim);
            return;
        }
        if let Some(how) = a.sort {
            self.history.record(&self.items);
            let part = edit::sort(&mut self.items, how);
            self.anchor = None;
            self.say(edit::sort_message(how, part), false);
        }
        if a.rot_left {
            self.rotate_selected(3);
        }
        if a.rot_right {
            self.rotate_selected(1);
        }
        if a.duplicate {
            self.duplicate_selected();
        }
        if a.delete {
            self.delete_selected();
        }
    }

    /// One change from a card: the undo step is recorded first (html `snap`).
    fn apply(&mut self, action: Action) {
        let len = self.items.len();
        match action {
            Action::Click { index, ctrl, shift } => {
                edit::click(&mut self.items, index, ctrl, shift, &mut self.anchor);
                self.focus = Some(index);
                self.ring = false;
            }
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
            Action::Preview(i) => self.open_preview(i),
            Action::Remove(i) if i < len => {
                self.history.record(&self.items);
                edit::remove(&mut self.items, i);
                self.anchor = None;
            }
            Action::Drop { from, to } => self.drop_cards(from, to),
            Action::Marquee { hit } => {
                if let Some(marquee) = &self.mouse.marquee {
                    edit::marquee_apply(&mut self.items, &marquee.base, &hit);
                }
            }
            Action::Insert(at) => {
                self.history.record(&self.items);
                edit::insert_blank(&mut self.items, at, &mut self.next_page_id);
                self.anchor = None;
                self.say("Blank page added.", false);
            }
            Action::ClearSelection => edit::select_none(&mut self.items),
            _ => {}
        }
    }

    /// A card, or the selected block when the card is one of 2+ selected, was dropped on card `to` (html `ondrop`).
    fn drop_cards(&mut self, from: usize, to: usize) {
        if edit::drop_side(&self.items, from, to).is_none() {
            return;
        }
        self.ring = false;
        if edit::drags_block(&self.items, from) {
            self.history.record(&self.items);
            let moved = edit::move_block(&mut self.items, from, to);
            self.anchor = None;
            self.focus = None;
            self.say(format!("Moved {moved} pages."), false);
        } else {
            self.move_page(from, to);
            self.focus = Some(to);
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
        self.pv_thumbs.begin_frame();
        self.pg_thumbs.begin_frame();
        self.poll_export(&ctx);
        self.poll_scan();
        self.poll_straighten();
        self.poll_flatten();
        self.poll_pv_save();
        theme::sync_fonts(&ctx, &self.fname);
        self.update_estimate(&ctx);
        self.pump_img_est(&ctx);
        self.update_badges(&ctx);
        for event in self.adder.poll() {
            self.handle(event);
        }
        let dropped: Vec<PathBuf> = ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() && self.can_add("drop") {
            self.adder.add_dropped(&ctx, dropped);
        }
        self.paste(ui, &ctx);
        self.copy_cut(&ctx);
        let hovering = ui.input(|i| !i.raw.hovered_files.is_empty());

        self.keys(ui, &ctx);
        if !ctx.egui_wants_keyboard_input() && !self.help_ui.listening() && self.password.is_none() && self.split.is_none() && !self.xopts && self.scan.is_none() && self.straighten.is_none() && self.preview.is_none() && ui.input(|i| keys::hit(i, self.keys.get(Act::Help)) || i.key_pressed(egui::Key::F1)) {
            self.help = !self.help;
        }
        let bar = Bar {
            pages: self.items.len(),
            selected: edit::selected(&self.items),
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
            can_clear: !self.adder.busy(),
            can_export: self.can_export(),
            zoom: &mut self.zoom,
            range: &mut self.range,
        };
        let pressed = toolbar::show(ui, bar);
        self.bar_action(pressed, &ctx);
        let (all, sel) = self.estimate_parts();
        let show = !self.items.is_empty() || !self.status.text.is_empty();
        let can_export = self.can_export();
        let summary = crate::ui::expopts::summary(&self.prefs, &self.fname);
        let args = shell::DockArgs {
            status: &self.status,
            show,
            can_export,
            all,
            sel,
            images: &mut self.prefs.bar_images,
            format: &mut self.prefs.format,
            name: &mut self.fname,
            open: self.xopts,
            settings_at: &mut self.settings_at,
            dock_at: &mut self.dock_at,
            summary: &summary,
        };
        match shell::dock(ui, args) {
            Dock::Create => self.start_export(&ctx),
            Dock::Split => self.open_split(),
            Dock::Images => self.start_images_bar(&ctx),
            Dock::Settings => self.toggle_xopts(),
            Dock::Nothing => {}
        }

        let mut pick = Pick::Nothing;
        let mut act = None;
        let mut cols = self.cols;
        let nav = Nav { focus: self.focus, ring: self.ring, reveal: self.reveal.take() };
        let frame = egui::Frame::new().fill(theme::BG).inner_margin(egui::Margin::symmetric(20, 0));
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.add_space(16.0);
                pick = shell::drop_zone(ui, self.adder.busy());
                ui.add_space(16.0);
                let out = grid::show(ui, &self.items, self.prefs.show_orig, &mut self.thumbs, self.zoom, nav, &mut self.mouse);
                act = out.action;
                cols = out.cols;
            });
        });
        self.cols = cols;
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
        if self.help {
            let out = help::show(&ctx, &mut self.help_ui, &mut self.keys);
            if out.reset {
                self.reset_all();
            }
            if out.close {
                self.help = false;
            }
        } else {
            self.help_ui.clear();
        }
        self.show_split(&ctx);
        self.show_xopts(&ctx);
        self.show_preview(&ctx);
        self.export_overlay(&ctx);
        self.scan_overlay(&ctx);
        self.straighten_overlay(&ctx);
        self.sync_prefs(&ctx);
        self.leave_guard(&ctx);
        if hovering {
            shell::drop_overlay(&ctx);
        }
        self.to_clipboard(&ctx);
    }
}

/// Keys pressed this frame.
struct Pressed {
    undo: bool,
    redo: bool,
    all: bool,
    /// Ctrl+S: Create PDF.
    export: bool,
    esc: bool,
    delete: bool,
    /// R (false) or Shift+R (true) without Ctrl or Alt.
    rotate: Option<bool>,
    duplicate: bool,
    select: bool,
    alt: bool,
    /// Arrow key as a step in the list: -1, 1, or a row up or down.
    step: i64,
}
