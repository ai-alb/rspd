//! The export worker: builds the PDF on its own thread and writes the file. Knows nothing of the window
//! (the caller gives a function that asks for a repaint), so the UI thread only polls.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread;

use super::names;
use super::pdf::{self, Options};
use crate::model::page::Page;

/// How a job ended.
pub enum Outcome {
    Saved { path: PathBuf, pages: usize, bytes: usize },
    Cancelled,
    Failed(String),
}

/// A running export. Dropping it does not stop the thread; `cancel` does.
pub struct Job {
    rx: Receiver<Outcome>,
    done: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
    pub total: usize,
}

impl Job {
    /// Starts building `list` (page, own turn) into the new file `path`. `repaint` is called after every page and at the end.
    pub fn start(list: Vec<(Arc<Page>, u16)>, path: PathBuf, repaint: Arc<dyn Fn() + Send + Sync>) -> Job {
        let (tx, rx) = channel();
        let done = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let total = list.len();
        let (done_w, cancel_w) = (done.clone(), cancel.clone());
        thread::spawn(move || {
            let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("combined");
            let options = Options { title: names::file_name(stem), ..Options::default() };
            let mut progress = |n: usize, _total: usize| {
                done_w.store(n, Ordering::Relaxed);
                repaint();
                !cancel_w.load(Ordering::Relaxed)
            };
            let outcome = match pdf::build(&list, &options, &mut progress) {
                Ok(bytes) => match write_new(&path, &bytes) {
                    Ok(()) => Outcome::Saved { pages: list.len(), bytes: bytes.len(), path },
                    Err(e) => Outcome::Failed(e),
                },
                Err(e) if e == pdf::CANCELLED => Outcome::Cancelled,
                Err(e) => Outcome::Failed(e),
            };
            let _ = tx.send(outcome);
            repaint();
        });
        Job { rx, done, cancel, total }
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
