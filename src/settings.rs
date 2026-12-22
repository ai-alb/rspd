//! Remembered options (html `localStorage`, 441-575): `%APPDATA%\rspdf\settings.txt`, one `name = value` per line.
//! Only values that differ from the default are written; no such value = no file. Bad lines are skipped.

use std::path::PathBuf;

use crate::export::imgs::{Dpi, Format};
use crate::export::pdf::{Mode, Orient, Size};
use crate::ui::grid::{ZOOM_DEFAULT, ZOOM_MAX, ZOOM_MIN};
use crate::ui::images::DPIS;

/// Longest pattern text taken from the file.
const PATTERN_MAX: usize = 200;
/// Longest document info field (Export settings).
pub const META_MAX: usize = 500;

/// Everything that is remembered between runs.
#[derive(Clone, PartialEq, Debug)]
pub struct Prefs {
    /// Thumbnail card width.
    pub zoom: f32,
    /// Export settings, pictures: format, sharpness, quality 50 to 100, name pattern, ZIP instead of a folder.
    pub format: Format,
    pub dpi: Dpi,
    pub quality: f32,
    pub pattern: String,
    pub zip: bool,
    /// Export settings, PDF: picture page size, orientation, margin (0, 18 or 36 pt), picture data, JPEG quality 50 to 100.
    pub pdf_size: Size,
    pub pdf_orient: Orient,
    pub pdf_margin: u32,
    pub pdf_mode: Mode,
    pub pdf_quality: f32,
    /// Export settings, PDF: shrink the pictures of scan pages to this many pixels per inch (0 = off, 150, 200 or 300), and their JPEG quality 50 to 100.
    pub pdf_shrink: u32,
    pub shrink_quality: f32,
    /// Shrink scans as Text scan: text as a mask over a low resolution background (I14 S2).
    pub shrink_text: bool,
    /// Export settings, PDF: target size of a saved file in kB of 1000 bytes (0 = off).
    pub pdf_target: u32,
    /// Also put the pages of PDFs on pages of the chosen size (beyond html).
    pub pdf_fit: bool,
    /// Add a hidden text layer to pages without text (read inside the app, beyond html).
    pub pdf_ocr: bool,
    /// Text reading on the processor only (default: the graphics card, which falls back to the processor).
    pub ocr_cpu: bool,
    /// The medium text model (default: small).
    pub ocr_medium: bool,
    /// Html "Show original file type and size on pages".
    pub show_orig: bool,
    /// Preview: the side panel slides away from a zoomed page.
    pub pv_autohide: bool,
    /// The bottom bar exports pictures (format above) instead of one PDF.
    pub bar_images: bool,
    /// Export settings, PDF document info (I13): Title is per file, not saved. Empty = as before.
    pub meta_title: String,
    pub meta_author: String,
    pub meta_subject: String,
    pub meta_keywords: String,
    /// Write no document info at all.
    pub meta_strip: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { zoom: ZOOM_DEFAULT, format: Format::Jpeg, dpi: Dpi::Full, quality: 92.0, pattern: String::new(), zip: false, pdf_size: Size::FitA4, pdf_orient: Orient::Auto, pdf_margin: 18, pdf_mode: Mode::Original, pdf_quality: 92.0, pdf_shrink: 0, shrink_quality: 80.0, shrink_text: false, pdf_target: 0, pdf_fit: false, pdf_ocr: false, ocr_cpu: false, ocr_medium: false, show_orig: true, pv_autohide: false, bar_images: false, meta_title: String::new(), meta_author: String::new(), meta_subject: String::new(), meta_keywords: String::new(), meta_strip: false }
    }
}

fn format_word(f: Format) -> &'static str {
    match f {
        Format::Png => "png",
        Format::Jpeg => "jpeg",
        Format::Webp => "webp",
        Format::Originals => "originals",
    }
}

fn size_word(s: Size) -> &'static str {
    match s {
        Size::FitA4 => "fita4",
        Size::Fit => "fit",
        Size::A4 => "a4",
        Size::Letter => "letter",
        Size::IndianLegal => "legal",
    }
}

fn orient_word(o: Orient) -> &'static str {
    match o {
        Orient::Auto => "auto",
        Orient::Portrait => "portrait",
        Orient::Landscape => "landscape",
    }
}

fn dpi_word(d: Dpi) -> String {
    match d {
        Dpi::Full => "full".to_owned(),
        Dpi::Auto => "auto".to_owned(),
        Dpi::At(n) => n.to_string(),
    }
}

