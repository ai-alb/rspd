//! The text reader inside the app (design.md s66d): PP-OCRv6 models run by ONNX Runtime through `oar-ocr`. The runtime
//! is not linked: `onnxruntime.dll` (Microsoft DirectML build) is loaded from the models folder the first time text is
//! read, so the app starts on every PC without it. Runs on the thread of the caller; `ocr.rs` keeps it off the UI
//! and export threads.

use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

use image::RgbImage;
use oar_ocr::core::config::{OrtExecutionProvider, OrtSessionConfig};
use oar_ocr::oarocr::{OAROCRBuilder, OAROCR};

use super::ocr_order::{reading_order, Line};
use super::textlayer::TextLine;

/// The runtime files that must sit in the models folder: the runtime itself, the DirectML library it uses and the
/// provider helper (preloaded by full path, so Windows does not look for them next to the exe).
pub const RUNTIME_FILES: [&str; 3] = ["onnxruntime.dll", "DirectML.dll", "onnxruntime_providers_shared.dll"];

/// Video memory the card may use for the models (GTX 1650 Super, 4 GB: small model needs 3.7 GB at 150 dpi, research s61l).
const GPU_BUDGET: usize = 4 * 1024 * 1024 * 1024;

/// Result of loading the runtime, kept for the whole run of the app: the library can be loaded once per process.
static RUNTIME: OnceLock<Result<(), String>> = OnceLock::new();

/// Loads the runtime from `dir` (once per process). Needs all `RUNTIME_FILES`; `ocr::find` has checked them.
pub fn init_runtime(dir: &Path) -> Result<(), String> {
    RUNTIME.get_or_init(|| load_runtime(dir)).clone()
}

fn load_runtime(dir: &Path) -> Result<(), String> {
    // the helper libraries first, by full path: once they are loaded, `onnxruntime.dll` finds them by name
    for name in &RUNTIME_FILES[1..] {
        ort::util::preload_dylib(dir.join(name)).map_err(|e| format!("Could not load {name} from {}: {e}", dir.display()))?;
    }
    // loads onnxruntime.dll and keeps it for every later ort call; the environment itself is made by oar-ocr
    ort::init_from(dir.join(RUNTIME_FILES[0]))
        .map(drop)
        .map_err(|e| format!("Could not load {} from {}: {e}. The Microsoft Visual C++ runtime may be missing. After installing it, close the app and open it again.", RUNTIME_FILES[0], dir.display()))
}

/// What the models loaded last run on: 0 not loaded yet, 1 the card, 2 the processor.
static BACKEND: AtomicU8 = AtomicU8::new(0);

/// The same in words, for the progress labels.
pub fn backend() -> &'static str {
    match BACKEND.load(Ordering::Relaxed) {
        1 => "GPU",
        2 => "CPU",
        _ => "loading models",
    }
}

/// Models loaded, ready to read pages.
pub struct Reader {
    engine: OAROCR,
}

impl Reader {
    /// Loads the runtime (first time) and the models of one size from `dir`. `gpu`: DirectML first, the processor
    /// when the card cannot be used.
    pub fn new(dir: &Path, small: bool, gpu: bool) -> Result<Self, String> {
        BACKEND.store(0, Ordering::Relaxed);
        init_runtime(dir)?;
        let w = if small { "small" } else { "medium" };
        let det = dir.join(format!("pp-ocrv6_{w}_det.onnx"));
        let rec = dir.join(format!("pp-ocrv6_{w}_rec.onnx"));
        let dict = dir.join("ppocrv6_dict.txt");
        let mut builder = OAROCRBuilder::new(&det, &rec, &dict);
        let mut card = false;
        if gpu {
            // resolved here, as the builder would: what is left in the list is what the models run on
            let session = OrtSessionConfig::auto().resolve_auto();
            card = session.get_execution_providers().iter().any(|p| matches!(p, OrtExecutionProvider::DirectML { .. }));
            builder = builder.ort_session(session).gpu_memory_budget(GPU_BUDGET);
        }
        let engine = builder.build().map_err(|e| format!("The {w} OCR models could not be loaded: {e}"))?;
        BACKEND.store(if card { 1 } else { 2 }, Ordering::Relaxed);
        Ok(Self { engine })
    }

    /// The text lines of one page picture, in reading order, boxes in its pixels.
    pub fn read(&self, img: &RgbImage) -> Result<Vec<TextLine>, String> {
        let res = self.engine.predict(std::slice::from_ref(img)).map_err(|e| format!("The page could not be read: {e}"))?;
        let Some(page) = res.first() else { return Ok(Vec::new()) };
        let mut texts: Vec<String> = Vec::new();
        let mut boxes: Vec<Line> = Vec::new();
        for r in &page.text_regions {
            let Some(text) = &r.text else { continue };
            let b = &r.bounding_box;
            let line = Line { x0: b.x_min(), y0: b.y_min(), x1: b.x_max(), y1: b.y_max() };
            // a box that is not a number or a line without letters is of no use to the layer
            if ![line.x0, line.y0, line.x1, line.y1].iter().all(|v| v.is_finite()) || text.trim().is_empty() {
                continue;
            }
            texts.push(text.to_string());
            boxes.push(line);
        }
        let order = reading_order(&boxes, img.width() as f32);
        Ok(order
            .into_iter()
            .filter_map(|i| {
                let (b, text) = (boxes.get(i)?, texts.get(i)?);
                Some(TextLine { x0: b.x0, y0: b.y0, x1: b.x1, y1: b.y1, text: text.clone() })
            })
            .collect())
    }
}
