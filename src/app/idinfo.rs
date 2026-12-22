//! Looks at the files on its own thread and shows what was found (`ui/idinfo.rs`).

use std::sync::mpsc::{channel, Receiver};
use std::thread;

use eframe::egui;

use super::App;
use crate::export::inspect::{self, Row};

pub struct IdInfo {
    rx: Receiver<Vec<Row>>,
    rows: Option<Vec<Row>>,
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
        self.idinfo = Some(IdInfo { rx, rows: None });
    }

    /// Once a frame: the window, if open.
    pub(super) fn show_idinfo(&mut self, ctx: &egui::Context) {
        let Some(info) = &mut self.idinfo else { return };
        if info.rows.is_none() {
            info.rows = info.rx.try_recv().ok();
        }
        if crate::ui::idinfo::show(ctx, info.rows.as_deref()) {
            self.idinfo = None;
        }
    }
}
