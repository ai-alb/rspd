//! What the picture export needs from the settings: the sharpness choices, the options of one export, the size line
//! (html `fmt`, `dpi`, `q`, `pat`, `zipOpt`, 1459-1575). The settings themselves are in `ui/expopts.rs`;
//! the rules are in `export/imgs.rs`; the work is done by `export/imgjob.rs`.

use crate::export::imgs::{Dpi, Format};
use crate::settings::Prefs;

/// The sharpness choices in the list (html `#dpi`).
pub const DPIS: [(Dpi, &str); 8] = [
    (Dpi::Full, "Full size (the picture's own pixels)"),
    (Dpi::Auto, "Auto (long side about 2000 px)"),
    (Dpi::At(72), "72 DPI"),
    (Dpi::At(96), "96 DPI"),
    (Dpi::At(120), "120 DPI"),
    (Dpi::At(150), "150 DPI"),
    (Dpi::At(200), "200 DPI"),
    (Dpi::At(300), "300 DPI"),
];

/// The options of one picture export.
pub struct ImagesAsk {
    pub format: Format,
    pub dpi: Dpi,
    /// JPEG quality 50 to 100.
    pub quality: f32,
    /// The `{name}` of the pattern.
    pub name: String,
    pub pattern: String,
    /// One ZIP instead of a folder.
    pub zip: bool,
    /// Only the selected pages.
    pub selected_only: bool,
    pub selected: usize,
}

impl ImagesAsk {
    /// The options as remembered; the name does not start from a remembered one (html same).
    pub fn new(selected: usize, prefs: &Prefs) -> Self {
        Self {
            format: prefs.format,
            dpi: prefs.dpi,
            quality: prefs.quality,
            name: "combined".to_owned(),
            pattern: prefs.pattern.clone(),
            zip: prefs.zip,
            selected_only: selected > 0,
            selected,
        }
    }
}

/// What the settings show about the size (made by `app/imgest.rs`).
#[derive(Default)]
pub struct Info {
    /// `Size ≈ 3.2 MB`; empty while the facts of the pages are being read.
    pub size: String,
    /// Amber line: PNG much bigger than the originals.
    pub warn: String,
    /// Sample pages made so far, and how many there will be, while Measure runs.
    pub measuring: Option<(usize, usize)>,
    /// The figure comes from sample pages made with the current options.
    pub measured: bool,
    pub can_measure: bool,
}
