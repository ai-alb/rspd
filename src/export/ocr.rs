//! Reads the text of pages without text, inside the app (design.md s65 slice C, s66d C2, s152). Three callers share one
//! store, so a page is read once: the OCR button of the main window, the open preview page, and the export (before the
//! PDF is written). One worker thread loads the models, renders every wanted page (150 dpi, as shown: own
//! turn applied) and reads it; the calling thread counts the pages, sees Cancel at once and
//! gives up when a page takes too long (a graphics card that hangs, research s61k). The lines become the `TextSource`
//! the PDF writer uses. A missing runtime or model file is reported before the export starts (`find`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use super::job::{Job, Outcome};
use super::ocr_engine::{Reader, RUNTIME_FILES};
use super::pdf::{self, Options};
use super::render;
use super::textlayer::{PageText, TextSource};
use crate::model::page::{Page, PageSrc};
use crate::model::source::SourceKind;

/// Sharpness of the pages that are read (design.md OCR engine: no gain at 300 dpi).
const DPI: u32 = 150;
/// Longest wait for the next page (the first wait includes loading the models).
const WAIT: Duration = Duration::from_secs(180);

/// Which models are loaded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Model {
    Small,
    Medium,
}

impl Model {
    fn word(self) -> &'static str {
        match self {
            Self::Small => "small",
            Self::Medium => "medium",
        }
    }
}

/// What the reader needs.
#[derive(Clone, Debug)]
pub struct Cfg {
    /// Folder with the runtime files and the models.
    dir: PathBuf,
    model: Model,
    /// DirectML when there is a card, else the processor (the engine falls back by itself).
    gpu: bool,
}

/// Names of the files `model` needs in the models folder.
pub(super) fn files_for(model: Model) -> Vec<String> {
    let w = model.word();
    let mut files: Vec<String> = RUNTIME_FILES.iter().map(|f| (*f).to_owned()).collect();
    files.push(format!("pp-ocrv6_{w}_det.onnx"));
    files.push(format!("pp-ocrv6_{w}_rec.onnx"));
    files.push("ppocrv6_dict.txt".to_owned());
    files
}

/// The files of `files` that are not in `dir`.
pub(super) fn missing(dir: &Path, files: &[String]) -> Vec<String> {
    files.iter().filter(|f| !dir.join(f).is_file()).cloned().collect()
}

/// The models folder in the app data (where downloads go) and the files `model` still lacks there.
pub fn lacking(model: Model) -> Option<(PathBuf, Vec<String>)> {
    let dir = crate::settings::dir()?.join("models");
    let lack = missing(&dir, &files_for(model));
    Some((dir, lack))
}

/// The folder with the runtime files and the models, or the reason (for the person) that they are not all there.
pub fn find(model: Model, gpu: bool) -> Result<Cfg, String> {
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let appdata = crate::settings::dir().map(|d| d.join("models"));
    // the folder in the app data comes first: it is where the files are put
    let mut candidates: Vec<PathBuf> = appdata.iter().cloned().collect();
    candidates.extend(exe_dir.map(|d| d.join("models")));
    let files = files_for(model);
    let mut best: Option<(PathBuf, Vec<String>)> = None;
    for dir in candidates {
        let lack = missing(&dir, &files);
        if lack.is_empty() {
            return Ok(Cfg { dir, model, gpu });
        }
        if best.as_ref().is_none_or(|(_, b)| lack.len() < b.len()) {
            best = Some((dir, lack));
        }
    }
    match best {
        Some((dir, lack)) => Err(format!("The OCR files are not complete in {}. Missing: {}.", dir.display(), lack.join(", "))),
        None => Err("There is no models folder for the OCR files.".to_owned()),
    }
}

/// `GPU`, `CPU` or `loading models`: what the reader in work (or the last one) runs on.
pub fn backend() -> &'static str {
    super::ocr_engine::backend()
}

/// A reading time for a label: `2.4 s`, `48 s`, `3 min 5 s`.
pub fn took(d: Duration) -> String {
    let secs = d.as_secs();
    if secs < 10 {
        format!("{:.1} s", d.as_secs_f32())
    } else if secs < 60 {
        format!("{secs} s")
    } else {
        format!("{} min {} s", secs / 60, secs % 60)
    }
}

/// A page is stored under its key (copies share it) and the turn it was read at.
type Key = (u64, u16);

/// What was read since the start (`None` = the page has no words). Page ids are never used twice.
static STORE: LazyLock<Mutex<HashMap<Key, Option<PageText>>>> = LazyLock::new(Mutex::default);

fn store() -> MutexGuard<'static, HashMap<Key, Option<PageText>>> {
    STORE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What was read from `page`, at the turn `own` if there is one, else at another turn: the turn it was read at and its lines.
pub fn stored(page: &Page, own: u16) -> Option<(u16, Option<PageText>)> {
    let all = store();
    [own % 360, 0, 90, 180, 270].into_iter().find_map(|turn| all.get(&(page.key, turn)).map(|t| (turn, t.clone())))
}

