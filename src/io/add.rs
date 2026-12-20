//! Adds files on a worker thread, so the window stays alive while big files are read.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::SystemTime;

use eframe::egui;
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};

use super::open;
use crate::model::natsort;
use crate::model::source::Source;

static SOURCE_ID: AtomicU64 = AtomicU64::new(1);
/// A new source id, for a source that is made inside the program (a PDF page drawn to a picture) and not read from a file.
pub fn next_source_id() -> u64 {
    SOURCE_ID.fetch_add(1, Ordering::Relaxed)
}

/// Counts pasted pictures: `Pasted image 1.png`, `Pasted image 2.png` (html `pasteN`).
static PASTE_N: AtomicU64 = AtomicU64::new(1);

pub enum Event {
    /// What the worker is doing now.
    Working(String),
    /// A file that was read.
    Source(Arc<Source>),
    /// The worker needs a password. The answer goes into `reply`; `None` = cancelled.
    Password { name: String, wrong: bool, reply: Sender<Option<String>> },
    /// The worker stopped with only a message for the person (nothing was added).
    Stopped(String),
    /// The worker is done. `problems` are lines for the person: `"name": reason`.
    Done { problems: Vec<String> },
}

enum Origin {
    Dialog,
    Folder,
    Dropped(Vec<PathBuf>),
    Clipboard,
}

pub struct Adder {
    rx: Option<Receiver<Event>>,
}

impl Adder {
    pub fn new() -> Self {
        Self { rx: None }
    }

    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }

    /// The file dialog (on the worker), then reads what was picked.
    pub fn pick(&mut self, ctx: &egui::Context) {
        self.spawn(ctx, Origin::Dialog);
    }

    /// The folder dialog (on the worker), then reads the files directly inside the folder.
    pub fn pick_folder(&mut self, ctx: &egui::Context) {
        self.spawn(ctx, Origin::Folder);
    }

    /// Reads what was dropped on the window. Folders give the files directly inside them.
    pub fn add_dropped(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        self.spawn(ctx, Origin::Dropped(paths));
    }

    /// Reads the clipboard (on the worker): copied files first (folders give the files inside), else a picture.
    pub fn paste(&mut self, ctx: &egui::Context) {
        self.spawn(ctx, Origin::Clipboard);
    }

    /// Events since the last call, oldest first.
    pub fn poll(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        let Some(rx) = &self.rx else {
            return events;
        };
        let mut finished = false;
        let mut done = false;
        loop {
            match rx.try_recv() {
                Ok(event) => {
                    done |= matches!(event, Event::Done { .. } | Event::Stopped(_));
                    finished |= done;
                    events.push(event);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                    // the worker ended without `Done`: the files that came are kept, the person gets a line
                    if !done {
                        events.push(Event::Done { problems: vec!["Adding stopped: a file could not be read.".into()] });
                    }
                    break;
                }
            }
        }
        if finished {
            self.rx = None;
        }
        events
    }

    fn spawn(&mut self, ctx: &egui::Context, from: Origin) {
        if self.busy() {
            return;
        }
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let ctx = ctx.clone();
        thread::spawn(move || {
            let paths = match from {
                Origin::Clipboard => return run_clipboard(&tx, &ctx),
                Origin::Dropped(paths) => expand(paths),
                // a closed dialog gives nothing
                Origin::Dialog => rfd::FileDialog::new()
                    .add_filter("PDF and images", &["pdf", "jpg", "jpeg", "jpe", "jfif", "png", "webp", "gif", "bmp", "avif"])
                    .set_title("Add PDFs and images")
                    .pick_files()
                    .unwrap_or_default(),
                Origin::Folder => match rfd::FileDialog::new().set_title("Add folder").pick_folder() {
                    Some(dir) => files_in(&dir),
                    None => Vec::new(),
                },
            };
            run(&tx, &ctx, paths);
        });
    }
}

/// Ctrl+V. Copied files go through the normal path (same reasons for skipped files as a drop); a copied picture
/// (screenshot, Snipping Tool) becomes a PNG source with no path. Text and an empty clipboard give one line.
fn run_clipboard(tx: &Sender<Event>, ctx: &egui::Context) {
    let send = |event: Event| {
        let _ = tx.send(event);
        ctx.request_repaint();
    };
    let nothing = || send(Event::Stopped("Nothing to paste: copy files or a picture first.".into()));
    let Ok(mut board) = arboard::Clipboard::new() else {
        send(Event::Stopped("The clipboard could not be opened.".into()));
        return;
    };
    if let Ok(files) = board.get().file_list() {
        if !files.is_empty() {
            run(tx, ctx, expand(files));
            return;
        }
    }
    let Ok(image) = board.get().image() else {
        nothing();
        return;
    };
    drop(board);
    let name = format!("Pasted image {}.png", PASTE_N.fetch_add(1, Ordering::Relaxed));
    send(Event::Working(format!("Reading {name}...")));
    let mut png = Vec::new();
    let (w, h) = (image.width as u32, image.height as u32);
    let encoded = PngEncoder::new(&mut png).write_image(&image.bytes, w, h, ExtendedColorType::Rgba8);
    let id = SOURCE_ID.fetch_add(1, Ordering::Relaxed);
    let mut no_password = |_: &str, _: bool| None;
    let result = match encoded {
        Ok(()) => open::from_bytes(png, name.clone(), PathBuf::new(), Some(SystemTime::now()), id, &mut no_password),
        Err(_) => Err("the picture could not be read from the clipboard.".to_string()),
    };
    match result {
        Ok(source) => send(Event::Source(Arc::new(source))),
        Err(reason) => {
            send(Event::Done { problems: vec![format!("\"{name}\": {reason}")] });
            return;
        }
    }
    send(Event::Done { problems: Vec::new() });
}

fn run(tx: &Sender<Event>, ctx: &egui::Context, paths: Vec<PathBuf>) {
    let send = |event: Event| {
        let _ = tx.send(event);
        ctx.request_repaint();
    };
    let mut problems = Vec::new();
    for path in paths {
        let name = file_name(&path);
        send(Event::Working(format!("Reading {name}...")));
        let id = SOURCE_ID.fetch_add(1, Ordering::Relaxed);
        let mut ask = |name: &str, wrong: bool| -> Option<String> {
            let (reply, answer) = channel();
            send(Event::Password { name: name.to_string(), wrong, reply });
            // the window closing drops the sender: that counts as cancelled
            answer.recv().ok().flatten()
        };
        match open::open(&path, id, &mut ask) {
            Ok(source) => send(Event::Source(Arc::new(source))),
            Err(reason) => problems.push(format!("\"{name}\": {reason}")),
        }
    }
    send(Event::Done { problems });
}

/// The files directly inside `dir` (no subfolders), in file name order.
fn files_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_file() && known_type(p)).collect();
    files.sort_by(|a, b| natsort::compare(&file_name(a), &file_name(b)));
    files
}

/// The file types the dialog offers. Folders skip every other file (desktop.ini, notes) without a line each.
fn known_type(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(e.to_ascii_lowercase().as_str(), "pdf" | "jpg" | "jpeg" | "jpe" | "jfif" | "png" | "webp" | "gif" | "bmp" | "avif")
    })
}

/// Dropped folders are replaced by the files inside them (one level); files stay as they are.
fn expand(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.into_iter().flat_map(|p| if p.is_dir() { files_in(&p) } else { vec![p] }).collect()
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}
