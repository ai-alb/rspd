//! The export worker: builds the PDF on its own thread and writes the file. Knows nothing of the window
//! (the caller gives a function that asks for a repaint), so the UI thread only polls.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use super::fit;
use super::names;
use super::ocr;
use super::pdf::{self, Options};
use super::sink::Count;
use super::zip;
use crate::model::page::Page;

/// One PDF to make: its file name (also the name inside a ZIP) and its pages (page, own turn).
pub struct Part {
    pub name: String,
    pub list: Vec<(Arc<Page>, u16)>,
}

/// Where the result goes.
pub enum Target {
    /// One PDF file at this path (one part).
    Pdf(PathBuf),
    /// Several parts in one ZIP at this path.
    Zip(PathBuf),
}

/// What was written.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Made {
    Pdf,
    Zip,
    /// The parts did not fit a plain ZIP: they went into a new folder.
    Folder,
}

/// How a job ended.
pub enum Outcome {
    Saved { path: PathBuf, pages: usize, files: usize, bytes: usize, made: Made, dropped: usize, notes: usize, signs: usize, over: usize },
    /// The OCR button ended: `read` of `want` pages, in `secs` seconds.
    Read { read: usize, want: usize, secs: u64, cancelled: bool },
    /// An image export ended (done, or cancelled with some files already saved).
    Images(super::imgjob::Saved),
    Cancelled,
    Failed(String),
}

/// A running export. Dropping it does not stop the thread; `cancel` does.
pub struct Job {
    rx: Receiver<Outcome>,
    done: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    pub total: usize,
    /// Heading of the busy box.
    pub title: &'static str,
    /// Steps counted for each page in `done` / `total` (2 when the text of the pages is read first).
    pub per_page: usize,
    /// The job writes a `.rspdf-tmp` file (one PDF saved to disk).
    pub temp_file: bool,
    /// When it started, for the time shown with the progress.
    pub began: std::time::Instant,
}

impl Job {
    /// Starts building `parts` into `target`. `repaint` is called after every page and at the end.
    pub fn start(parts: Vec<Part>, target: Target, options: Options, repaint: Arc<dyn Fn() + Send + Sync>) -> Job {
        let pages: usize = parts.iter().map(|p| p.list.len()).sum();
        let files = parts.len();
        let per_page = if options.ocr.is_some() { 2 } else { 1 };
        let title = match (files > 1, per_page) {
            (false, 1) => "Creating PDF",
            (true, 1) => "Creating PDFs",
            (false, _) => "Reading text, creating PDF",
            (true, _) => "Reading text, creating PDFs",
        };
        let temp_file = matches!(target, Target::Pdf(_));
        let mut job = Job::spawn(pages * per_page, title, repaint, move |done, cancel, repaint| run(&parts, &target, &options, done, cancel, repaint));
        job.per_page = per_page;
        job.temp_file = temp_file;
        job
    }

    /// Runs `work` on its own thread. It gets the page counter, the cancel flag and the repaint call.
    pub fn spawn<F>(total: usize, title: &'static str, repaint: Arc<dyn Fn() + Send + Sync>, work: F) -> Job
    where
        F: FnOnce(&AtomicUsize, &AtomicBool, &(dyn Fn() + Send + Sync)) -> Outcome + Send + 'static,
    {
        let (tx, rx) = channel();
        let done = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let (done_w, cancel_w) = (done.clone(), cancel.clone());
        thread::spawn(move || {
            let outcome = crate::guard::run(|| work(&done_w, &cancel_w, &*repaint)).unwrap_or_else(|_| Outcome::Failed("The export hit an internal error.".to_owned()));
            let _ = tx.send(outcome);
            repaint();
        });
        Job { rx, done, cancel, total, title, per_page: 1, temp_file: false, began: std::time::Instant::now() }
    }

    /// Pages finished so far.
    pub fn done(&self) -> usize {
        self.done.load(Ordering::Relaxed)
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// The result once the thread is done.
    pub fn poll(&self) -> Option<Outcome> {
        match self.rx.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Outcome::Failed("The export stopped without a result.".into())),
        }
    }
}

