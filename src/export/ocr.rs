//! Reads the text of pages without text with the helper exe `rstx.exe` (design.md s65, slice C). Runs on the export
//! thread before the PDF is written: every wanted page is rendered to a PNG (150 dpi, as shown: own turn, crop and
//! straightening applied) in a temp folder, the helper reads them all in one run, and its box files become the
//! `TextSource` the PDF writer uses. The app never links the OCR library; a missing helper or model is reported
//! before the export starts (`find`).

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::imgs::{Dpi, Format};
use super::pdf::{self, Options};
use super::render;
use super::textlayer::{parse_boxes, PageText, TextSource};
use crate::model::page::{Page, PageSrc};
use crate::model::source::SourceKind;

/// File name of the helper, next to the app.
const EXE: &str = "rstx.exe";
/// Sharpness of the pages the helper reads (design.md OCR engine: no gain at 300 dpi).
const DPI: u32 = 150;
/// Pages per helper run (keeps the command line short).
const CHUNK: usize = 1000;
/// `CREATE_NO_WINDOW`: no console window flashes up.
#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000;

/// Which models the helper loads.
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

/// What the helper run needs.
#[derive(Clone, Debug)]
pub struct Cfg {
    exe: PathBuf,
    models: PathBuf,
    model: Model,
    /// DirectML when there is a card, else the CPU (the helper falls back by itself).
    gpu: bool,
}

/// The helper and the model files, or the reason (for the person) that they are not there.
pub fn find(model: Model, gpu: bool) -> Result<Cfg, String> {
    let dir = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let exe = dir.as_ref().map(|d| d.join(EXE)).filter(|p| p.is_file()).ok_or_else(|| format!("{EXE} was not found next to the app."))?;
    let w = model.word();
    let files = [format!("pp-ocrv6_{w}_det.onnx"), format!("pp-ocrv6_{w}_rec.onnx"), "ppocrv6_dict.txt".to_owned()];
    let appdata = crate::settings::dir().map(|d| d.join("models"));
    let mut candidates: Vec<PathBuf> = dir.iter().map(|d| d.join("models")).collect();
    candidates.extend(appdata.clone());
    for models in candidates {
        if files.iter().all(|f| models.join(f).is_file()) {
            return Ok(Cfg { exe, models, model, gpu });
        }
    }
    Err(format!("The {w} text model files are not in {}.", appdata.map_or_else(|| "the models folder".to_owned(), |p| p.display().to_string())))
}

/// The temp folder goes away with this, on every way out.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<Self, String> {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = std::env::temp_dir().join(format!("rspdf-text-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(path.join("out")).map_err(|e| format!("Could not make a temp folder for the text step: {e}"))?;
        Ok(Self(path))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A page that should get a text layer: a picture, or a PDF page without text of its own. PDF pages that are resized
/// or straightened get none (pdf.rs writes no layer for them), and pages with text keep theirs.
fn wants(page: &Page, o: &Options) -> bool {
    match &page.src {
        PageSrc::Blank { .. } => false,
        PageSrc::Image { .. } => true,
        PageSrc::Pdf { source, index } => {
            if page.skew != 0 || pdf::resizes(o) {
                return false;
            }
            let SourceKind::Pdf { pdf, .. } = &source.kind else { return false };
            pdf.pages().get(*index).is_some_and(|p| !super::orig::has_text(p))
        }
    }
}

/// Width and height from the header of a PNG.
fn png_size(bytes: &[u8]) -> Option<(f32, f32)> {
    if bytes.len() < 24 || bytes[..8] != [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a] {
        return None;
    }
    let be = |at: usize| u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let (w, h) = (be(16), be(20));
    (w > 0 && h > 0).then_some((w as f32, h as f32))
}

/// `n` of a helper line `page n: ...`.
fn page_no(line: &str) -> Option<usize> {
    line.strip_prefix("page ")?.split(':').next()?.trim().parse().ok()
}

