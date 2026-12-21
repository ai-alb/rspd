//! The looks the person last chose in the Format text panel (v9.70): new text starts with them, also after a restart.
//! Kept in `%APPDATA%\rspdf\textstyle.txt`. Words of the page always show their own looks.

use std::sync::{Mutex, PoisonError};

use eframe::egui;

use crate::textedit::Align;

/// File name in the settings folder.
const FILE: &str = "textstyle.txt";

#[derive(Clone, PartialEq)]
pub(super) struct Style {
    /// Font family name (ids change when fonts are installed), empty = Auto.
    pub(super) family: String,
    pub(super) size: f32,
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) align: Align,
    /// Own colour, `None` = Auto.
    pub(super) rgb: Option<[u8; 3]>,
}

impl Default for Style {
    fn default() -> Self {
        Self { family: String::new(), size: 12.0, bold: false, italic: false, align: Align::Left, rgb: None }
    }
}

/// The style in memory (read from the file at first use) and whether the file is behind.
static LAST: Mutex<Option<(Style, bool)>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut (Style, bool)) -> T) -> T {
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    f(last.get_or_insert_with(|| (read(), false)))
}

fn read() -> Style {
    let text = crate::settings::dir().and_then(|d| std::fs::read_to_string(d.join(FILE)).ok());
    text.map_or_else(Style::default, |t| from_text(&t))
}

fn from_text(text: &str) -> Style {
    let mut s = Style::default();
    for line in text.trim_start_matches('\u{feff}').lines() {
        let Some((name, value)) = line.split_once('=') else { continue };
        let (name, value) = (name.trim(), value.trim());
        match name {
            "family" => s.family = value.to_owned(),
            "size" => {
                if let Some(n) = value.parse::<f32>().ok().filter(|n| (4.0..=400.0).contains(n)) {
                    s.size = n;
                }
            }
            "bold" => s.bold = value == "true",
            "italic" => s.italic = value == "true",
            "align" => {
                s.align = match value {
                    "centre" => Align::Centre,
                    "right" => Align::Right,
                    _ => Align::Left,
                }
            }
            "colour" => s.rgb = u32::from_str_radix(value, 16).ok().filter(|n| *n <= 0xff_ffff).map(|n| [(n >> 16) as u8, (n >> 8) as u8, n as u8]),
            _ => {}
        }
    }
    s
}

fn to_text(s: &Style) -> String {
    let align = match s.align {
        Align::Left => "left",
        Align::Centre => "centre",
        Align::Right => "right",
    };
    let mut out = format!("family = {}\nsize = {}\nbold = {}\nitalic = {}\nalign = {align}\n", s.family, s.size, s.bold, s.italic);
    if let Some([r, g, b]) = s.rgb {
        out.push_str(&format!("colour = {r:02x}{g:02x}{b:02x}\n"));
    }
    out
}

pub(super) fn last() -> Style {
    with(|l| l.0.clone())
}

/// Takes over what differs between the panel before and after a frame: only what the person changed.
pub(super) fn note(before: &Style, after: &Style) {
    if before == after {
        return;
    }
    with(|(s, behind)| {
        if after.family != before.family {
            s.family.clone_from(&after.family);
        }
        if after.size != before.size {
            s.size = after.size;
        }
        if after.bold != before.bold {
            s.bold = after.bold;
        }
        if after.italic != before.italic {
            s.italic = after.italic;
        }
        if after.align != before.align {
            s.align = after.align;
        }
        if after.rgb != before.rgb {
            s.rgb = after.rgb;
        }
        *behind = true;
    });
}

/// Writes the file once the pointer is up (a drag changes the size every frame). A failed write is tried again.
pub(super) fn flush(ctx: &egui::Context) {
    if ctx.input(|i| i.pointer.any_down()) {
        return;
    }
    with(|(s, behind)| {
        if !*behind {
            return;
        }
        let Some(dir) = crate::settings::dir() else { return };
        let tmp = dir.join("textstyle.txt.tmp");
        let written = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&tmp, to_text(s))).and_then(|()| std::fs::rename(&tmp, dir.join(FILE)));
        *behind = written.is_err();
    });
}

/// `Reset keys and settings`.
pub fn forget() {
    with(|l| *l = (Style::default(), false));
    if let Some(dir) = crate::settings::dir() {
        // no file is the usual case
        let _ = std::fs::remove_file(dir.join(FILE));
    }
}