/// The text layer of an export without the OCR option: what was read already, at the turn the page has. A page with
/// text of its own gets none, even if the preview read it: the words would be there twice.
pub fn stored_source() -> TextSource {
    TextSource::new(|page, own| {
        let text = store().get(&(page.key, own)).cloned().flatten()?;
        needs(page).then_some(text)
    })
}

/// A page without text of its own: a picture, or a PDF page that holds none.
fn needs(page: &Page) -> bool {
    match &page.src {
        PageSrc::Blank { .. } => false,
        PageSrc::Image { .. } => true,
        PageSrc::Pdf { source, index } => {
            let SourceKind::Pdf { pdf, .. } = &source.kind else { return false };
            pdf.pages().get(*index).is_some_and(|p| !super::orig::has_text(p))
        }
    }
}

/// What the worker tells the export thread.
enum Msg {
    /// One page is done: its key (page key, own turn) and its lines (`None` = no text found).
    Page(Key, Option<PageText>),
    /// Every page is done.
    Done,
    /// The worker stopped with this reason.
    Failed(String),
}

/// Loads the models and reads `list` page by page. Stops when `stop` is set or the export thread is gone.
fn work(list: &[(Arc<Page>, u16)], cfg: &Cfg, stop: &AtomicBool, tx: &Sender<Msg>) {
    let run = crate::guard::run(|| -> Result<(), String> {
        let reader = Reader::new(&cfg.dir, cfg.model == Model::Small, cfg.gpu)?;
        for (page, own) in list {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            let img = render::make_rgb(page, *own, DPI)?;
            let (px_w, px_h) = (img.width() as f32, img.height() as f32);
            let lines = reader.read(&img)?;
            let text = (!lines.is_empty()).then_some(PageText { lines, px_w, px_h });
            if tx.send(Msg::Page((page.key, *own), text)).is_err() {
                return Ok(());
            }
        }
        Ok(())
    });
    let end = match run {
        Ok(Ok(())) => Msg::Done,
        Ok(Err(e)) => Msg::Failed(e),
        Err(panic) => Msg::Failed(format!("The OCR reader failed ({panic}).")),
    };
    let _ = tx.send(end);
}

/// A worker is alive (also one that was given up on after Cancel or a time-out and is still on its page): a second
/// one would load the models again, 4 GB of video memory twice.
static BUSY: AtomicBool = AtomicBool::new(false);

/// Clears `BUSY` when the worker thread ends, by whatever way.
struct Free;

impl Drop for Free {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::SeqCst);
    }
}

/// True while a reader is at work: a second one cannot start.
pub fn busy() -> bool {
    BUSY.load(Ordering::SeqCst)
}

/// Reads one page for the preview, on the calling thread, and stores it.
pub fn read_page(cfg: &Cfg, page: &Page, own: u16) -> Result<(u16, Option<PageText>), String> {
    if let Some(found) = stored(page, own) {
        return Ok(found);
    }
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err("The OCR reader is busy. Wait a moment and try again.".to_owned());
    }
    let _free = Free;
    let reader = Reader::new(&cfg.dir, cfg.model == Model::Small, cfg.gpu)?;
    let img = render::make_rgb(page, own, DPI)?;
    let (px_w, px_h) = (img.width() as f32, img.height() as f32);
    let lines = reader.read(&img)?;
    let text = (!lines.is_empty()).then_some(PageText { lines, px_w, px_h });
    store().insert((page.key, own), text.clone());
    Ok((own, text))
}

/// The sentence that ends every failure of the text step.
const TAIL: &str = "Nothing was saved. Switch off the OCR option to export without it.";

/// The pages of `list` still to be read: without text of their own, not in the store, copies once (R62).
fn unread(list: &[(Arc<Page>, u16)]) -> Vec<(Arc<Page>, u16)> {
    let mut once: std::collections::HashSet<Key> = std::collections::HashSet::new();
    list.iter().filter(|(p, own)| once.insert((p.key, *own)) && !store().contains_key(&(p.key, *own)) && needs(p)).cloned().collect()
}

/// True while the OCR button's run is at work.
static BACKGROUND: AtomicBool = AtomicBool::new(false);

