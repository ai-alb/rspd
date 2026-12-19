//! Dark theme: the colours and fonts of the html version.

use std::sync::Arc;

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Stroke};

pub const BG: Color32 = Color32::from_rgb(0x0e, 0x11, 0x16);
pub const SURF: Color32 = Color32::from_rgb(0x15, 0x1a, 0x21);
pub const SURF2: Color32 = Color32::from_rgb(0x1b, 0x22, 0x2b);
pub const LINE: Color32 = Color32::from_rgb(0x2a, 0x32, 0x3d);
pub const LINE2: Color32 = Color32::from_rgb(0x3a, 0x45, 0x53);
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
    fonts(ctx);
    ctx.all_styles_mut(|s| {
        s.interaction.selectable_labels = false;
        let v = &mut s.visuals;
        v.panel_fill = BG;
        v.window_fill = SURF2;
        v.extreme_bg_color = SURF2;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = ACCENT;
        // panel separator lines
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    });
}

/// Segoe UI from the Windows fonts folder; egui's own fonts stay as the fallback.
fn fonts(ctx: &egui::Context) {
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

    let mut plain = fallback.clone();
    if regular {
        plain.insert(0, "segoe".to_owned());
    }
    let mut strong = plain.clone();
    if bold {
        strong.insert(0, "segoe-semibold".to_owned());
    }
    defs.families.insert(FontFamily::Proportional, plain);
    // always registered: using an unknown family would panic
    defs.families.insert(FontFamily::Name(SEMIBOLD.into()), strong);
    ctx.set_fonts(defs);
}

/// A cheap check of a TrueType / OpenType file: known start, and every table the directory lists lies inside the file.
fn sfnt_ok(b: &[u8]) -> bool {
    if b.len() < 12 || !(b[..4] == [0, 1, 0, 0] || &b[..4] == b"OTTO" || &b[..4] == b"true") {
        return false;
    }
    let tables = usize::from(u16::from_be_bytes([b[4], b[5]]));
    if tables == 0 || b.len() < 12 + 16 * tables {
        return false;
    }
    (0..tables).all(|i| {
        let r = &b[12 + 16 * i..28 + 16 * i];
        let offset = u32::from_be_bytes([r[8], r[9], r[10], r[11]]) as usize;
        let length = u32::from_be_bytes([r[12], r[13], r[14], r[15]]) as usize;
        offset.checked_add(length).is_some_and(|end| end <= b.len())
    })
}
