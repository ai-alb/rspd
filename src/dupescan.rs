//! The duplicate page finder, the scan (`design.md` I15). Pages are rendered small on all cores but one, each into a `Print`
//! (`dupes.rs`); then, in grid order, a page that looks the same as the first page of an earlier group is a hit. The
//! first page of every group is not a hit, so deleting the hits leaves one. It only finds pages (nothing is deleted).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;

use image::imageops::{self, FilterType};
use image::RgbImage;

use crate::blank::Found;
use crate::dupes::{Print, H, W};
use crate::model::page::{Page, PageSrc};

/// Resolution of the look at the page (dpi of `make_rgb`): an A4 page gets a long side of about 700 pixels.
const LOOK_DPI: u32 = 60;

/// What one page gave.
enum Mark {
    Todo,
    Skipped,
    Print(Arc<Print>),
}

/// The page fitted into `W x H` grey pixels on white, and its width / height. `None` for a picture of no size.
fn fit_grey(rgb: &RgbImage) -> Option<(Vec<u8>, f32)> {
    let (w, h) = (rgb.width(), rgb.height());
    if w == 0 || h == 0 {
        return None;
    }
    let s = (W as f32 / w as f32).min(H as f32 / h as f32);
    let (nw, nh) = (((w as f32 * s).round() as u32).clamp(1, W as u32), ((h as f32 * s).round() as u32).clamp(1, H as u32));
    let small = imageops::resize(rgb, nw, nh, FilterType::Triangle);
    let mut grey = vec![255_u8; W * H];
    let (ox, oy) = ((W - nw as usize) / 2, (H - nh as usize) / 2);
    for (x, y, px) in small.enumerate_pixels() {
        let [r, g, b] = px.0;
        grey[(oy + y as usize) * W + ox + x as usize] = ((u32::from(r) * 77 + u32::from(g) * 150 + u32::from(b) * 29) >> 8) as u8;
    }
    Some((grey, w as f32 / h as f32))
}

/// The print of one page as shown (`rot` = its own turn); `None` when it cannot be made or the page is empty.
fn print_of(page: &Page, rot: u16) -> Option<Print> {
    let rgb = crate::export::render::make_rgb(page, rot, LOOK_DPI).ok()?;
    let (grey, aspect) = fit_grey(&rgb)?;
    Print::from_grey(&grey, aspect)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Looks at the pages on all cores but one (R7), then groups them. A cancel stops the looking after each page and the
/// grouping at once; the groups found so far are given. Added blank pages, pages that cannot be made and empty pages are
/// skipped.
pub fn run(items: &[(Arc<Page>, u16)], done: &AtomicUsize, cancel: &AtomicBool, repaint: &(dyn Fn() + Send + Sync)) -> Found {
    let workers = thread::available_parallelism().map_or(2, |n| n.get()).saturating_sub(1).clamp(1, items.len().max(1));
    let next = AtomicUsize::new(0);
    let marks: Mutex<Vec<Mark>> = Mutex::new(items.iter().map(|_| Mark::Todo).collect());
    // a page used twice (a duplicated card, same turn) is looked at once (two workers may meet it at once: both look, same result)
    let seen: Mutex<HashMap<(u64, u16), Option<Arc<Print>>>> = Mutex::new(HashMap::new());
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| loop {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some((page, rot)) = items.get(i) else { break };
                let print = if matches!(page.src, PageSrc::Blank { .. }) {
                    None
                } else {
                    let key = (page.key, *rot);
                    let known = lock(&seen).get(&key).cloned();
                    known.unwrap_or_else(|| {
                        let made = crate::guard::run(|| print_of(page, *rot)).ok().flatten().map(Arc::new);
                        lock(&seen).insert(key, made.clone());
                        made
                    })
                };
                lock(&marks)[i] = print.map_or(Mark::Skipped, Mark::Print);
                done.fetch_add(1, Ordering::Relaxed);
                repaint();
            });
        }
    });
    let marks = marks.into_inner().unwrap_or_else(PoisonError::into_inner);
    let mut stopped = marks.iter().any(|m| matches!(m, Mark::Todo));
    let skipped = marks.iter().filter(|m| matches!(m, Mark::Skipped)).count();
    // first page of each group so far, with whether it has a copy yet
    let mut firsts: Vec<(&Arc<Print>, bool)> = Vec::new();
    let mut hits = Vec::new();
    for (i, mark) in marks.iter().enumerate() {
        let Mark::Print(print) = mark else { continue };
        if cancel.load(Ordering::Relaxed) {
            stopped = true;
            break;
        }
        match firsts.iter_mut().find(|(first, _)| Arc::ptr_eq(first, print) || first.same(print)) {
            Some((_, has_copy)) => {
                *has_copy = true;
                hits.push(i);
            }
            None => firsts.push((print, false)),
        }
    }
    let groups = firsts.iter().filter(|(_, has_copy)| *has_copy).count();
    Found { hits, skipped, stopped, groups: Some(groups) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn fit_keeps_shape_and_pads_white() {
        let img = RgbImage::from_pixel(400, 200, Rgb([0, 0, 0]));
        let (grey, aspect) = fit_grey(&img).expect("fit");
        assert!((aspect - 2.0).abs() < 1e-6);
        assert_eq!(grey.len(), W * H);
        assert_eq!(grey[0], 255);
        assert_eq!(grey[(H / 2) * W + W / 2], 0);
    }

    #[test]
    fn fit_of_no_size_is_none() {
        assert!(fit_grey(&RgbImage::new(0, 5)).is_none());
    }
}
