//! The image export worker: makes one file per page and saves them into a folder or one ZIP (html `exportImages`,
//! 1459-1575). Like `job.rs` it knows nothing of the window.

use std::fs::OpenOptions;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use super::job::{create_new, make_folder, save_error, write_new, Job, Outcome};
use super::render::{self, Settings};
use super::zip;
use crate::model::page::Page;

/// Where the files go.
pub enum Dest {
    /// An existing folder: one file per page, a name already taken there gets `-2`, `-3` ... (S15).
    Folder(PathBuf),
    /// One ZIP at this path.
    Zip(PathBuf),
}

/// What to make.
pub struct Plan {
    /// The pages (page, own turn).
    pub items: Vec<(Arc<Page>, u16)>,
    /// File name of each page, unique.
    pub names: Vec<String>,
    pub settings: Settings,
    pub dest: Dest,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Folder,
    Zip,
    /// Too many or too big for a plain ZIP: a new folder named like the ZIP.
    ZipFolder,
}

/// How an image export ended.
pub struct Saved {
    /// Folder or ZIP that holds the files.
    pub path: PathBuf,
    /// Files saved.
    pub files: usize,
    pub bytes: usize,
    pub place: Place,
    /// Pages that were rendered as JPEG although `Originals` was asked.
    pub rendered: usize,
    /// Files that got another name because the folder already had that name.
    pub renamed: usize,
    /// Stopped by the person; `files` were saved before that (folder only).
    pub cancelled: bool,
    /// Name of the first and of the last file, for the message.
    pub first: String,
    pub last: String,
}

/// Starts the export on its own thread.
pub fn start(plan: Plan, repaint: Arc<dyn Fn() + Send + Sync>) -> Job {
    let total = plan.items.len();
    Job::spawn(total, "Creating images", repaint, move |done, cancel, repaint| run(&plan, done, cancel, repaint))
}

/// Throws the half-written ZIP away.
fn discard(zipw: &mut Option<zip::Writer>, path: &Path) {
    if zipw.take().is_some() {
        let _ = std::fs::remove_file(path);
    }
}

/// The ZIP is full (65535 files or 4 GB): its entries move into a new folder named like the ZIP and the ZIP goes.
/// Returns the folder and the number of files moved.
fn spill(mut w: zip::Writer, path: &Path) -> Result<(PathBuf, usize), String> {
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

fn run(plan: &Plan, done: &AtomicUsize, cancel: &AtomicBool, repaint: &(dyn Fn() + Send + Sync)) -> Outcome {
    let n = plan.items.len();
    let (first, last) = (plan.names.first().cloned().unwrap_or_default(), plan.names.last().cloned().unwrap_or_default());
    let (mut bytes, mut rendered, mut renamed, mut saved) = (0, 0, 0, 0);
    // a ZIP is written entry by entry (review R2); `folder` is the folder of a folder export, or of a ZIP that did not fit
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mut folder: Option<PathBuf> = None;
    let mut zipw: Option<zip::Writer> = None;
    let zip_path: Option<&Path> = match &plan.dest {
        Dest::Zip(path) => Some(path.as_path()),
        Dest::Folder(_) => None,
    };
    match &plan.dest {
        Dest::Folder(dir) => folder = Some(dir.clone()),
        Dest::Zip(path) if n > 65_535 => match make_folder(path) {
            Ok(dir) => folder = Some(dir),
            Err(e) => return Outcome::Failed(e),
        },
        Dest::Zip(path) => match OpenOptions::new().read(true).write(true).create_new(true).open(path) {
            Ok(file) => zipw = Some(zip::Writer::new(file, secs)),
            Err(e) => return Outcome::Failed(save_error(path, &e)),
        },
    }
    for (i, ((page, own), name)) in plan.items.iter().zip(&plan.names).enumerate() {
        if cancel.load(Ordering::Relaxed) {
            if let Some(path) = zip_path {
                discard(&mut zipw, path);
            }
            return match &folder {
                Some(dir) => Outcome::Images(Saved { path: dir.clone(), files: saved, bytes, place: if zip_path.is_some() { Place::ZipFolder } else { Place::Folder }, rendered, renamed, cancelled: true, first, last }),
                None => Outcome::Cancelled,
            };
        }
        let made = match render::make(page, *own, &plan.settings) {
            Ok(made) => made,
            Err(e) => {
                if let Some(path) = zip_path {
                    discard(&mut zipw, path);
                }
                return Outcome::Failed(format!("Page {} of {n}: {e}", i + 1));
            }
        };
        bytes += made.bytes.len();
        rendered += usize::from(made.rendered);
        let mut in_zip = false;
        if let (Some(w), Some(path)) = (zipw.as_mut(), zip_path) {
            match w.add(name, &made.bytes) {
                Ok(added) => in_zip = added,
                Err(e) => {
                    discard(&mut zipw, path);
                    return Outcome::Failed(save_error(path, &e));
                }
            }
        }
        if let (false, Some(w), Some(path)) = (in_zip, zipw.take_if(|_| !in_zip), zip_path) {
            // no room in a plain ZIP: everything so far, and the rest, goes into a folder
            match spill(w, path) {
                Ok((dir, moved)) => {
                    saved = moved;
                    folder = Some(dir);
                }
                Err(e) => return Outcome::Failed(e),
            }
        }
        if !in_zip {
            let Some(dir) = &folder else { return Outcome::Failed("No folder to save into.".to_owned()) };
            match save_in(dir, name, &made.bytes) {
                Ok(again) => renamed += usize::from(again),
                Err(e) => return Outcome::Failed(e),
            }
        }
        saved += 1;
        done.store(i + 1, Ordering::Relaxed);
        repaint();
    }
    let result = |path: PathBuf, place: Place| Outcome::Images(Saved { path, files: n, bytes, place, rendered, renamed, cancelled: false, first: first.clone(), last: last.clone() });
    match (&plan.dest, zipw.take()) {
        (Dest::Folder(dir), _) => result(dir.clone(), Place::Folder),
        (Dest::Zip(path), Some(w)) => match w.finish() {
            Ok(()) => result(path.clone(), Place::Zip),
            Err(e) => {
                let _ = std::fs::remove_file(path);
                Outcome::Failed(save_error(path, &e))
            }
        },
        (Dest::Zip(path), None) => result(folder.unwrap_or_else(|| path.with_extension("")), Place::ZipFolder),
    }
}

/// Saves `bytes` as `name` in `dir`. A name that is taken is never overwritten: `-2`, `-3` ... go before the
/// extension. `true` = another name was used.
fn save_in(dir: &Path, name: &str, bytes: &[u8]) -> Result<bool, String> {
    let (stem, ext) = match name.rfind('.') {
        Some(at) if at > 0 => (&name[..at], &name[at..]),
        _ => (name, ""),
    };
    let mut candidate = name.to_owned();
    for k in 2..10_000 {
        match create_new(&dir.join(&candidate), bytes) {
            Ok(()) => return Ok(k > 2),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => candidate = format!("{stem}-{k}{ext}"),
            Err(e) => return Err(format!("Could not save \"{}\": {e}", dir.join(&candidate).display())),
        }
    }
    Err(format!("Too many files named like \"{name}\" in {}.", dir.display()))
}
