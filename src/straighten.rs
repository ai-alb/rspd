//! Straighten pages (deskew) and trim pages: finds the skew of picture pages (`io::skew`), or the box around their content
//! (`io::trim`), on its own thread. It only finds angles and boxes; changing the pages is the caller's job (nothing is
//! changed here).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};
use hayro_syntax::Pdf;
use image::{DynamicImage, RgbaImage};

use crate::io::skew::{self, Skew};
use crate::model::crop::Crop;
use crate::model::keep::Keep;
use crate::model::page::{Page, PageSrc};
use crate::model::source::SourceKind;
use crate::thumbs::DecodeSlot;

/// The finder looks at a grid of about 440 pixels on the long side, so a picture shrunk to this gives the same answer.
const LOOK_SIDE: u32 = 1800;

/// What a run looks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// The tilt of each page.
    Straighten,
    /// The box around the content of each picture.
    Trim,
}

/// What a run found. Positions are in the list that was given.
pub struct Outcome {
    /// Straighten: pages to set to this angle (hundredths of a degree, clockwise); 0 takes an old angle off a page that is straight.
    pub turns: Vec<(usize, i16)>,
    /// Trim: pages to crop, as (position, page id, crop). The id lets the caller check that the page is still there.
    pub crops: Vec<(usize, u64, Crop)>,
    /// Pages that are straight already (trim: content fills the picture already).
    pub straight: usize,
    /// Trim: pages left alone because they have a crop already.
    pub skipped: usize,
    /// Pages with no clear text lines (trim: no clear content), or that could not be read: left as they are.
    pub unsure: Vec<usize>,
    /// Stopped by the person; the pages before that were checked.
    pub stopped: bool,
}

impl Outcome {
    fn empty(stopped: bool) -> Self {
        Self { turns: Vec::new(), crops: Vec::new(), straight: 0, skipped: 0, unsure: Vec::new(), stopped }
    }
}

/// What trimming one picture comes to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trimmed {
    /// Keep this part.
    Crop(Crop),
    /// The content fills the picture: nothing to cut.
    Whole,
    /// No clear content, too little of it, or the picture could not be read.
    Unsure,
}

/// A box smaller than this share of a side is a page number or a speck, not the page: left alone.
const MIN_SHARE: f32 = 0.1;

/// The crop for a content box `[x0, y0, x1, y1]` (fractions) of a picture of `w` x `h` pixels.
pub(crate) fn crop_for(b: [f32; 4], w: u32, h: u32) -> Trimmed {
    if !b.iter().all(|v| v.is_finite()) || b[2] - b[0] < MIN_SHARE || b[3] - b[1] < MIN_SHARE {
        return Trimmed::Unsure;
    }
    match Crop::new(b[0] * w as f32, b[1] * h as f32, b[2] * w as f32, b[3] * h as f32, w, h) {
        Some(crop) => Trimmed::Crop(crop),
        None => Trimmed::Whole,
    }
}

/// The trim of one picture page (the crop tool's Auto trim, applied at once).
pub(crate) fn trim(page: &Page) -> Trimmed {
    let Some((w, h)) = page.full_size() else { return Trimmed::Unsure };
    look_content(page).map_or(Trimmed::Unsure, |b| crop_for(b, w, h))
}

/// A running search on its own thread.
pub struct Run {
    rx: Receiver<Outcome>,
    done: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    pub total: usize,
    pub mode: Mode,
}

