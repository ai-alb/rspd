//! The window state and what happens on each frame.
//! State and the frame loop; keys and actions are in `app/actions.rs`, the export code in `app/export.rs`.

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

mod actions;
mod badges;
mod blank;
mod estimate;
mod export;
mod expopts;
mod images;
mod leave;
mod imgest;
mod preview;

pub struct App {
    items: Vec<Item>,
    next_page_id: u64,
    /// The OCR button's run: in the background, shown in the top bar.
    ocr_job: Option<crate::export::job::Job>,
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
    /// Measured picture sizes, kept while `img_est` is off (an export runs, PDF is chosen).
    img_calib: Option<crate::export::imgest::Calib>,
    /// Closing the window with pages loaded asks first.
    leave: leave::Leave,
    /// The blank page finder is running.
    scan: Option<crate::blank::Scan>,
    /// Remembered options, and what `settings.txt` holds now.
    prefs: Prefs,
    saved: Prefs,
    /// Card the preview shows, and the textures and Save image of it.
    preview: Option<usize>,
    pv_thumbs: Thumbs,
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
            ocr_job: None,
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
            img_calib: None,
            leave: leave::Leave::default(),
            scan: None,
            saved: prefs.clone(),
            prefs,
            preview: None,
            pv_thumbs: Thumbs::with_workers(&cc.egui_ctx, 1),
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
        } else if self.export.is_some() || self.split.is_some() || self.scan.is_some() {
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

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.thumbs.begin_frame();
        self.pv_thumbs.begin_frame();
        self.poll_export(&ctx);
        self.poll_scan();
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
        if !ctx.egui_wants_keyboard_input() && !self.help_ui.listening() && self.password.is_none() && self.split.is_none() && !self.xopts && self.scan.is_none() && self.preview.is_none() && ui.input(|i| keys::hit(i, self.keys.get(Act::Help)) || i.key_pressed(egui::Key::F1)) {
            self.help = !self.help;
        }
        let bar = Bar {
            pages: self.items.len(),
            selected: edit::selected(&self.items),
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
            can_clear: !self.adder.busy(),
            can_export: self.can_export(),
            ocr: self.ocr_job.as_ref().map(|j| toolbar::Reading { done: j.done(), total: j.total.max(1), stopping: j.cancelled(), time: j.began.elapsed(), backend: crate::export::ocr::backend() }),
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
