//! Dark theme: the colours and fonts of the html version.

use crate::textedit::FontFile;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke};

pub const BG: Color32 = Color32::from_rgb(0x0e, 0x11, 0x16);
pub const SURF: Color32 = Color32::from_rgb(0x15, 0x1a, 0x21);
pub const SURF2: Color32 = Color32::from_rgb(0x1b, 0x22, 0x2b);
pub const LINE: Color32 = Color32::from_rgb(0x2a, 0x32, 0x3d);
pub const LINE2: Color32 = Color32::from_rgb(0x3a, 0x45, 0x53);
/// Outline of everything that can be clicked: at least 3:1 on every surface (WCAG 2.2, 1.4.11; v9.78).
pub const EDGE: Color32 = Color32::from_rgb(0x6b, 0x77, 0x89);
/// Fill of a button under the pointer.
pub const SURF4: Color32 = Color32::from_rgb(0x31, 0x3c, 0x4b);
pub const TEXT: Color32 = Color32::from_rgb(0xe8, 0xeb, 0xf0);
pub const MUTED: Color32 = Color32::from_rgb(0x98, 0xa2, 0xb0);
pub const ACCENT: Color32 = Color32::from_rgb(0x25, 0x63, 0xeb);
pub const ACCENT_TEXT: Color32 = Color32::from_rgb(0x7a, 0xa7, 0xff);
pub const SURF3: Color32 = Color32::from_rgb(0x24, 0x2d, 0x38);
pub const ERR: Color32 = Color32::from_rgb(0xff, 0x8a, 0x85);
/// Amber of the html `--warn`.
pub const WARN: Color32 = Color32::from_rgb(0xf0, 0xb4, 0x55);

const SEMIBOLD: &str = "semibold";

/// `a` at `t` (0 to 1) over `b`, like the html's `color-mix(in srgb, a t%, b)`.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (f32::from(x) * t + f32::from(y) * (1.0 - t)).round() as u8;
    let (a, b) = (a.to_array(), b.to_array());
    Color32::from_rgb(f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2]))
}

/// The colour with this opacity (0 to 1).
pub fn fade(c: Color32, opacity: f32) -> Color32 {
    let [r, g, b, _] = c.to_array();
    Color32::from_rgba_unmultiplied(r, g, b, (opacity * 255.0).round() as u8)
}

pub fn regular(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    build_fonts(ctx, 0);
    ctx.all_styles_mut(|s| {
        s.interaction.selectable_labels = false;
        let v = &mut s.visuals;
        v.panel_fill = BG;
        v.window_fill = SURF2;
        v.extreme_bg_color = SURF2;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = ACCENT;
        // egui's own buttons (menus, small controls) get the same look
        for (w, fill, line) in [(&mut v.widgets.inactive, SURF3, EDGE), (&mut v.widgets.hovered, SURF4, ACCENT_TEXT), (&mut v.widgets.active, SURF2, ACCENT_TEXT)] {
            w.weak_bg_fill = fill;
            w.bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0, line);
        }
        // panel separator lines
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    });
}

// Scripts that Segoe UI and egui's fonts have no glyphs for (R60). Segoe UI itself covers Latin, Greek, Cyrillic,
// Armenian, Georgian, Hebrew and Arabic (Arabic letters stay unjoined: egui does no shaping).
const INDIC: u8 = 1;
const THAI: u8 = 2;
const CJK: u8 = 4;
const HANGUL: u8 = 8;

/// Scripts a source name asked for, and the ones whose fonts are loaded.
static WANT: AtomicU8 = AtomicU8::new(0);
static LOADED: AtomicU8 = AtomicU8::new(0);

/// The scripts of `text` that need a system font (bit set of `INDIC`, `THAI`, `CJK`, `HANGUL`).
fn scripts_of(text: &str) -> u8 {
    let mut s = 0;
    for c in text.chars() {
        s |= match c as u32 {
            0..=0x08ff => 0,
            0x0900..=0x0dff => INDIC,
            0x0e00..=0x0eff => THAI,
            0x1100..=0x11ff | 0x3130..=0x318f | 0xac00..=0xd7af => HANGUL,
            0x2e80..=0x30ff | 0x3100..=0x312f | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0xff00..=0xffef | 0x20000..=0x2fa1f => CJK,
            _ => 0,
        };
    }
    s
}

