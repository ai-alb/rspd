//! The page preview: which page is open, its zoom, and Save image (html `showPv` / `savePvImage`, 849-882).
//! Child of `app.rs`; the window is `ui/preview.rs`.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::thread;

use eframe::egui;

use super::export::size;
use super::images::stem;
use super::App;
use crate::export::imgs::{self, Format};
use crate::export::names;
use crate::export::render::{self, Settings};
use crate::keys::{self, Act};
use crate::model::crop::Crop;
use crate::model::edit;
use crate::model::keep::Keep;
use crate::ui::preview::{self, Answer, PvView};
use crate::ui::pvpages;

/// A Save image in progress: the answer (`None` = the Save window was closed) and the page number for the message.
pub struct PvSave {
    rx: Receiver<Result<Option<usize>, String>>,
    page_no: usize,
}

impl App {
    /// The preview button of card `i`.
    pub(super) fn open_preview(&mut self, i: usize) {
        if self.adder.busy() {
            // pages land in the list when the adder is done and shift the index the preview holds (R45)
            self.say("Wait until the files being added are done, then open the preview again.", true);
        } else if i < self.items.len() && self.export.is_none() && self.split.is_none() && self.scan.is_none() {
            self.preview = Some(i);
            self.pv_view = PvView::default();
        }
    }

    fn close_preview(&mut self) {
        self.preview = None;
        self.pv_view = PvView::default();
        // the big texture is not needed any more
        self.pv_thumbs.clear();
        self.pg_thumbs.clear();
    }

    /// Once a frame: the window, if open.
    pub(super) fn show_preview(&mut self, ctx: &egui::Context) {
        let Some(i) = self.preview else { return };
        // Ctrl+Z / Ctrl+Y first: the frame then shows the list as it is after the step
        let i = match self.history_key(ctx) {
            Some(back) => {
                self.preview_history(back);
                ctx.request_repaint();
                let Some(now) = self.preview else { return };
                now
            }
            None => i,
        };
        let len = self.items.len();
        if i >= len {
            self.close_preview();
            return;
        }
        let steps = (self.history.can_undo(), self.history.can_redo());
        match preview::show(ctx, &mut self.pv_thumbs, &mut self.pg_thumbs, &self.items, i, self.pv_save.is_some(), steps, &mut self.prefs.autohide, &mut self.pv_view) {
            Answer::Waiting => {}
            Answer::Close => self.close_preview(),
            Answer::Step(d) => {
                let to = i as i64 + d;
                if to >= 0 && (to as usize) < len {
                    self.preview = Some(to as usize);
                    self.pv_view = PvView::default();
                }
            }
            Answer::Save => self.save_preview(ctx, i),
            Answer::Crop(crop) => self.apply_crop(i, crop),
            Answer::Keep(keep) => self.apply_keep(i, keep),
            Answer::Flatten(keep) => self.start_flatten(ctx, i, keep),
            Answer::Split(first, second) => self.apply_split(i, first, second),
            Answer::SplitKeep(first, second) => self.apply_split_keep(i, first, second),
            Answer::Straighten(skew) => self.apply_straighten(i, skew),
            Answer::Text(edits) => self.apply_text(i, edits),
            Answer::Marks(marks) => self.apply_marks(i, marks),
            Answer::History(back) => {
                self.preview_history(back);
                ctx.request_repaint();
            }
            Answer::Pages(act) => {
                self.preview_pages(i, act);
                ctx.request_repaint();
            }
        }
    }

    /// Something asked for in the pages panel while card `open` is shown. One undo step each, as in the main window. The
    /// preview stays on the same page; a new blank page is opened; when the open page is deleted the next one takes its place.
    fn preview_pages(&mut self, open: usize, act: pvpages::Act) {
        let Some(shown) = self.items.get(open).map(|it| (it.page.id, it.rot)) else { return };
        let len = self.items.len();
        let mut go = None;
        match act {
            pvpages::Act::Open(to) => go = Some(to),
            pvpages::Act::Move(from, to) if from < len && to < len && from != to => self.move_page(from, to),
            pvpages::Act::Rotate(at, quarters) if at < len => {
                self.history.record(&self.items);
                edit::rotate(&mut self.items[at], quarters);
            }
            pvpages::Act::Delete(at) if at < len => {
                self.history.record(&self.items);
                edit::remove(&mut self.items, at);
                self.say(format!("Deleted page {}. Ctrl+Z brings it back.", at + 1), false);
            }
            pvpages::Act::AddBlank => {
                self.history.record(&self.items);
                edit::insert_blank(&mut self.items, open + 1, &mut self.next_page_id);
                go = Some(open + 1);
            }
            _ => return,
        }
        if self.items.is_empty() {
            self.close_preview();
            return;
        }
        // card numbers may have changed
        self.anchor = None;
        self.focus = None;
        let to = go.or_else(|| self.items.iter().position(|it| it.page.id == shown.0)).unwrap_or(open).min(self.items.len() - 1);
        self.preview = Some(to);
        if (self.items[to].page.id, self.items[to].rot) != shown {
            self.pv_view = PvView::default();
        }
    }

