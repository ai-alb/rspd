//! Remembered options (html `localStorage`, 441-575): `%APPDATA%\rspdf\settings.txt`, one `name = value` per line.
//! Only values that differ from the default are written; no such value = no file. Bad lines are skipped.

use std::path::PathBuf;

use crate::export::imgs::{Dpi, Format};
use crate::ui::grid::{ZOOM_DEFAULT, ZOOM_MAX, ZOOM_MIN};
use crate::ui::images::DPIS;

/// Longest pattern text taken from the file.
const PATTERN_MAX: usize = 200;

/// Everything that is remembered between runs.
#[derive(Clone, PartialEq, Debug)]
pub struct Prefs {
    /// Thumbnail card width.
    pub zoom: f32,
    /// Export images window: format, sharpness, quality 50 to 100, name pattern, ZIP instead of a folder.
    pub format: Format,
    pub dpi: Dpi,
    pub quality: f32,
    pub pattern: String,
    pub zip: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { zoom: ZOOM_DEFAULT, format: Format::Jpeg, dpi: Dpi::Full, quality: 92.0, pattern: String::new(), zip: false }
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
    out
}

/// Reads the file text. A line that is not `name = value`, an unknown name or a value out of range is skipped.
pub fn from_text(text: &str) -> Prefs {
    let mut p = Prefs::default();
    for line in text.lines() {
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
            _ => {}
        }
    }
    p
}

fn dir() -> Option<PathBuf> {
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
