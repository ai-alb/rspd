//! The blank page finder (html `inkOf` + `selBlank`, 631-673): renders each PDF page small and counts the dark
//! pixels away from the edges. It only finds pages; selecting them is the caller's job (nothing is deleted).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};

use crate::model::page::{Page, PageSrc};
use crate::model::source::{Source, SourceKind};

/// A page with less dark ink than this share of its area is blank (html `BLANK_INK`).
const BLANK_INK: f64 = 0.0012;
/// The page is rendered to fit this box in pixels (html 160 x 220).
const BOX_W: f32 = 160.0;
const BOX_H: f32 = 220.0;

/// Share of dark pixels in the area inside a 6 % margin of an RGBA picture on white. Dark = darker than the
/// median grey minus 50. A page whose median grey is below 140 counts as full (1.0): a dark page is not blank.
/// An empty area also gives 1.0, so nothing is called blank by mistake.
pub fn ink(rgba: &[u8], w: usize, h: usize) -> f64 {
    let (mx, my) = ((w as f64 * 0.06).round() as usize, (h as f64 * 0.06).round() as usize);
    if w <= 2 * mx || h <= 2 * my || rgba.len() < w * h * 4 {
        return 1.0;
    }
    let mut hist = [0_u32; 256];
    let mut n = 0_u32;
    for y in my..h - my {
        for x in mx..w - mx {
            let i = (y * w + x) * 4;
            let grey = (u32::from(rgba[i]) * 77 + u32::from(rgba[i + 1]) * 150 + u32::from(rgba[i + 2]) * 29) >> 8;
            hist[grey as usize] += 1;
            n += 1;
        }
    }
    let mut half = 0_u32;
    let mut bg = 255_usize;
    for (i, count) in hist.iter().enumerate() {
        half += count;
        if f64::from(half) >= f64::from(n) / 2.0 {
            bg = i;
            break;
        }
    }
    if bg < 140 {
        return 1.0;
    }
    let dark: u32 = hist[..=bg - 50].iter().sum();
    f64::from(dark) / f64::from(n)
}

/// What a scan found. `hits` are positions in the list that was given.
pub struct Found {
    pub hits: Vec<usize>,
    /// Pages that were not checked: pictures, and PDF pages that could not be rendered.
    pub skipped: usize,
    /// Stopped by the person; the pages before that were checked.
    pub stopped: bool,
    /// Duplicate page finder only (`dupescan.rs`): the number of groups of same pages. `None` for the blank page scan.
    pub groups: Option<usize>,
}

/// A running scan on its own thread.
pub struct Scan {
    rx: Receiver<Found>,
    done: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    pub total: usize,
    /// The duplicate page finder, not the blank page scan.
    pub dupes: bool,
}

impl Scan {
    /// Starts checking `pages` in order. `repaint` is called after every page and at the end.
    pub fn start(pages: Vec<Arc<Page>>, repaint: Arc<dyn Fn() + Send + Sync>) -> Scan {
        let total = pages.len();
        let (tx, rx) = channel();
        let done = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (done_w, cancel_w) = (done.clone(), cancel.clone());
        thread::spawn(move || {
            let found = run(&pages, &done_w, &cancel_w, &*repaint);
            let _ = tx.send(found);
            repaint();
        });
        Scan { rx, done, cancel, total, dupes: false }
    }

    /// Starts looking for same pages among `items` (page, own turn) in order (`dupescan.rs`).
    pub fn start_dupes(items: Vec<(Arc<Page>, u16)>, repaint: Arc<dyn Fn() + Send + Sync>) -> Scan {
        let total = items.len();
        let (tx, rx) = channel();
        let done = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (done_w, cancel_w) = (done.clone(), cancel.clone());
        thread::spawn(move || {
            let found = crate::dupescan::run(&items, &done_w, &cancel_w, &*repaint);
            let _ = tx.send(found);
            repaint();
        });
        Scan { rx, done, cancel, total, dupes: true }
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
    pub fn poll(&self) -> Option<Found> {
        match self.rx.try_recv() {
            Ok(found) => Some(found),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Found { hits: Vec::new(), skipped: 0, stopped: true, groups: self.dupes.then_some(0) }),
        }
    }
}

/// What one page gave.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    Todo,
    Blank,
    Full,
    Skipped,
}

