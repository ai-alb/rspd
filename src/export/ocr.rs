//! Reads the text of pages without text, inside the app (design.md s65 slice C, s66d C2). Runs on the export thread
//! before the PDF is written: one worker thread loads the models, renders every wanted page (150 dpi, as shown: own
//! turn, crop and straightening applied) and reads it; the export thread counts the pages, sees Cancel at once and
//! gives up when a page takes too long (a graphics card that hangs, research s61k). The lines become the `TextSource`
//! the PDF writer uses. A missing runtime or model file is reported before the export starts (`find`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use super::ocr_engine::{Reader, RUNTIME_FILES};
use super::pdf::{self, Options};
use super::render;
use super::textlayer::{PageText, TextSource};
use crate::model::page::{Page, PageSrc};
use crate::model::source::SourceKind;
use crate::textedit::{paper_colour, to_points, PxBox};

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

/// A page that should get a text layer: a picture, or a PDF page without text of its own. PDF pages that are resized,
/// straightened or cropped get none (pdf.rs writes no layer for them), and pages with text keep theirs.
fn wants(page: &Page, o: &Options) -> bool {
    match &page.src {
        PageSrc::Blank { .. } => false,
        PageSrc::Image { .. } => true,
        PageSrc::Pdf { source, index } => {
            if page.skew != 0 || page.keep.is_some() || pdf::resizes(o) {
                return false;
            }
            let SourceKind::Pdf { pdf, .. } = &source.kind else { return false };
            pdf.pages().get(*index).is_some_and(|p| !super::orig::has_text(p))
        }
    }
}

/// What the worker tells the export thread.
enum Msg {
    /// One page is done: its key (page key, own turn) and its lines (`None` = no text found).
    Page((u64, u16), Option<PageText>),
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

/// One recognised line for the text tool (E6b): its box in points of the page as stored (top left origin, y down) and
/// the paper colour round it.
#[derive(Clone, Debug)]
pub struct ScanLine {
    pub at: (f64, f64),
    pub width: f64,
    pub height: f64,
    pub text: String,
    pub paper: [u8; 3],
}

/// Reads one page for the text tool, on the calling thread (E6b): the models load first, then the page is read as
/// the export reads it. Shares the one-reader guard with the export.
pub fn read_scan(cfg: &Cfg, page: &Page) -> Result<Vec<ScanLine>, String> {
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err("The OCR reader is busy. Wait a moment and try again.".to_owned());
    }
    let _free = Free;
    let reader = Reader::new(&cfg.dir, cfg.model == Model::Small, cfg.gpu)?;
    let img = render::make_rgb(page, 0, DPI)?;
    let (w, h) = (img.width() as usize, img.height() as usize);
    let lines = reader.read(&img)?;
    let (px, pt) = ((img.width() as f32, img.height() as f32), (f64::from(page.w), f64::from(page.h)));
    let raw = img.as_raw();
    Ok(lines
        .into_iter()
        .filter_map(|l| {
            let b = PxBox { x0: l.x0, y0: l.y0, x1: l.x1, y1: l.y1 };
            let p = to_points(b, px, pt)?;
            let paper = paper_colour(raw, w, h, b, 3).unwrap_or([255; 3]);
            Some(ScanLine { at: p.at, width: p.width, height: p.height, text: l.text, paper })
        })
        .collect())
}

/// The sentence that ends every failure of the text step.
const TAIL: &str = "Nothing was saved. Switch off the OCR option to export without it.";

/// Reads the text of the pages of `list` that need it. `progress(done, total)` counts the pages the reader has
/// finished. `Ok(None)` = no page needs a layer. `Err(pdf::CANCELLED)` when `cancel` was set (the worker stops after
/// the page it is on).
pub fn read(list: &[(Arc<Page>, u16)], o: &Options, cfg: &Cfg, cancel: &AtomicBool, progress: &mut dyn FnMut(usize, usize)) -> Result<Option<TextSource>, String> {
    // a duplicated page has the key of its original and the same picture, crop and straightening: read once (R62)
    let mut once: std::collections::HashSet<(u64, u16)> = std::collections::HashSet::new();
    let wanted: Vec<(Arc<Page>, u16)> = list.iter().filter(|(p, own)| wants(p, o) && once.insert((p.key, *own))).cloned().collect();
    if wanted.is_empty() {
        return Ok(None);
    }
    let total = wanted.len();
    progress(0, total);
    if BUSY.swap(true, Ordering::SeqCst) {
        return Err(format!("The OCR reader is still busy with the last export. Wait a moment and try again. {TAIL}"));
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
            .map_err(|e| format!("Could not start the OCR reader: {e}. {TAIL}"))?;
    }
    let mut found: HashMap<(u64, u16), PageText> = HashMap::new();
    let mut done = 0;
    let mut last = Instant::now();
    loop {
        let got = rx.recv_timeout(Duration::from_millis(150));
        match got {
            Ok(Msg::Page(key, text)) => {
                done += 1;
                last = Instant::now();
                progress(done, total);
                if let Some(t) = text {
                    found.insert(key, t);
                }
            }
            Ok(Msg::Done) => break,
            Ok(Msg::Failed(e)) => return Err(format!("The OCR step failed: {e} {TAIL}")),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err(format!("The OCR reader stopped without an answer. {TAIL}")),
        }
        if cancel.load(Ordering::Relaxed) {
            stop.store(true, Ordering::Relaxed);
            return Err(pdf::CANCELLED.to_owned());
        }
        if last.elapsed() > WAIT {
            stop.store(true, Ordering::Relaxed);
            return Err(format!("The OCR reader gave no answer for {} seconds (a stuck graphics card?). Try the processor only in Export settings. {TAIL}", WAIT.as_secs()));
        }
    }
    if found.is_empty() {
        return Ok(None);
    }
    Ok(Some(TextSource::new(move |page, own| found.get(&(page.key, own)).cloned())))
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
