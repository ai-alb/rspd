//! Looks at the files on its own thread and shows what was found (`ui/idinfo.rs`).

use std::sync::mpsc::{channel, Receiver};
use std::thread;

use eframe::egui;

use super::App;
use crate::export::inspect::{self, Row};
use crate::ui::idinfo::{self, Act};

pub struct IdInfo {
    rx: Receiver<Vec<Row>>,
    rows: Option<Vec<Row>>,
    ticks: u8,
}

impl App {
    pub(super) fn open_idinfo(&mut self, ctx: &egui::Context) {
        let pages: Vec<_> = self.items.iter().map(|it| it.page.clone()).collect();
        let (tx, rx) = channel();
        let again = ctx.clone();
        thread::spawn(move || {
            let _ = tx.send(inspect::scan(&pages));
            again.request_repaint();
        });
        self.idinfo = Some(IdInfo { rx, rows: None, ticks: self.remove });
    }

    /// Once a frame: the window, if open.
    pub(super) fn show_idinfo(&mut self, ctx: &egui::Context) {
        let Some(info) = &mut self.idinfo else { return };
        if info.rows.is_none() {
            info.rows = info.rx.try_recv().ok();
        }
        match idinfo::show(ctx, info.rows.as_deref(), &mut info.ticks, self.remove) {
            Act::None => {}
            Act::Close => self.idinfo = None,
            Act::Remove(kinds) => {
                self.remove = kinds;
                self.idinfo = None;
                self.say(if kinds == 0 { "PDF exports keep all info again." } else { "PDF exports now leave out the chosen info, until you clear the list." }, false);
            }
        }
    }
}
