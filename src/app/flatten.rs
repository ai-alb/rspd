//! Picture mode of the crop tool on a PDF page (I12): the page is drawn to a picture (PNG in memory), the card becomes that
//! picture with the chosen rectangle as its crop. Text is lost, the pixels outside the rectangle are gone: a real erase.
//! The drawing runs on a thread; the card is found again by its page id when it is done. Child of `app.rs`.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::SystemTime;

use eframe::egui;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};

use super::images::stem;
use super::App;
use crate::export::imgs::Dpi;
use crate::io::open;
use crate::model::crop::Crop;
use crate::model::keep::Keep;
use crate::model::page::{pages_of, Page};
use crate::model::source::Source;

/// Sharpness when the Export settings hold no number of dots (`Full size`, `Auto`).
const DEFAULT_DPI: u32 = 200;

/// What the thread made: the picture as a source, and the rectangle to keep of it in its pixels.
pub(super) struct Made {
    source: Source,
    crop: Option<Crop>,
}

/// A picture being made for the card whose page has id `page_id`.
pub(super) struct Flatten {
    page_id: u64,
    rx: Receiver<Result<Made, String>>,
}

/// The dots a square inch gets: the number of the Export settings, else `DEFAULT_DPI`; never under 72 or over 600.
fn dpi_of(dpi: Dpi) -> u32 {
    match dpi {
        Dpi::At(n) => n.clamp(72, 600),
        _ => DEFAULT_DPI,
    }
}

/// Draws the whole page (no own turn, straightening in) and cuts `keep` out of the picture.
fn make(page: &Page, keep: Option<Keep>, dpi: u32, name: String) -> Result<Made, String> {
    let whole = page.kept(0, None).ok_or_else(|| "this page has text edits: take them off first.".to_owned())?;
    let img = crate::export::render::make_rgb(&whole, 0, dpi)?;
    let (w, h) = (img.width(), img.height());
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(img.as_raw(), w, h, ExtendedColorType::Rgb8).map_err(|_| "the picture could not be saved in memory.".to_owned())?;
    drop(img);
    let crop = keep.map(|k| {
        let (x, y, cw, ch) = k.px(w, h);
        Crop { x, y, w: cw, h: ch }
    });
    let mut no_password = |_: &str, _: bool| None;
    let source = open::from_bytes(png, name, PathBuf::new(), Some(SystemTime::now()), crate::io::add::next_source_id(), &mut no_password)?;
    Ok(Made { source, crop })
}

impl App {
    /// The crop tool was applied in Picture mode on card `i`: draws the page on a thread, `keep` = the part to keep (`None` =
    /// the whole page).
    pub(super) fn start_flatten(&mut self, ctx: &egui::Context, i: usize, keep: Option<Keep>) {
        if self.flatten.is_some() {
            self.say("A page is still being drawn as a picture: wait for it.", true);
            return;
        }
        let Some(item) = self.items.get(i) else { return };
        if item.page.edits.is_some() || item.page.pdf_page_no().is_none() {
            return;
        }
        let page = item.page.clone();
        let name = format!("{} page {}.png", page.source().map_or("Page", |s| stem(&s.name)), page.page_no());
        let dpi = dpi_of(self.prefs.dpi);
        let (tx, rx) = channel();
        let again = ctx.clone();
        self.say(format!("Drawing page {} as a picture ({dpi} dpi)...", i + 1), false);
        let page_id = page.id;
        thread::spawn(move || {
            let made = crate::guard::run(|| make(&page, keep, dpi, name)).unwrap_or_else(|_| Err("internal error.".to_owned()));
            let _ = tx.send(made);
            again.request_repaint();
        });
        self.flatten = Some(Flatten { page_id, rx });
    }

    /// Once a frame: when the picture is ready the card gets it. One undo step.
    pub(super) fn poll_flatten(&mut self) {
        let Some(run) = &self.flatten else { return };
        let made = match run.rx.try_recv() {
            Ok(made) => made,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("the work stopped without an answer.".to_owned()),
        };
        let page_id = run.page_id;
        self.flatten = None;
        let made = match made {
            Ok(made) => made,
            Err(reason) => {
                self.say(format!("The page could not be drawn as a picture: {reason}"), true);
                return;
            }
        };
        let Some(i) = self.items.iter().position(|item| item.page.id == page_id) else {
            self.say("The page was moved or removed while the picture was made: nothing changed.", true);
            return;
        };
        let source = Arc::new(made.source);
        let Some(base) = pages_of(&source, &mut self.next_page_id).pop().map(|item| item.page) else {
            self.say("The picture has no page.", true);
            return;
        };
        let page = match made.crop {
            Some(crop) => {
                let id = self.next_page_id;
                self.next_page_id += 1;
                base.cropped(id, Some(crop)).map(Arc::new)
            }
            None => Some(base),
        };
        let Some(page) = page else {
            self.say("The picture could not be cropped.", true);
            return;
        };
        self.history.record(&self.items);
        let text = match page.crop {
            Some(c) => format!("Page {} is now a picture of {} \u{d7} {} px. Its text is gone, and so is everything outside the rectangle.", i + 1, c.w, c.h),
            None => format!("Page {} is now a picture. Its text is gone.", i + 1),
        };
        self.items[i].page = page;
        self.say(text, false);
    }
}
