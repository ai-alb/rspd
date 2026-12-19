//! The image export worker: makes one file per page and saves them into a folder or one ZIP (html `exportImages`,
//! 1459-1575). Like `job.rs` it knows nothing of the window.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use super::job::{create_new, write_folder, write_new, Job, Outcome};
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
    Job::spawn(total, total, "Creating images", repaint, move |done, cancel, repaint| run(&plan, done, cancel, repaint))
}

fn run(plan: &Plan, done: &AtomicUsize, cancel: &AtomicBool, repaint: &(dyn Fn() + Send + Sync)) -> Outcome {
    let n = plan.items.len();
    let mut zipped: Vec<(String, Vec<u8>)> = Vec::new();
    let (first, last) = (plan.names.first().cloned().unwrap_or_default(), plan.names.last().cloned().unwrap_or_default());
    let (mut bytes, mut rendered, mut renamed, mut saved) = (0, 0, 0, 0);
    for (i, ((page, own), name)) in plan.items.iter().zip(&plan.names).enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return match &plan.dest {
                Dest::Folder(dir) => Outcome::Images(Saved { path: dir.clone(), files: saved, bytes, place: Place::Folder, rendered, renamed, cancelled: true, first, last }),
                Dest::Zip(_) => Outcome::Cancelled,
            };
        }
        let made = match render::make(page, *own, &plan.settings) {
            Ok(made) => made,
            Err(e) => return Outcome::Failed(format!("Page {} of {n}: {e}", i + 1)),
        };
        bytes += made.bytes.len();
        rendered += usize::from(made.rendered);
        match &plan.dest {
            Dest::Folder(dir) => match save_in(dir, name, &made.bytes) {
                Ok(again) => {
                    renamed += usize::from(again);
                    saved += 1;
                }
                Err(e) => return Outcome::Failed(e),
            },
            Dest::Zip(_) => zipped.push((name.clone(), made.bytes)),
        }
        done.store(i + 1, Ordering::Relaxed);
        repaint();
    }
    let result = |path: PathBuf, place: Place| Outcome::Images(Saved { path, files: n, bytes, place, rendered, renamed, cancelled: false, first: first.clone(), last: last.clone() });
    match &plan.dest {
        Dest::Folder(dir) => result(dir.clone(), Place::Folder),
        Dest::Zip(path) => {
            let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            match zip::write(&zipped, secs) {
                Some(data) => match write_new(path, &data) {
                    Ok(()) => result(path.clone(), Place::Zip),
                    Err(e) => Outcome::Failed(e),
                },
                None => match write_folder(path, &zipped) {
                    Ok(dir) => result(dir, Place::ZipFolder),
                    Err(e) => Outcome::Failed(e),
                },
            }
        }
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