impl Run {
    /// Starts looking at `pages` (position, page) in order, one at a time (a big picture is large in memory).
    /// `repaint` is called after every page and at the end.
    pub fn start(pages: Vec<(usize, Arc<Page>)>, mode: Mode, repaint: Arc<dyn Fn() + Send + Sync>) -> Run {
        let total = pages.len();
        let (tx, rx) = channel();
        let done = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (done_w, cancel_w) = (done.clone(), cancel.clone());
        thread::spawn(move || {
            let mut out = Outcome::empty(false);
            for (pos, page) in &pages {
                if cancel_w.load(Ordering::Relaxed) {
                    out.stopped = true;
                    break;
                }
                match mode {
                    Mode::Straighten => {
                        let verdict = crate::guard::run(|| look(page)).ok().flatten().unwrap_or(Skew::Unsure);
                        match verdict {
                            Skew::Turn(angle) => out.turns.push((*pos, centi(angle))),
                            Skew::Straight => {
                                out.straight += 1;
                                if page.skew != 0 {
                                    out.turns.push((*pos, 0));
                                }
                            }
                            Skew::Unsure => out.unsure.push(*pos),
                        }
                    }
                    // a rectangle the person set is never replaced
                    Mode::Trim if page.crop.is_some() => out.skipped += 1,
                    Mode::Trim => match crate::guard::run(|| trim(page)).unwrap_or(Trimmed::Unsure) {
                        Trimmed::Crop(crop) => out.crops.push((*pos, page.id, crop)),
                        Trimmed::Whole => out.straight += 1,
                        Trimmed::Unsure => out.unsure.push(*pos),
                    },
                }
                done_w.fetch_add(1, Ordering::Relaxed);
                repaint();
            }
            let _ = tx.send(out);
            repaint();
        });
        Run { rx, done, cancel, total, mode }
    }

    pub fn done(&self) -> usize {
        self.done.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// The result once the thread is done. A thread that died gives an empty, stopped result.
    pub fn poll(&self) -> Option<Outcome> {
        match self.rx.try_recv() {
            Ok(out) => Some(out),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Outcome::empty(true)),
        }
    }
}

/// An angle in degrees as hundredths of a degree, inside the range a person can set.
pub fn centi(angle: f32) -> i16 {
    (angle.clamp(-skew::MAX_MANUAL, skew::MAX_MANUAL) * 100.0).round() as i16
}

/// The skew of a page, measured on the picture as it is shown (EXIF turn applied) without any angle it has now.
/// `None` for a blank page or one that cannot be read.
pub(crate) fn look(page: &Page) -> Option<Skew> {
    if let PageSrc::Pdf { source, index } = &page.src {
        let SourceKind::Pdf { pdf, .. } = &source.kind else { return None };
        return Some(skew::detect(&render_look(pdf, *index)?));
    }
    Some(skew::detect(&look_picture(page)?))
}

/// The box around the content of a picture page (auto trim for the crop tool) as fractions `[x0, y0, x1, y1]` of the picture
/// as it is shown: EXIF turn and the straightening angle of the page applied, the crop not. `None` for a page that is not a
/// picture, cannot be read, or has no clear content.
pub(crate) fn look_content(page: &Page) -> Option<[f32; 4]> {
    let mut img = look_picture(page)?;
    if page.skew != 0 {
        img = skew::rotate(img, page.skew_deg());
    }
    crate::io::trim::content_box(&img)
}

/// Where a two-page scan folds, for the split tool: a fraction (0 to 1) of the kept part of the page (the crop of a picture or
/// the kept part of a PDF page, else the whole), along its width for a `vertical` line, else its height. EXIF turn and the
/// straightening angle applied; a PDF page is drawn first. `None` for a page that cannot be read (a blank page, a PDF page
/// with text edits) or has no clear fold.
pub(crate) fn look_gutter(page: &Page, vertical: bool) -> Option<f32> {
    // the look copy, the kept part and the whole page, the last two in the unit the page size is measured in
    let (mut img, region, fw, fh) = if let PageSrc::Pdf { source, index } = &page.src {
        let SourceKind::Pdf { pdf, .. } = &source.kind else { return None };
        if page.edits.is_some() {
            return None;
        }
        let (fw, fh) = page.whole_size();
        let k = page.keep.unwrap_or_else(|| Keep::whole(fw, fh));
        (render_look(pdf, *index)?, [k.x, k.y, k.w, k.h], fw, fh)
    } else {
        let (fw, fh) = page.full_size()?;
        let r = page.region()?;
        (look_picture(page)?, [r.x as f32, r.y as f32, r.w as f32, r.h as f32], fw as f32, fh as f32)
    };
    if page.skew != 0 {
        img = skew::rotate(img, page.skew_deg());
    }
    // the look copy is smaller: the kept part in its pixels
    let (sx, sy) = (img.width() as f32 / fw.max(1.0), img.height() as f32 / fh.max(1.0));
    let x = (region[0] * sx).round() as u32;
    let y = (region[1] * sy).round() as u32;
    let w = ((region[2] * sx).round() as u32).min(img.width().saturating_sub(x));
    let h = ((region[3] * sy).round() as u32).min(img.height().saturating_sub(y));
    if w == 0 || h == 0 {
        return None;
    }
    crate::io::trim::gutter(&img.crop_imm(x, y, w, h), vertical)
}