/// Checks the pages on all cores but one (R7). Each worker takes the next page number. A cancel stops every worker
/// after its page; pages not reached stay `Todo` and are neither hits nor skipped.
fn run(pages: &[Arc<Page>], done: &AtomicUsize, cancel: &AtomicBool, repaint: &(dyn Fn() + Send + Sync)) -> Found {
    let workers = thread::available_parallelism().map_or(2, |n| n.get()).saturating_sub(1).clamp(1, pages.len().max(1));
    let next = AtomicUsize::new(0);
    let marks = Mutex::new(vec![Mark::Todo; pages.len()]);
    // a page used twice (duplicated) is rendered once (two workers may meet the same page at once: both render, same result)
    let seen: Mutex<HashMap<(u64, usize), Option<f64>>> = Mutex::new(HashMap::new());
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(page) = pages.get(i) else { break };
                let mark = match &page.src {
                    PageSrc::Blank { .. } => Mark::Blank,
                    PageSrc::Image { .. } => Mark::Skipped,
                    PageSrc::Pdf { source, index } => {
                        let key = (source.id, *index);
                        let known = lock(&seen).get(&key).copied();
                        let ink = known.unwrap_or_else(|| {
                            let ink = ink_of(source, *index);
                            lock(&seen).insert(key, ink);
                            ink
                        });
                        match ink {
                            Some(f) if f < BLANK_INK => Mark::Blank,
                            Some(_) => Mark::Full,
                            None => Mark::Skipped,
                        }
                    }
                };
                lock(&marks)[i] = mark;
                done.fetch_add(1, Ordering::Relaxed);
                repaint();
            });
        }
    });
    let marks = marks.into_inner().unwrap_or_else(PoisonError::into_inner);
    let hits = marks.iter().enumerate().filter(|(_, m)| **m == Mark::Blank).map(|(i, _)| i).collect();
    let skipped = marks.iter().filter(|m| **m == Mark::Skipped).count();
    Found { hits, skipped, stopped: marks.contains(&Mark::Todo), groups: None }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Ink share of page `index` of a PDF source, `None` when it cannot be rendered.
fn ink_of(source: &Source, index: usize) -> Option<f64> {
    crate::guard::run(|| ink_page(source, index)).ok().flatten()
}

fn ink_page(source: &Source, index: usize) -> Option<f64> {
    let SourceKind::Pdf { pdf, .. } = &source.kind else { return None };
    let pages = pdf.pages();
    let page = pages.get(index)?;
    let (w, h) = page.render_dimensions();
    // also false for NaN
    if !(w >= 1.0 && h >= 1.0) {
        return None;
    }
    let scale = (BOX_W / w).min(BOX_H / h);
    let cache = RenderCache::new();
    let pixmap = render(
        page,
        &cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE },
    );
    let (pw, ph) = (usize::from(pixmap.width()), usize::from(pixmap.height()));
    if pw == 0 || ph == 0 {
        return None;
    }
    Some(ink(pixmap.data_as_u8_slice(), pw, ph))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(w: usize, h: usize, f: impl Fn(usize, usize) -> u8) -> Vec<u8> {
        let mut v = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let g = f(x, y);
                v.extend_from_slice(&[g, g, g, 255]);
            }
        }
        v
    }

    #[test]
    fn blank_white() {
        assert!(ink(&page(100, 140, |_, _| 255), 100, 140) < BLANK_INK);
    }

    #[test]
    fn text_is_not_blank() {
        // a black bar in the middle: 80 x 10 of 88 x 124 inside area
        let p = page(100, 140, |x, y| if (60..70).contains(&y) && (10..90).contains(&x) { 0 } else { 255 });
        assert!(ink(&p, 100, 140) > BLANK_INK);
    }

    #[test]
    fn edge_marks_are_ignored() {
        // dark scanner edge inside the 6 % margin
        let p = page(100, 140, |x, _| if x < 4 { 0 } else { 255 });
        assert!(ink(&p, 100, 140) < BLANK_INK);
    }

    #[test]
    fn dark_page_is_not_blank() {
        assert!((ink(&page(100, 140, |_, _| 30), 100, 140) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn short_data_is_not_blank() {
        assert!((ink(&[], 10, 10) - 1.0).abs() < 1e-9);
    }
}