/// Reads the text of the pages of `list` that need it. `progress(done, total)` counts the pages the helper has
/// finished. `Ok(None)` = no page needs a layer. `Err(pdf::CANCELLED)` when `cancel` was set (the helper is stopped).
pub fn read(list: &[(Arc<Page>, u16)], o: &Options, cfg: &Cfg, cancel: &AtomicBool, progress: &mut dyn FnMut(usize, usize)) -> Result<Option<TextSource>, String> {
    let wanted: Vec<&(Arc<Page>, u16)> = list.iter().filter(|(p, _)| wants(p, o)).collect();
    if wanted.is_empty() {
        return Ok(None);
    }
    let tmp = TempDir::new()?;
    // the pictures of the pages, as shown
    let st = render::Settings { format: Format::Png, dpi: Dpi::At(DPI), quality: 90 };
    let mut sizes: Vec<(f32, f32)> = Vec::with_capacity(wanted.len());
    for (k, (page, own)) in wanted.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(pdf::CANCELLED.to_owned());
        }
        let made = render::make(page, *own, &st)?;
        let size = png_size(&made.bytes).ok_or_else(|| "A page picture for the text step was not a PNG.".to_owned())?;
        std::fs::write(tmp.0.join(format!("p{:04}.png", k + 1)), &made.bytes).map_err(|e| format!("Could not write a page for the text step: {e}"))?;
        sizes.push(size);
    }
    progress(0, wanted.len());
    let mut found: HashMap<(u64, u16), PageText> = HashMap::new();
    let total = wanted.len();
    for (c, chunk) in wanted.chunks(CHUNK).enumerate() {
        let start = c * CHUNK;
        // the helper names a page after its place in the run: out_p1 is the first picture of this run
        let names: Vec<String> = (0..chunk.len()).map(|i| format!("p{:04}.png", start + i + 1)).collect();
        run_helper(cfg, &tmp.0, &names, cancel, &mut |n| progress(start + n, total))?;
        for (i, (page, own)) in chunk.iter().enumerate() {
            let boxes = std::fs::read_to_string(tmp.0.join("out").join(format!("out_p{}_boxes.txt", i + 1))).unwrap_or_default();
            let lines = parse_boxes(&boxes);
            if !lines.is_empty() {
                let (px_w, px_h) = sizes[start + i];
                found.insert((page.id, *own), PageText { lines, px_w, px_h });
            }
        }
    }
    if found.is_empty() {
        return Ok(None);
    }
    Ok(Some(TextSource::new(move |page, own| found.get(&(page.id, own)).cloned())))
}

/// One helper run on `names` (files in `dir`); its box files land in `dir/out`. `step(n)` = pages finished.
fn run_helper(cfg: &Cfg, dir: &Path, names: &[String], cancel: &AtomicBool, step: &mut dyn FnMut(usize)) -> Result<(), String> {
    let err_path = dir.join("err.txt");
    let err = File::create(&err_path).map_err(|e| format!("Could not start {EXE}: {e}"))?;
    let mut cmd = Command::new(&cfg.exe);
    cmd.current_dir(dir)
        .arg("--models")
        .arg(&cfg.models)
        .arg("--size")
        .arg(cfg.model.word())
        .arg("--device")
        .arg(if cfg.gpu { "gpu" } else { "cpu" })
        .arg("--out")
        .arg("out")
        .args(names)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(err));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| format!("Could not start {EXE}: {e}"))?;
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("Could not read the output of {EXE}."));
    };
    // lines come from a thread, so a stop (Cancel) is seen at once and not after the next page
    let (tx, rx) = channel::<String>();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    loop {
        match rx.recv_timeout(Duration::from_millis(150)) {
            Ok(line) => {
                if let Some(n) = page_no(&line) {
                    step(n.min(names.len()));
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(pdf::CANCELLED.to_owned());
        }
    }
    let status = child.wait().map_err(|e| format!("{EXE} did not finish: {e}"))?;
    if status.success() {
        return Ok(());
    }
    let said = std::fs::read_to_string(&err_path).unwrap_or_default();
    let last = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no message");
    Err(format!("The text step failed ({EXE}: {last}). Nothing was saved. Switch off the text option to export without it."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_numbers_of_helper_lines() {
        assert_eq!(page_no("page 3: 0.29 s, 41 lines"), Some(3));
        assert_eq!(page_no("page 12: 1.00 s, 2 lines, CER raw 0.0 %"), Some(12));
        assert_eq!(page_no("model small gpu built in 0.80 s"), None);
        assert_eq!(page_no("  missed: a b"), None);
    }

    #[test]
    fn png_header_size() {
        let mut b = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, b'I', b'H', b'D', b'R'];
        b.extend_from_slice(&1240u32.to_be_bytes());
        b.extend_from_slice(&1754u32.to_be_bytes());
        assert_eq!(png_size(&b), Some((1240.0, 1754.0)));
        assert_eq!(png_size(&b[..20]), None);
        assert_eq!(png_size(b"not a png at all, but long enough"), None);
    }
}
