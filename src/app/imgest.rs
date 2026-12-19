//! The size line of the Export settings popover (html `estimateImgs` + `measure`, 1140-1266). The facts of the pages are
//! read once on a thread when the popover opens; the sums are cheap and run every frame. `Measure` makes a few sample
//! pages with the real export code and uses their bytes per pixel. Child of `app.rs`.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use eframe::egui;

use super::App;
use crate::export::imgest::{self, Calib, Class, Facts};
use crate::export::imgfacts;
use crate::export::imgs::{Dpi, Format};
use crate::export::render::{self, Settings};
use crate::model::edit;
use crate::model::page::Page;
use crate::ui::grid::fmt_size;
use crate::ui::images::Info;

/// A Measure run: the answer, how many sample pages are made, how many there will be.
struct Run {
    rx: Receiver<Result<Calib, String>>,
    done: Arc<AtomicUsize>,
    total: usize,
}

/// State that lives while the popover shows picture settings.
pub struct ImgEst {
    facts: Option<Vec<Facts>>,
    rx: Option<Receiver<Vec<Facts>>>,
    /// Stops both threads when the popover closes.
    stop: Arc<AtomicBool>,
    calib: Option<Calib>,
    run: Option<Run>,
}

impl Drop for ImgEst {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

impl App {
    /// The popover shows picture settings: reads the facts of every page on a thread.
    pub(super) fn start_img_est(&mut self, ctx: &egui::Context) {
        let items: Vec<(Arc<Page>, u16)> = self.items.iter().map(|item| (item.page.clone(), item.rot)).collect();
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();
        let (flag, again) = (stop.clone(), ctx.clone());
        thread::spawn(move || {
            let stopped = || flag.load(Ordering::Relaxed);
            if let Some(facts) = crate::guard::run(|| imgfacts::all(&items, &stopped)).ok().flatten() {
                let _ = tx.send(facts);
                again.request_repaint();
            }
        });
        self.img_est = Some(ImgEst { facts: None, rx: Some(rx), stop, calib: None, run: None });
    }

    /// The popover closed or went back to PDF: both threads stop.
    pub(super) fn stop_img_est(&mut self) {
        self.img_est = None;
    }

    /// The settings as the export would use them: format, sharpness, quality 1 to 100, selected only. None while the
    /// popover is closed or shows the PDF settings.
    fn img_options(&self) -> Option<(Format, Dpi, u8, bool)> {
        if !self.xopts || !self.prefs.bar_images {
            return None;
        }
        let p = &self.prefs;
        Some((p.format, p.dpi, p.quality.round().clamp(1.0, 100.0) as u8, edit::selected(&self.items) > 0))
    }

    /// The facts were read for another number of pages (files were added meanwhile): they must be read again.
    pub(super) fn img_est_stale(&self) -> bool {
        self.img_est.as_ref().and_then(|est| est.facts.as_ref()).is_some_and(|facts| facts.len() != self.items.len())
    }

    /// Once a frame while the popover shows picture settings: takes finished work, gives it what it shows.
    pub(super) fn image_info(&mut self, ctx: &egui::Context) -> Info {
        let Some((format, dpi, quality, only)) = self.img_options() else { return Info::default() };
        let mut finished = None;
        if let Some(est) = &mut self.img_est {
            let got = est.rx.as_ref().and_then(|rx| rx.try_recv().ok());
            if let Some(facts) = got {
                est.facts = Some(facts);
                est.rx = None;
            }
            let ran = est.run.as_ref().and_then(|run| run.rx.try_recv().ok());
            if let Some(result) = ran {
                est.run = None;
                finished = Some(result);
            }
        }
        match finished {
            Some(Ok(calib)) => {
                let n = calib.n;
                self.say(format!("Estimate improved using {n} sample page{}.", plural(n)), false);
                if let Some(est) = &mut self.img_est {
                    est.calib = Some(calib);
                }
            }
            Some(Err(e)) => self.say(format!("Measuring failed: {e}"), true),
            None => {}
        }
        let mut info = Info::default();
        let Some(est) = &self.img_est else { return info };
        if let Some(run) = &est.run {
            info.measuring = Some((run.done.load(Ordering::Relaxed), run.total));
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let Some(facts) = est.facts.as_ref().filter(|f| f.len() == self.items.len()) else { return info };
        let cal = est.calib.as_ref().filter(|c| c.fits(format, dpi, quality));
        let list = facts.iter().zip(self.items.iter()).filter(|(_, item)| !only || item.sel).map(|(f, _)| f);
        let size = imgest::estimate(list, format, dpi, quality, cal);
        info.size = format!("Size \u{2248} {}", fmt_size(size.bytes.round() as u64));
        info.measured = cal.is_some();
        let pick = imgest::samples(facts.iter().zip(self.items.iter()).enumerate().filter(|(_, (_, item))| !only || item.sel).map(|(i, (f, _))| (i, f)), format, dpi);
        info.can_measure = est.run.is_none() && !pick.is_empty();
        if let Some(r) = imgest::png_ratio(&size, format) {
            info.warn = format!("PNG can be up to about {}\u{d7} larger than the originals. JPEG or Originals keeps files small.", r.round());
        }
        info
    }

    /// The Measure button: makes up to 3 sample pages of each class with the real export code.
    pub(super) fn start_measure(&mut self, ctx: &egui::Context) {
        let Some((format, dpi, quality, only)) = self.img_options() else { return };
        let Some(est) = &mut self.img_est else { return };
        if est.run.is_some() {
            return;
        }
        let Some(facts) = est.facts.as_ref().filter(|f| f.len() == self.items.len()) else { return };
        let pick = imgest::samples(facts.iter().zip(self.items.iter()).enumerate().filter(|(_, (_, item))| !only || item.sel).map(|(i, (f, _))| (i, f)), format, dpi);
        let jobs: Vec<(Arc<Page>, u16, Class)> = pick.iter().filter_map(|&(i, class)| self.items.get(i).map(|item| (item.page.clone(), item.rot, class))).collect();
        if jobs.is_empty() {
            return;
        }
        let settings = Settings { format, dpi, quality };
        let done = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = channel();
        let (flag, count, again) = (est.stop.clone(), done.clone(), ctx.clone());
        let total = jobs.len();
        thread::spawn(move || {
            let mut parts: Vec<(Class, u64, u64)> = Vec::new();
            for (page, own, class) in &jobs {
                if flag.load(Ordering::Relaxed) {
                    return;
                }
                match render::make(page, *own, &settings) {
                    Ok(made) => {
                        if made.pixels > 0 {
                            parts.push((*class, made.bytes.len() as u64, made.pixels));
                        }
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        again.request_repaint();
                        return;
                    }
                }
                count.fetch_add(1, Ordering::Relaxed);
                again.request_repaint();
            }
            let _ = tx.send(Ok(Calib::new(format, dpi, quality, &parts)));
            again.request_repaint();
        });
        est.run = Some(Run { rx, done, total });
    }
}