/// The file text: the lines that differ from the default, empty when none does.
pub fn to_text(p: &Prefs) -> String {
    let d = Prefs::default();
    let mut out = String::new();
    if p.zoom != d.zoom {
        out.push_str(&format!("zoom = {}\n", p.zoom));
    }
    if p.format != d.format {
        out.push_str(&format!("images_format = {}\n", format_word(p.format)));
    }
    if p.dpi != d.dpi {
        out.push_str(&format!("images_dpi = {}\n", dpi_word(p.dpi)));
    }
    if p.quality != d.quality {
        out.push_str(&format!("images_quality = {}\n", p.quality.round() as u32));
    }
    if p.pattern != d.pattern {
        out.push_str(&format!("images_pattern = {}\n", p.pattern));
    }
    if p.zip != d.zip {
        out.push_str(&format!("images_zip = {}\n", p.zip));
    }
    if p.pdf_size != d.pdf_size {
        out.push_str(&format!("pdf_size = {}\n", size_word(p.pdf_size)));
    }
    if p.pdf_orient != d.pdf_orient {
        out.push_str(&format!("pdf_orient = {}\n", orient_word(p.pdf_orient)));
    }
    if p.pdf_margin != d.pdf_margin {
        out.push_str(&format!("pdf_margin = {}\n", p.pdf_margin));
    }
    if p.pdf_mode != d.pdf_mode {
        out.push_str("pdf_mode = jpeg\n");
    }
    if p.pdf_quality != d.pdf_quality {
        out.push_str(&format!("pdf_quality = {}\n", p.pdf_quality.round() as u32));
    }
    if p.pdf_shrink != d.pdf_shrink {
        out.push_str(&format!("pdf_shrink = {}\n", p.pdf_shrink));
    }
    if p.shrink_quality != d.shrink_quality {
        out.push_str(&format!("shrink_quality = {}\n", p.shrink_quality.round() as u32));
    }
    if p.shrink_text != d.shrink_text {
        out.push_str(&format!("shrink_text = {}\n", p.shrink_text));
    }
    if p.pdf_target != d.pdf_target {
        out.push_str(&format!("pdf_target_kb = {}\n", p.pdf_target));
    }
    if p.pdf_fit != d.pdf_fit {
        out.push_str(&format!("pdf_fit = {}\n", p.pdf_fit));
    }
    if p.pdf_ocr != d.pdf_ocr {
        out.push_str(&format!("pdf_ocr = {}\n", p.pdf_ocr));
    }
    if p.ocr_cpu != d.ocr_cpu {
        out.push_str(&format!("ocr_cpu = {}\n", p.ocr_cpu));
    }
    if p.ocr_medium != d.ocr_medium {
        out.push_str(&format!("ocr_medium = {}\n", p.ocr_medium));
    }
    if p.show_orig != d.show_orig {
        out.push_str(&format!("show_original = {}\n", p.show_orig));
    }
    if p.pv_autohide != d.pv_autohide {
        out.push_str(&format!("pv_autohide = {}\n", p.pv_autohide));
    }
    if p.bar_images != d.bar_images {
        out.push_str(&format!("bar_images = {}\n", p.bar_images));
    }
    for (name, value) in [("meta_author", &p.meta_author), ("meta_subject", &p.meta_subject), ("meta_keywords", &p.meta_keywords)] {
        if !value.is_empty() {
            out.push_str(&format!("{name} = {value}\n"));
        }
    }
    if p.meta_strip {
        out.push_str("meta_strip = true\n");
    }
    out
}

