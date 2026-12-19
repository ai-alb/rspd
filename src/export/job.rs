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

use super::names;
use super::pdf::{self, Options};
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
    Saved { path: PathBuf, pages: usize, files: usize, bytes: usize, made: Made },
    Cancelled,
    Failed(String),
}

/// A running export. Dropping it does not stop the thread; `cancel` does.
pub struct Job {
    rx: Receiver<Outcome>,
    done: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    pub total: usize,
    /// How many PDFs are made.
    pub files: usize,
}

impl Job {
    /// Starts building `parts` into `target`. `repaint` is called after every page and at the end.
    pub fn start(parts: Vec<Part>, target: Target, repaint: Arc<dyn Fn() + Send + Sync>) -> Job {
        let (tx, rx) = channel();
        let done = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let total = parts.iter().map(|p| p.list.len()).sum();
        let files = parts.len();
        let (done_w, cancel_w) = (done.clone(), cancel.clone());
        thread::spawn(move || {
            let outcome = run(&parts, &target, &done_w, &cancel_w, &*repaint);
            let _ = tx.send(outcome);
            repaint();
        });
        Job { rx, done, cancel, total, files }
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

/// Creates `path` and writes `bytes`. A file that is already there is never touched (user: no overwrite);
/// a half written file is removed again.
fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let mut file = OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| {
        if e.kind() == ErrorKind::AlreadyExists {
            format!("\"{name}\" already exists. Nothing was saved. Choose another name.")
        } else {
            format!("Could not create \"{}\": {e}", path.display())
        }
    })?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    if let Err(e) = written {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(format!("Could not write \"{name}\": {e}"));
    }
    Ok(())
}

/// Builds every part, then saves them as the target says.
fn run(parts: &[Part], target: &Target, done: &AtomicUsize, cancel: &AtomicBool, repaint: &(dyn Fn() + Send + Sync)) -> Outcome {
    let mut files: Vec<(String, Vec<u8>)> = Vec::with_capacity(parts.len());
    let mut base = 0;
    for part in parts {
        let stem = part.name.rfind('.').map_or(part.name.as_str(), |i| &part.name[..i]);
        let options = Options { title: names::file_name(stem), ..Options::default() };
        let mut progress = |n: usize, _total: usize| {
            done.store(base + n, Ordering::Relaxed);
            repaint();
            !cancel.load(Ordering::Relaxed)
        };
        match pdf::build(&part.list, &options, &mut progress) {
            Ok(bytes) => files.push((part.name.clone(), bytes)),
            Err(e) if e == pdf::CANCELLED => return Outcome::Cancelled,
            Err(e) => return Outcome::Failed(e),
        }
        base += part.list.len();
    }
    let pages = base;
    let bytes = files.iter().map(|(_, b)| b.len()).sum();
    let saved = |path: PathBuf, made: Made| Outcome::Saved { path, pages, files: files.len(), bytes, made };
    match target {
        Target::Pdf(path) => match files.first() {
            Some((_, data)) => match write_new(path, data) {
                Ok(()) => saved(path.clone(), Made::Pdf),
                Err(e) => Outcome::Failed(e),
            },
            None => Outcome::Failed("There is nothing to save.".into()),
        },
        Target::Zip(path) => {
            let secs = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
            match zip::write(&files, secs) {
                Some(data) => match write_new(path, &data) {
                    Ok(()) => saved(path.clone(), Made::Zip),
                    Err(e) => Outcome::Failed(e),
                },
                None => match write_folder(path, &files) {
                    Ok(dir) => saved(dir, Made::Folder),
                    Err(e) => Outcome::Failed(e),
                },
            }
        }
    }
}

/// Too many or too big for a plain ZIP: the files go into a new folder named like the ZIP.
fn write_folder(zip_path: &Path, files: &[(String, Vec<u8>)]) -> Result<PathBuf, String> {
    let dir = zip_path.with_extension("");
    std::fs::create_dir(&dir).map_err(|e| format!("Too big for one ZIP, and the folder \"{}\" could not be made: {e}", dir.display()))?;
    for (name, data) in files {
        write_new(&dir.join(name), data)?;
    }
    Ok(dir)
}