/// Creates `path` and writes `bytes`. An existing file is never touched (`AlreadyExists`); a half written file
/// is removed again.
pub(super) fn create_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    if let Err(e) = written {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(e);
    }
    Ok(())
}

/// `message` of a failed export, plus where the files that were already saved are (R56): the person must not
/// think nothing was saved and export again.
pub(super) fn after_saved(message: String, dir: Option<&Path>, saved: usize) -> String {
    match dir {
        Some(dir) if saved > 0 => {
            let (what, were) = if saved == 1 { ("file", "was") } else { ("files", "were") };
            format!("{message} {saved} {what} {were} saved in \"{}\" before this.", dir.display())
        }
        _ => message,
    }
}

/// The message for the person when a file could not be saved (user: no overwrite).
pub(super) fn save_error(path: &Path, e: &std::io::Error) -> String {
    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    if e.kind() == ErrorKind::AlreadyExists {
        format!("\"{name}\" already exists. Nothing was saved. Choose another name.")
    } else {
        format!("Could not save \"{}\": {e}", path.display())
    }
}

/// `create_new` with a message for the person.
pub(super) fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    create_new(path, bytes).map_err(|e| save_error(path, &e))
}

/// R8: the PDF is written to `<name>.rspdf-tmp` next to `path` while its pages are made and takes its name when whole:
/// no copy of the finished file, no half file under the real name. Cancel and error remove the temp file.
fn build_to_file(path: &Path, list: &[(Arc<Page>, u16)], options: &Options, dropped: &mut pdf::Left, progress: &mut dyn FnMut(usize, usize) -> bool) -> Result<u64, String> {
    if path.exists() {
        return Err(save_error(path, &std::io::Error::from(ErrorKind::AlreadyExists)));
    }
    let mut name = path.file_name().map(|n| n.to_os_string()).ok_or_else(|| "The file name is not valid.".to_owned())?;
    name.push(".rspdf-tmp");
    let tmp = path.with_file_name(name);
    // one left by an export that died
    let _ = std::fs::remove_file(&tmp);
    let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp).map_err(|e| save_error(path, &e))?;
    let made = pdf::build(list, options, &mut file, dropped, progress).and_then(|size| file.sync_all().map(|()| size).map_err(|e| save_error(path, &e)));
    drop(file);
    let done = made.and_then(|size| publish(&tmp, path).map(|()| size));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// The temp file gets the real name; an existing file is never replaced.