/// A new source name is coming: its scripts get their fonts at the next `sync_fonts`.
pub fn want_scripts(name: &str) {
    WANT.fetch_or(scripts_of(name), Ordering::Relaxed);
}

/// Once a frame: loads the system font of a script that a file name (`want_scripts`) or `typed` (the file name box)
/// needs and no loaded font has. Costs one pass over `typed` a frame; the fonts are read once per script.
pub fn sync_fonts(ctx: &egui::Context, typed: &str) {
    let want = WANT.load(Ordering::Relaxed) | scripts_of(typed);
    let have = LOADED.load(Ordering::Relaxed);
    if want & !have != 0 {
        // stored before the load: a missing font file is not tried again every frame
        LOADED.store(have | want, Ordering::Relaxed);
        build_fonts(ctx, have | want);
    }
}

/// The Windows fonts of a script, first file that is whole wins (the TrueType collections hold their first font).
fn script_files(bit: u8) -> &'static [&'static str] {
    match bit {
        INDIC => &["nirmala.ttf"],
        THAI => &["leelawui.ttf"],
        CJK => &["yugothr.ttc", "msyh.ttc", "msjh.ttc", "simsun.ttc", "meiryo.ttc"],
        _ => &["malgun.ttf"],
    }
}

/// Segoe UI from the Windows fonts folder, then egui's own fonts, then the system fonts of the scripts in `extra`.
fn build_fonts(ctx: &egui::Context, extra: u8) {
    let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    let dir = std::path::PathBuf::from(windows).join("Fonts");
    let mut defs = FontDefinitions::default();
    let fallback = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut add = |name: &str, file: &str| match std::fs::read(dir.join(file)) {
        // a damaged file would make egui panic when it builds the family: only whole TrueType / OpenType files go in
        Ok(bytes) if sfnt_ok(&bytes) => {
            defs.font_data.insert(name.to_owned(), Arc::new(FontData::from_owned(bytes)));
            true
        }
        _ => false,
    };
    let regular = add("segoe", "segoeui.ttf");
    let bold = add("segoe-semibold", "seguisb.ttf");

    let mut tail: Vec<String> = Vec::new();
    for bit in [INDIC, THAI, CJK, HANGUL] {
        if extra & bit == 0 {
            continue;
        }
        for file in script_files(bit) {
            if let Ok(bytes) = std::fs::read(dir.join(file)) {
                if sfnt_ok(&bytes) {
                    let name = format!("system-{bit}");
                    defs.font_data.insert(name.clone(), Arc::new(FontData::from_owned(bytes)));
                    tail.push(name);
                    break;
                }
            }
        }
    }

    let mut plain = fallback.clone();
    if regular {
        plain.insert(0, "segoe".to_owned());
    }
    let mut strong = plain.clone();
    if bold {
        strong.insert(0, "segoe-semibold".to_owned());
    }
    plain.extend(tail.iter().cloned());
    strong.extend(tail);
    // the Windows fonts of the words field of the text tool (`edit_font`), each in front of the proportional fallbacks
    for (key, bytes) in EDIT.lock().unwrap_or_else(PoisonError::into_inner).iter() {
        let Some(bytes) = bytes else { continue };
        let name = edit_name(*key);
        let mut data = FontData::from_owned(bytes.data.clone());
        data.index = bytes.index;
        defs.font_data.insert(name.clone(), Arc::new(data));
        let mut chain = plain.clone();
        chain.insert(0, name.clone());
        defs.families.insert(FontFamily::Name(name.as_str().into()), chain);
    }
    defs.families.insert(FontFamily::Proportional, plain);
    // always registered: using an unknown family would panic
    defs.families.insert(FontFamily::Name(SEMIBOLD.into()), strong);
    ctx.set_fonts(defs);
}

/// Most fonts of the words field held at once.
const EDIT_KEPT: usize = 12;