/// Reads the file text. A line that is not `name = value`, an unknown name or a value out of range is skipped.
pub fn from_text(text: &str) -> Prefs {
    let mut p = Prefs::default();
    // a Notepad file starts with a BOM (R26)
    for line in text.trim_start_matches('\u{feff}').lines() {
        let Some((name, value)) = line.split_once('=') else { continue };
        let (name, value) = (name.trim(), value.trim());
        match name {
            "zoom" => {
                if let Ok(z) = value.parse::<f32>() {
                    if z.is_finite() && (ZOOM_MIN..=ZOOM_MAX).contains(&z) {
                        p.zoom = z;
                    }
                }
            }
            "images_format" => match value {
                "png" => p.format = Format::Png,
                "jpeg" => p.format = Format::Jpeg,
                "webp" => p.format = Format::Webp,
                "originals" => p.format = Format::Originals,
                _ => {}
            },
            "images_dpi" => {
                let dpi = match value {
                    "full" => Some(Dpi::Full),
                    "auto" => Some(Dpi::Auto),
                    _ => value.parse::<u32>().ok().map(Dpi::At),
                };
                if let Some(d) = dpi {
                    if DPIS.iter().any(|(listed, _)| *listed == d) {
                        p.dpi = d;
                    }
                }
            }
            "images_quality" => {
                if let Ok(q) = value.parse::<u32>() {
                    if (50..=100).contains(&q) {
                        p.quality = q as f32;
                    }
                }
            }
            "meta_author" | "meta_subject" | "meta_keywords" => {
                if value.chars().count() <= META_MAX {
                    match name {
                        "meta_author" => p.meta_author = value.to_owned(),
                        "meta_subject" => p.meta_subject = value.to_owned(),
                        _ => p.meta_keywords = value.to_owned(),
                    }
                }
            }
            "meta_strip" => p.meta_strip = value == "true",
            "images_pattern" => {
                if value.chars().count() <= PATTERN_MAX {
                    p.pattern = value.to_owned();
                }
            }
            "images_zip" => match value {
                "true" => p.zip = true,
                "false" => p.zip = false,
                _ => {}
            },
            "pdf_size" => match value {
                "fita4" => p.pdf_size = Size::FitA4,
                "fit" => p.pdf_size = Size::Fit,
                "a4" => p.pdf_size = Size::A4,
                "letter" => p.pdf_size = Size::Letter,
                "legal" => p.pdf_size = Size::IndianLegal,
                _ => {}
            },
            "pdf_orient" => match value {
                "auto" => p.pdf_orient = Orient::Auto,
                "portrait" => p.pdf_orient = Orient::Portrait,
                "landscape" => p.pdf_orient = Orient::Landscape,
                _ => {}
            },
            "pdf_margin" => match value {
                "0" => p.pdf_margin = 0,
                "18" => p.pdf_margin = 18,
                "36" => p.pdf_margin = 36,
                _ => {}
            },
            "pdf_mode" => match value {
                "jpeg" => p.pdf_mode = Mode::Jpeg,
                "original" => p.pdf_mode = Mode::Original,
                _ => {}
            },
            "pdf_fit" => match value {
                "true" => p.pdf_fit = true,
                "false" => p.pdf_fit = false,
                _ => {}
            },
            "pdf_ocr" => match value {
                "true" => p.pdf_ocr = true,
                "false" => p.pdf_ocr = false,
                _ => {}
            },
            "ocr_cpu" => match value {
                "true" => p.ocr_cpu = true,
                "false" => p.ocr_cpu = false,
                _ => {}
            },
            "ocr_medium" => match value {
                "true" => p.ocr_medium = true,
                "false" => p.ocr_medium = false,
                _ => {}
            },
            "show_original" => match value {
                "true" => p.show_orig = true,
                "false" => p.show_orig = false,
                _ => {}
            },
            "pv_autohide" => p.pv_autohide = value == "true",
            "bar_images" => match value {
                "true" => p.bar_images = true,
                "false" => p.bar_images = false,
                _ => {}
            },
            "pdf_shrink" => {
                if let Ok(n) = value.parse::<u32>() {
                    if matches!(n, 0 | 150 | 200 | 300) {
                        p.pdf_shrink = n;
                    }
                }
            }
            "pdf_target_kb" => {
                if let Ok(n) = value.parse::<u32>() {
                    if n <= crate::export::fit::MAX_KB {
                        p.pdf_target = n;
                    }
                }
            }
            "shrink_text" => match value {
                "true" => p.shrink_text = true,
                "false" => p.shrink_text = false,
                _ => {}
            },
            "shrink_quality" => {
                if let Ok(q) = value.parse::<u32>() {
                    if (50..=100).contains(&q) {
                        p.shrink_quality = q as f32;
                    }
                }
            }
            "pdf_quality" => {
                if let Ok(q) = value.parse::<u32>() {
                    if (50..=100).contains(&q) {
                        p.pdf_quality = q as f32;
                    }
                }
            }
            _ => {}
        }
    }
    p
}

pub(crate) fn dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("rspdf"))
}

/// The remembered options; the defaults when there is no file or it cannot be read.
pub fn load() -> Prefs {
    let Some(dir) = dir() else { return Prefs::default() };
    match std::fs::read_to_string(dir.join("settings.txt")) {
        Ok(text) => from_text(&text),
        Err(_) => Prefs::default(),
    }
}

/// Writes the file through `settings.txt.tmp` and a rename; removes it when nothing differs from the default.
pub fn save(p: &Prefs) -> Result<(), String> {
    let dir = dir().ok_or_else(|| "no APPDATA folder".to_owned())?;
    let file = dir.join("settings.txt");
    let text = to_text(p);
    if text.is_empty() {
        return match std::fs::remove_file(&file) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        };
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let tmp = dir.join("settings.txt.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &file).map_err(|e| e.to_string())
}