fn publish(tmp: &Path, path: &Path) -> Result<(), String> {
    match std::fs::hard_link(tmp, path) {
        Ok(()) => {
            let _ = std::fs::remove_file(tmp);
            Ok(())
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(save_error(path, &e)),
        // no hard links on this drive (FAT, network): rename after a last look
        Err(_) => {
            if path.exists() {
                return Err(save_error(path, &std::io::Error::from(ErrorKind::AlreadyExists)));
            }
            std::fs::rename(tmp, path).map_err(|e| save_error(path, &e))
        }
    }
}

/// Builds the parts one by one and saves each as soon as it is built (R15): a ZIP is written entry by entry, so only
/// one part is in memory at a time. A ZIP that is full spills into a folder named like it (as the image export does).
fn run(parts: &[Part], target: &Target, base_options: &Options, done: &AtomicUsize, cancel: &AtomicBool, repaint: &(dyn Fn() + Send + Sync)) -> Outcome {
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut zipw: Option<zip::Writer> = None;
    let mut folder: Option<PathBuf> = None;
    match target {
        Target::Pdf(_) => {}
        Target::Zip(path) if parts.len() > 65_535 => match make_folder(path) {
            Ok(dir) => folder = Some(dir),
            Err(e) => return Outcome::Failed(e),
        },
        Target::Zip(path) => match OpenOptions::new().read(true).write(true).create_new(true).open(path) {
            Ok(file) => zipw = Some(zip::Writer::new(file, secs)),
            Err(e) => return Outcome::Failed(save_error(path, &e)),
        },
    }
    let (mut base, mut bytes) = (0, 0);
    // PDFs that stayed over the target size
    let mut over = 0;
    let mut dropped = pdf::Left::default();
    // steps per page: 2 when the text of the pages is read before the file is written
    let k = if base_options.ocr.is_some() { 2 } else { 1 };
    for (i, part) in parts.iter().enumerate() {
        let stem = part.name.rfind('.').map_or(part.name.as_str(), |at| &part.name[..at]);
        let mut options = Options { title: names::file_name(stem), ..base_options.clone() };
        if let Some(cfg) = &base_options.ocr {
            let len = part.list.len();
            let mut step = |n: usize, total: usize| {
                done.store(base * k + n * len / total.max(1), Ordering::Relaxed);
                repaint();
            };
            match ocr::read(&part.list, &options, cfg, cancel, &mut step) {
                Ok(text) => options.text = text,
                Err(e) if e == pdf::CANCELLED => {
                    abandon(&mut zipw, target, folder.as_deref(), &parts[..i]);
                    return Outcome::Cancelled;
                }
                Err(e) => {
                    abandon(&mut zipw, target, None, &[]);
                    return Outcome::Failed(after_saved(e, folder.as_deref(), i));
                }
            }
        }
        let first = base * k + (k - 1) * part.list.len();
        // target size: the settings are tried into a counter first; the bar shares the part's pages among the tries
        let mut tries = 1;
        if options.target > 0 {
            let steps = fit::ladder(&options);
            tries = steps.len() + 1;
            let len = part.list.len();
            let picked = fit::choose(steps.len(), options.target, |t| {
                let mut progress = |n: usize, _total: usize| {
                    done.store(first + (t * len + n) / tries, Ordering::Relaxed);
                    repaint();
                    !cancel.load(Ordering::Relaxed)
                };
                pdf::build(&part.list, &steps[t], &mut Count(0), &mut pdf::Left::default(), &mut progress)
            });
            match picked {
                Ok((t, fits)) => {
                    over += usize::from(!fits);
                    options = steps[t].clone();
                }
                Err(e) if e == pdf::CANCELLED => {
                    abandon(&mut zipw, target, folder.as_deref(), &parts[..i]);
                    return Outcome::Cancelled;
                }
                Err(e) => {
                    abandon(&mut zipw, target, None, &[]);
                    return Outcome::Failed(after_saved(e, folder.as_deref(), i));
                }
            }
        }
        let len = part.list.len();
        let mut progress = |n: usize, _total: usize| {
            // the last share of the bar is the real file
            done.store(first + ((tries - 1) * len + n) / tries, Ordering::Relaxed);
            repaint();
            !cancel.load(Ordering::Relaxed)
        };
        if let Target::Pdf(path) = target {
            let pages = base + part.list.len();
            return match build_to_file(path, &part.list, &options, &mut dropped, &mut progress) {
                Ok(size) => Outcome::Saved { path: path.clone(), pages, files: 1, bytes: size as usize, made: Made::Pdf, dropped: dropped.links, notes: dropped.notes, signs: dropped.signs, over },
                Err(e) if e == pdf::CANCELLED => Outcome::Cancelled,
                Err(e) => Outcome::Failed(e),
            };
        }
        // a part of a ZIP is one PDF in memory at a time (the ZIP is written entry by entry)
        let mut data: Vec<u8> = Vec::new();
        match pdf::build(&part.list, &options, &mut data, &mut dropped, &mut progress) {
            Ok(_) => {}
            Err(e) if e == pdf::CANCELLED => {
                abandon(&mut zipw, target, folder.as_deref(), &parts[..i]);
                return Outcome::Cancelled;
            }
            Err(e) => {
                abandon(&mut zipw, target, None, &[]);
                return Outcome::Failed(after_saved(e, folder.as_deref(), i));
            }
        }
        base += part.list.len();
        bytes += data.len();
        let zip_path = match target {
            Target::Zip(path) => path,
            Target::Pdf(_) => return Outcome::Failed("There is nothing to save.".into()),
        };
        let mut in_zip = false;
        if let Some(w) = zipw.as_mut() {
            match w.add(&part.name, &data) {
                Ok(added) => in_zip = added,
                Err(e) => {
                    discard(&mut zipw, zip_path);
                    return Outcome::Failed(save_error(zip_path, &e));
                }
            }
        }
        if !in_zip {
            // no room in a plain ZIP: the parts so far, and the rest, go into a folder
            if let Some(w) = zipw.take() {
                match spill(w, zip_path) {
                    Ok((dir, _)) => folder = Some(dir),
                    Err(e) => return Outcome::Failed(e),
                }
            }
            let Some(dir) = &folder else { return Outcome::Failed("No folder to save into.".to_owned()) };
            if let Err(e) = write_new(&dir.join(&part.name), &data) {
                return Outcome::Failed(after_saved(e, Some(dir.as_path()), i));
            }
        }
    }
    match (target, zipw.take()) {
        (Target::Zip(path), Some(w)) => match w.finish() {
            Ok(()) => Outcome::Saved { path: path.clone(), pages: base, files: parts.len(), bytes, made: Made::Zip, dropped: dropped.links, notes: dropped.notes, signs: dropped.signs, over },
            Err(e) => {
                let _ = std::fs::remove_file(path);
                Outcome::Failed(save_error(path, &e))
            }
        },
        (Target::Zip(path), None) => Outcome::Saved { path: folder.unwrap_or_else(|| path.with_extension("")), pages: base, files: parts.len(), bytes, made: Made::Folder, dropped: dropped.links, notes: dropped.notes, signs: dropped.signs, over },
        (Target::Pdf(_), _) => Outcome::Failed("There is nothing to save.".into()),
    }
}

/// Throws the half-written ZIP away.
pub(super) fn discard(zipw: &mut Option<zip::Writer>, path: &Path) {
    if zipw.take().is_some() {
        let _ = std::fs::remove_file(path);
    }
}

/// The export stops (cancel or error): the half-written ZIP goes; on cancel the folder a full ZIP spilled into loses
/// the files this job wrote (`done` = the parts saved so far) and goes too, if nothing else is in it.
fn abandon(zipw: &mut Option<zip::Writer>, target: &Target, folder: Option<&Path>, done: &[Part]) {
    if let Target::Zip(path) = target {
        discard(zipw, path);
    }
    if let Some(dir) = folder {
        for part in done {
            let _ = std::fs::remove_file(dir.join(&part.name));
        }
        let _ = std::fs::remove_dir(dir);
    }
}

/// The ZIP is full (65535 files or 4 GB): its entries move into a new folder named like the ZIP and the ZIP goes.
/// Returns the folder and the number of files moved.
pub(super) fn spill(mut w: zip::Writer, path: &Path) -> Result<(PathBuf, usize), String> {
    let dir = make_folder(path)?;
    let entries = w.entries().to_vec();
    for e in &entries {
        let data = w.read_back(e).map_err(|err| format!("Could not read \"{}\" back: {err}", path.display()))?;
        write_new(&dir.join(&e.name), &data)?;
    }
    drop(w);
    let _ = std::fs::remove_file(path);
    Ok((dir, entries.len()))
}

/// The new folder named like the ZIP, for files that are too many or too big for a plain ZIP.
pub(super) fn make_folder(zip_path: &Path) -> Result<PathBuf, String> {
    let dir = zip_path.with_extension("");
    std::fs::create_dir(&dir).map_err(|e| format!("Too big for one ZIP, and the folder \"{}\" could not be made: {e}", dir.display()))?;
    Ok(dir)
}
