//! What keys, the toolbar and the cards do to the page list and the selection. Child of `app.rs`.

use super::*;

impl App {
    pub(super) fn undo(&mut self) {
        if let Some(list) = self.history.undo(&self.items) {
            self.items = list;
            self.anchor = None;
            self.say("Undone.", false);
        }
    }

    pub(super) fn redo(&mut self) {
        if let Some(list) = self.history.redo(&self.items) {
            self.items = list;
            self.anchor = None;
            self.say("Redone.", false);
        }
    }

    /// Keyboard and wheel (html `keydown`, 674-690 and 946-955): Ctrl+Z, Ctrl+Y / Ctrl+Shift+Z, Ctrl+A, Esc,
    /// Delete / Backspace, R / Shift+R, D, arrows, Space / Enter, Alt+arrows, Ctrl+wheel for the thumbnail size.
    /// Not while a text box has the keys (password, page box) or the password box is open.
    pub(super) fn keys(&mut self, ui: &egui::Ui, ctx: &egui::Context) {
        use egui::Key;
        // the open preview zooms on the same Ctrl+wheel / pinch: the grid size stays (R46)
        let zoom_step = if self.preview.is_some() { 1.0 } else { ui.input(|i| i.zoom_delta()) };
        if zoom_step > 1.0 {
            self.zoom = (self.zoom + 10.0).min(grid::ZOOM_MAX);
        } else if zoom_step < 1.0 {
            self.zoom = (self.zoom - 10.0).max(grid::ZOOM_MIN);
        }
        // an open menu has the keys too (its Esc closes it, html: Esc clears the selection only with no menu open)
        if ctx.egui_wants_keyboard_input() || self.password.is_some() || self.help || self.export.is_some() || self.split.is_some() || self.xopts || self.scan.is_some() || self.preview.is_some() || self.leave == leave::Leave::Asking || egui::Popup::is_any_open(ctx) {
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
    pub(super) fn step_focus(&mut self, step: i64, alt: bool) {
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
            // the strip goes with the page
            if self.mouse.strip.is_some() {
                self.mouse.follow = self.items.get(to).map(|it| (it.page.id, None));
            }
        }
        self.focus = Some(to);
        self.reveal = Some(to);
    }

    pub(super) fn rotate_selected(&mut self, quarters: u16) {
        if edit::selected(&self.items) == 0 {
            return;
        }
        self.history.record(&self.items);
        edit::rotate_selected(&mut self.items, quarters);
        self.say("Rotated selected pages.", false);
    }

    pub(super) fn duplicate_selected(&mut self) {
        if edit::selected(&self.items) == 0 {
            return;
        }
        self.history.record(&self.items);
        edit::duplicate_selected(&mut self.items, &mut self.next_page_id);
        self.anchor = None;
        self.say("Duplicated selected pages.", false);
    }

    pub(super) fn delete_selected(&mut self) {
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
    pub(super) fn select_range(&mut self) {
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
    pub(super) fn bar_action(&mut self, a: BarAction, ctx: &egui::Context) {
        if a.export_selected {
            self.start_selected(ctx);
            return;
        }
        if a.ocr {
            self.start_ocr(ctx);
            return;
        }
        if a.ocr_stop {
            if let Some(job) = &self.ocr_job {
                job.cancel();
            }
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
    pub(super) fn apply(&mut self, action: Action) {
        let len = self.items.len();
        match action {
            Action::Click { index, ctrl, shift } => {
                edit::click(&mut self.items, index, ctrl, shift, &mut self.anchor);
                self.focus = Some(index);
                self.ring = false;
            }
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
    pub(super) fn drop_cards(&mut self, from: usize, to: usize) {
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

    pub(super) fn move_page(&mut self, from: usize, to: usize) {
        self.history.record(&self.items);
        edit::move_to(&mut self.items, from, to);
        self.anchor = None;
        let text = format!("Page {} moved to position {} of {}.", from + 1, to + 1, self.items.len());
        self.say(text, false);
    }
}