/// Waits for another reader to finish: as long as the button's run lasts, else `WAIT` at most (a stuck reader is then
/// reported by `read_all`).
fn wait_free(cancel: &AtomicBool) -> Result<(), String> {
    let mut since = Instant::now();
    while busy() {
        if cancel.load(Ordering::Relaxed) {
            return Err(pdf::CANCELLED.to_owned());
        }
        if BACKGROUND.load(Ordering::SeqCst) {
            since = Instant::now();
        } else if since.elapsed() > WAIT {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Reads `wanted` on a worker thread and stores each page as it comes. `progress(done)` counts the pages finished.
/// `Err(pdf::CANCELLED)` when `cancel` was set (the worker stops after the page it is on).
fn read_all(wanted: Vec<(Arc<Page>, u16)>, cfg: &Cfg, cancel: &AtomicBool, progress: &mut dyn FnMut(usize)) -> Result<(), String> {
    if wanted.is_empty() {
        return Ok(());
    }
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err("The OCR reader is still busy. Wait a moment and try again.".to_owned());
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = channel::<Msg>();
    {
        let (cfg, stop) = (cfg.clone(), Arc::clone(&stop));
        let free = Free;
        thread::Builder::new()
            .name("text-reader".to_owned())
            .spawn(move || {
                let _free = free;
                work(&wanted, &cfg, &stop, &tx);
            })
            .map_err(|e| format!("Could not start the OCR reader: {e}."))?;
    }
    let mut done = 0;
    let mut last = Instant::now();
    loop {
        let got = rx.recv_timeout(Duration::from_millis(150));
        match got {
            Ok(Msg::Page(key, text)) => {
                done += 1;
                last = Instant::now();
                store().insert(key, text);
                progress(done);
            }
            Ok(Msg::Done) => return Ok(()),
            Ok(Msg::Failed(e)) => return Err(format!("The OCR step failed: {e}")),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("The OCR reader stopped without an answer.".to_owned()),
        }
        if cancel.load(Ordering::Relaxed) {
            stop.store(true, Ordering::Relaxed);
            return Err(pdf::CANCELLED.to_owned());
        }
        if last.elapsed() > WAIT {
            stop.store(true, Ordering::Relaxed);
            return Err(format!("The OCR reader gave no answer for {} seconds (a stuck graphics card?). Try the processor only in Export settings.", WAIT.as_secs()));
        }
    }
}

/// The text step of an export: reads the pages of `list` that need it. `progress(done, total)` counts the pages the
/// reader has finished. `Ok(None)` = no page gets a layer.
pub fn read(list: &[(Arc<Page>, u16)], o: &Options, cfg: &Cfg, cancel: &AtomicBool, progress: &mut dyn FnMut(usize, usize)) -> Result<Option<TextSource>, String> {
    // pdf.rs writes no layer for a resized PDF page
    let fits = |p: &Page| !(pdf::resizes(o) && matches!(p.src, PageSrc::Pdf { .. }));
    let list: Vec<(Arc<Page>, u16)> = list.iter().filter(|(p, _)| fits(p)).cloned().collect();
    // the button's run may hold the reader: what it reads is not read again
    if !unread(&list).is_empty() {
        wait_free(cancel)?;
    }
    let wanted = unread(&list);
    let total = wanted.len();
    if total > 0 {
        progress(0, total);
    }
    read_all(wanted, cfg, cancel, &mut |done| progress(done, total)).map_err(|e| if e == pdf::CANCELLED { e } else { format!("{e} {TAIL}") })?;
    let any = list.iter().any(|(p, own)| store().get(&(p.key, *own)).is_some_and(Option::is_some));
    Ok(any.then(stored_source))
}

/// The OCR button of the main window: reads every page of `list` that needs it, and times it.
pub fn start_all(list: Vec<(Arc<Page>, u16)>, cfg: Cfg, repaint: Arc<dyn Fn() + Send + Sync>) -> Job {
    let total = list.len();
    Job::spawn(total, "Reading text", repaint, move |done, cancel, repaint| {
        let began = Instant::now();
        // the preview may still be reading its page
        if wait_free(cancel).is_err() {
            return Outcome::Read { read: 0, want: total, secs: began.elapsed().as_secs(), cancelled: true };
        }
        let wanted = unread(&list);
        let (skipped, want) = (total - wanted.len(), wanted.len());
        done.store(skipped, Ordering::Relaxed);
        repaint();
        let mut read = 0;
        BACKGROUND.store(true, Ordering::SeqCst);
        let end = read_all(wanted, &cfg, cancel, &mut |n| {
            read = n;
            done.store(skipped + n, Ordering::Relaxed);
            repaint();
        });
        BACKGROUND.store(false, Ordering::SeqCst);
        let secs = began.elapsed().as_secs();
        match end {
            Ok(()) => Outcome::Read { read, want, secs, cancelled: false },
            Err(e) if e == pdf::CANCELLED => Outcome::Read { read, want, secs, cancelled: true },
            Err(e) => Outcome::Failed(e),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("rspdf-ocr-test-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn files_named_per_model() {
        let small = files_for(Model::Small);
        assert_eq!(small.len(), 6);
        assert!(small.contains(&"onnxruntime.dll".to_owned()));
        assert!(small.contains(&"pp-ocrv6_small_det.onnx".to_owned()));
        assert!(files_for(Model::Medium).contains(&"pp-ocrv6_medium_rec.onnx".to_owned()));
        assert!(!files_for(Model::Medium).contains(&"pp-ocrv6_small_rec.onnx".to_owned()));
    }

    #[test]
    fn missing_files_are_listed() {
        let dir = temp("missing");
        let files = files_for(Model::Small);
        assert_eq!(missing(&dir, &files).len(), files.len());
        std::fs::write(dir.join("DirectML.dll"), b"x").unwrap();
        std::fs::write(dir.join("ppocrv6_dict.txt"), b"x").unwrap();
        let lack = missing(&dir, &files);
        assert_eq!(lack.len(), files.len() - 2);
        assert!(!lack.contains(&"DirectML.dll".to_owned()));
        for f in &files {
            std::fs::write(dir.join(f), b"x").unwrap();
        }
        assert!(missing(&dir, &files).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