/// A picture page shrunk to about `LOOK_SIDE` pixels on the long side, EXIF turn applied, no angle or crop.
fn look_picture(page: &Page) -> Option<DynamicImage> {
    let PageSrc::Image { source } = &page.src else { return None };
    let SourceKind::Image { data, info } = &source.kind else { return None };
    let _slot = DecodeSlot::take(u64::from(info.w) * u64::from(info.h) * if info.kind == crate::io::imghead::ImgKind::Avif { 13 } else { 9 });
    let img = crate::io::decode::load(data).ok()?;
    let mut img = crate::io::orient::apply(img, info.orient);
    let (w, h) = (img.width(), img.height());
    let long = w.max(h);
    if long > LOOK_SIDE {
        let k = f64::from(LOOK_SIDE) / f64::from(long);
        img = img.thumbnail(((f64::from(w) * k).round() as u32).max(1), ((f64::from(h) * k).round() as u32).max(1));
    }
    Some(img)
}

/// A PDF page on white, about `LOOK_SIDE` pixels on the long side (never a larger scale than 1 pixel a point doubled).
fn render_look(pdf: &Pdf, index: usize) -> Option<DynamicImage> {
    let pages = pdf.pages();
    let page = pages.get(index)?;
    let (w, h) = page.render_dimensions();
    // also false for NaN
    if !(w >= 1.0 && h >= 1.0) {
        return None;
    }
    let scale = (LOOK_SIDE as f32 / w.max(h)).min(4.0);
    let cache = RenderCache::new();
    let pixmap = render(
        page,
        &cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE },
    );
    let (pw, ph) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    if pw == 0 || ph == 0 {
        return None;
    }
    RgbaImage::from_raw(pw, ph, pixmap.data_as_u8_slice().to_vec()).map(DynamicImage::ImageRgba8)
}

#[cfg(test)]
mod tests {
    use super::{centi, crop_for, Trimmed};
    use crate::model::crop::Crop;

    #[test]
    fn centi_rounds_and_clamps() {
        assert_eq!(centi(1.234), 123);
        assert_eq!(centi(-1.236), -124);
        assert_eq!(centi(40.0), 1500);
        assert_eq!(centi(-40.0), -1500);
    }

    #[test]
    fn trim_box_becomes_a_crop() {
        assert_eq!(crop_for([0.1, 0.2, 0.9, 0.8], 1000, 500), Trimmed::Crop(Crop { x: 100, y: 100, w: 800, h: 300 }));
    }

    #[test]
    fn trim_whole_picture_is_nothing_to_cut() {
        assert_eq!(crop_for([0.0, 0.0, 1.0, 1.0], 1000, 500), Trimmed::Whole);
    }

    #[test]
    fn trim_small_or_odd_box_is_unsure() {
        // a page number only: under a tenth of the width
        assert_eq!(crop_for([0.45, 0.9, 0.5, 0.95], 1000, 500), Trimmed::Unsure);
        assert_eq!(crop_for([0.1, 0.1, 0.9, 0.15], 1000, 500), Trimmed::Unsure);
        assert_eq!(crop_for([f32::NAN, 0.0, 1.0, 1.0], 1000, 500), Trimmed::Unsure);
    }
}