    /// Ctrl+Z (`Some(true)`), Ctrl+Y or Ctrl+Shift+Z (`Some(false)`) in the preview. Not while a tool is open (the text tool
    /// has its own history), a menu is open or a field has the keys.
    fn history_key(&self, ctx: &egui::Context) -> Option<bool> {
        let v = &self.pv_view;
        if v.crop.is_some() || v.split.is_some() || v.straighten.is_some() || v.text.is_some() || ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx) {
            return None;
        }
        ctx.input(|i| {
            let m = i.modifiers;
            if !m.command {
                None
            } else if !m.shift && keys::hit(i, self.keys.get(Act::Undo)) {
                Some(true)
            } else if (m.shift && i.key_pressed(egui::Key::Z)) || keys::hit(i, self.keys.get(Act::Redo)) {
                Some(false)
            } else {
                None
            }
        })
    }

    /// Undo (`back`) or redo with the preview open: the same steps as in the main window. The preview goes to the first card
    /// that changed, so the change is seen.
    fn preview_history(&mut self, back: bool) {
        let Some(i) = self.preview else { return };
        let before: Vec<(u64, u16)> = self.items.iter().map(|it| (it.page.id, it.rot)).collect();
        if back {
            self.undo();
        } else {
            self.redo();
        }
        let first = self.items.iter().zip(&before).position(|(it, b)| (it.page.id, it.rot) != *b);
        let Some(at) = first.or_else(|| (self.items.len() != before.len()).then(|| self.items.len().min(before.len()))) else { return };
        if self.items.is_empty() {
            self.close_preview();
            return;
        }
        let to = at.min(self.items.len() - 1);
        self.preview = Some(to);
        if to != i {
            self.pv_view = PvView::default();
        } else {
            // the page is another one now: read its words again, keep the zoom
            self.pv_view.select = None;
            self.pv_view.mark = None;
        }
    }

    /// The crop tool was applied on card `i` (I12): the card gets a new page with the pixels outside the crop cut away.
    /// One undo step. `None` takes the crop off (the whole picture again).
    fn apply_crop(&mut self, i: usize, crop: Option<Crop>) {
        let Some(item) = self.items.get(i) else { return };
        if item.page.crop == crop || item.page.full_size().is_none() {
            return;
        }
        self.history.record(&self.items);
        if edit::set_crop(&mut self.items, i, crop, &mut self.next_page_id) {
            let text = match crop {
                Some(c) => format!("Cropped page {} to {} \u{d7} {} px.", i + 1, c.w, c.h),
                None => format!("Page {} shows the whole picture again.", i + 1),
            };
            self.say(text, false);
        }
    }

    /// The crop tool was applied on a PDF page (I12, hide mode): the card gets a new page that shows only `keep`. The rest stays
    /// in the file, the message says so. One undo step. `None` shows the whole page again.
    fn apply_keep(&mut self, i: usize, keep: Option<Keep>) {
        let Some(item) = self.items.get(i) else { return };
        if item.page.keep == keep || item.page.edits.is_some() {
            return;
        }
        self.history.record(&self.items);
        if edit::set_keep(&mut self.items, i, keep, &mut self.next_page_id) {
            let text = match keep {
                Some(k) if k.remove => format!("Cropped page {} to {} \u{d7} {} pt. The rest is deleted from the file when you export.", i + 1, k.w.round(), k.h.round()),
                Some(k) => format!("Cropped page {} to {} \u{d7} {} pt. Cropped area is still in the file: it is only hidden.", i + 1, k.w.round(), k.h.round()),
                None => format!("Page {} shows the whole page again.", i + 1),
            };
            self.say(text, true);
        }
    }

    /// The straighten tool was applied on card `i`: the card gets a new page turned by `skew` hundredths of a degree
    /// (0 = not turned). One undo step.
    fn apply_straighten(&mut self, i: usize, skew: i16) {
        let Some(item) = self.items.get(i) else { return };
        if item.page.skew == skew || !item.page.can_straighten() {
            return;
        }
        self.history.record(&self.items);
        if edit::set_skew(&mut self.items, i, skew, &mut self.next_page_id) {
            let text = if skew == 0 { format!("Page {} is not straightened any more.", i + 1) } else { format!("Straightened page {} by {:.2}\u{b0}.", i + 1, f32::from(skew.abs()) / 100.0) };
            self.say(text, false);
        }
    }

    /// The text tool was applied on card `i`: the card gets a new page with the text boxes moved or deleted (`None` = the page
    /// as it is). One undo step.
    fn apply_text(&mut self, i: usize, edits: Option<std::sync::Arc<crate::textedit::TextEdits>>) {
        let Some(item) = self.items.get(i) else { return };
        if item.page.edits == edits {
            return;
        }
        self.history.record(&self.items);
        if edit::set_edits(&mut self.items, i, edits, &mut self.next_page_id) {
            self.say(format!("Changed the text of page {}.", i + 1), false);
        }
    }

    /// Marks were added or taken away on card `i` (v9.79): the card gets a new page with them. One undo step.
    fn apply_marks(&mut self, i: usize, marks: Option<crate::model::mark::Marks>) {
        let Some(item) = self.items.get(i) else { return };
        if item.page.marks == marks {
            return;
        }
        self.history.record(&self.items);
        if edit::set_marks(&mut self.items, i, marks, &mut self.next_page_id) {
            let n = self.items[i].page.marks.as_ref().map_or(0, |m| m.len());
            let text = if n == 0 { format!("Page {} has no marks.", i + 1) } else { format!("Page {} has {} mark{}. They are saved in the PDF when you export.", i + 1, n, if n == 1 { "" } else { "s" }) };
            self.say(text, false);
        }
    }

    /// The split tool was applied on card `i` (I12): the card becomes two cards, the parts of its picture, the earlier
    /// page first. One undo step.
    fn apply_split(&mut self, i: usize, first: Crop, second: Crop) {
        let Some(item) = self.items.get(i) else { return };
        if item.page.full_size().is_none() {
            return;
        }
        self.history.record(&self.items);
        if edit::split_in_two(&mut self.items, i, first, second, &mut self.next_page_id) {
            self.say(format!("Split page {} into two.", i + 1), false);
        }
    }

    /// The split tool was applied on a PDF page, card `i` (I12): the card becomes two cards, each showing one part of the page,
    /// the earlier page first. One undo step. In hide mode the message says the other half is still in the file.
    fn apply_split_keep(&mut self, i: usize, first: Keep, second: Keep) {
        let Some(item) = self.items.get(i) else { return };
        if item.page.edits.is_some() {
            return;
        }
        self.history.record(&self.items);
        if edit::split_keep(&mut self.items, i, first, second, &mut self.next_page_id) {
            let text = if first.remove {
                format!("Split page {} into two. The other half is deleted from each page when you export.", i + 1)
            } else {
                format!("Split page {} into two. Cropped area is still in the file: each page only hides the other half.", i + 1)
            };
            self.say(text, true);
        }
    }

    /// The page as an image: format and sharpness as remembered by the Export settings popover (html: the format
    /// box; PDF and Originals give PNG), name from the pattern, Save window starting in the source folder.
    fn save_preview(&mut self, ctx: &egui::Context, i: usize) {
        if self.pv_save.is_some() {
            return;
        }
        let item = &self.items[i];
        let (page, own) = (item.page.clone(), item.rot);
        let format = if self.prefs.format == Format::Originals { Format::Png } else { self.prefs.format };
        let settings = Settings { format, dpi: self.prefs.dpi, quality: self.prefs.quality.round().clamp(1.0, 100.0) as u8 };
        let ext = render::ext_of(&page, own, format);
        let base = names::file_name(&self.fname);
        let src = page.source().map_or("", |s| stem(&s.name)).to_owned();
        let file = imgs::image_name(&self.prefs.pattern, &base, i, self.items.len().max(2), &src, page.page_no(), ext);
        let dir = page.source().and_then(|s| s.path.parent().map(PathBuf::from));
        let (tx, rx) = channel();
        let again = ctx.clone();
        thread::spawn(move || {
            let mut dialog = rfd::FileDialog::new().set_title("Save image").add_filter(ext, &[ext]).set_file_name(file);
            if let Some(dir) = dir {
                dialog = dialog.set_directory(dir);
            }
            let result = match dialog.save_file() {
                None => Ok(None),
                Some(path) => render::make(&page, own, &settings).and_then(|made| {
                    // R47: a temporary file next to it, then the name: a failed write keeps the earlier file
                    let mut tmp = path.clone().into_os_string();
                    tmp.push(".rspdf-tmp");
                    let tmp = PathBuf::from(tmp);
                    let put = std::fs::write(&tmp, &made.bytes).and_then(|()| std::fs::rename(&tmp, &path));
                    if let Err(e) = put {
                        let _ = std::fs::remove_file(&tmp);
                        return Err(format!("Could not write {}: {e}", path.display()));
                    }
                    Ok(Some(made.bytes.len()))
                }),
            };
            let _ = tx.send(result);
            again.request_repaint();
        });
        self.pv_save = Some(PvSave { rx, page_no: i + 1 });
        self.say("Rendering page\u{2026}", false);
    }

    /// Once a frame: the end of a Save image.
    pub(super) fn poll_pv_save(&mut self) {
        let (got, n) = match &self.pv_save {
            Some(s) => (s.rx.try_recv(), s.page_no),
            None => return,
        };
        match got {
            Err(TryRecvError::Empty) => {}
            Ok(Ok(Some(bytes))) => {
                self.pv_save = None;
                self.say(format!("Saved page {n} as an image ({}).", size(bytes)), false);
            }
            Ok(Ok(None)) | Err(TryRecvError::Disconnected) => {
                self.pv_save = None;
                self.say("", false);
            }
            Ok(Err(e)) => {
                self.pv_save = None;
                self.say(format!("Error: {e}"), true);
            }
        }
    }
}