/// Windows font files read for the words field of the text tool (v9.35), by font key (family x 4 + bold + 2 x italic, as
/// `textedit::system_font`). `None` = missing or damaged: the field keeps the proportional font and is not tried again.
static EDIT: Mutex<Vec<(u32, Option<Arc<FontFile>>)>> = Mutex::new(Vec::new());

fn edit_name(key: u32) -> String {
    format!("edit-{key}")
}

/// The font of the words field for font key `key` at `size` screen points: the same Windows font file the export puts into
/// the PDF, so the letters typed are the letters of the page. The first call reads the file and loads it (the font works from
/// the next frame; the proportional font stands in until then and a repaint is asked).
pub fn edit_font(ctx: &egui::Context, key: u32, size: f32) -> FontId {
    let family = FontFamily::Name(edit_name(key).as_str().into());
    // using a family no font defines would panic: only a family egui already holds is used
    if ctx.fonts(|f| f.definitions().families.contains_key(&family)) {
        return FontId::new(size, family);
    }
    let state = EDIT.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|(k, _)| *k == key).map(|(_, b)| b.is_some());
    match state {
        // asked before, the font is on its way
        Some(true) => ctx.request_repaint(),
        // failed before: no retry
        Some(false) => {}
        None => {
            let bytes = crate::textedit::system_font(key).ok().filter(|f| face_ok(&f.data, f.index)).map(Arc::new);
            let found = bytes.is_some();
            {
                let mut held = EDIT.lock().unwrap_or_else(PoisonError::into_inner);
                held.push((key, bytes));
                // the wheel over the font box walks through many fonts: only the last ones stay in memory (v9.68)
                let over = held.len().saturating_sub(EDIT_KEPT);
                held.drain(..over);
            }
            if found {
                build_fonts(ctx, LOADED.load(Ordering::Relaxed));
                ctx.request_repaint();
            }
        }
    }
    FontId::proportional(size)
}

/// The file of the words field's font `key`, once `edit_font` has read it.
pub fn edit_bytes(key: u32) -> Option<Arc<FontFile>> {
    EDIT.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|(k, _)| *k == key).and_then(|(_, b)| b.clone())
}

/// A cheap check of a TrueType / OpenType file, or of the first font of a collection (`ttcf`): known start, and every
/// table the directory lists lies inside the file.
fn sfnt_ok(b: &[u8]) -> bool {
    if b.len() >= 16 && &b[..4] == b"ttcf" {
        let count = u32::from_be_bytes([b[8], b[9], b[10], b[11]]);
        let first = u32::from_be_bytes([b[12], b[13], b[14], b[15]]) as usize;
        return count > 0 && sfnt_ok_at(b, first);
    }
    sfnt_ok_at(b, 0)
}

/// `sfnt_ok` for face `index` of a file.
fn face_ok(b: &[u8], index: u32) -> bool {
    if !b.starts_with(b"ttcf") {
        return index == 0 && sfnt_ok_at(b, 0);
    }
    let at = 12 + 4 * index as usize;
    let count = b.get(8..12).map_or(0, |c| u32::from_be_bytes([c[0], c[1], c[2], c[3]]));
    index < count && b.get(at..at + 4).is_some_and(|o| sfnt_ok_at(b, u32::from_be_bytes([o[0], o[1], o[2], o[3]]) as usize))
}

/// The font whose table directory starts at `start`.
fn sfnt_ok_at(b: &[u8], start: usize) -> bool {
    let Some(h) = start.checked_add(12).filter(|end| *end <= b.len()).map(|_| &b[start..]) else { return false };
    if !(h[..4] == [0, 1, 0, 0] || &h[..4] == b"OTTO" || &h[..4] == b"true") {
        return false;
    }
    let tables = usize::from(u16::from_be_bytes([h[4], h[5]]));
    if tables == 0 || h.len() < 12 + 16 * tables {
        return false;
    }
    (0..tables).all(|i| {
        let r = &h[12 + 16 * i..28 + 16 * i];
        let offset = u32::from_be_bytes([r[8], r[9], r[10], r[11]]) as usize;
        let length = u32::from_be_bytes([r[12], r[13], r[14], r[15]]) as usize;
        offset.checked_add(length).is_some_and(|end| end <= b.len())
    })
}
