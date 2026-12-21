//! E3a: the system font side of a text change. Reads a font file, maps the new text to glyphs (`skrifa`: cmap, advances),
//! lays it out (`typeset`) and cuts the font down to the glyphs used (`subsetter`). The subset has no cmap: the PDF font
//! must be a CID font, Identity-H, code = new glyph id (subsetter docs, 0.2.6). Not unit tested (needs a font file and
//! rustc 1.85): CI compiles it, the user tests it. Reviewed once at write time.

use std::collections::BTreeMap;
use std::path::PathBuf;

use skrifa::prelude::{FontRef, LocationRef, MetadataProvider, Size};

use super::apply::Job;
use super::typeset;

/// Family names of the popup; index 0 = auto (the first of the system families below that has the style).
pub const FAMILY_NAMES: [&str; 6] = ["Auto", "Arial", "Segoe UI", "Calibri", "Times New Roman", "Courier New"];

/// Font files in `%WINDIR%\Fonts` per family 1.., by style (regular, bold, italic, bold italic).
const FILES: [[&str; 4]; 5] = [
    ["arial.ttf", "arialbd.ttf", "ariali.ttf", "arialbi.ttf"],
    ["segoeui.ttf", "segoeuib.ttf", "segoeuii.ttf", "segoeuiz.ttf"],
    ["calibri.ttf", "calibrib.ttf", "calibrii.ttf", "calibriz.ttf"],
    ["times.ttf", "timesbd.ttf", "timesi.ttf", "timesbi.ttf"],
    ["cour.ttf", "courbd.ttf", "couri.ttf", "courbi.ttf"],
];

/// The font of a page's new texts in one style: the subset file and what the PDF font objects need (all in 1/1000 em).
#[derive(Clone, Debug)]
pub struct EditFont {
    /// Resource name in the page's resources (`typeset::font_name`).
    pub name: String,
    /// Font key: family x 4 + style (0 regular, 1 bold, 2 italic, 3 bold italic).
    pub style: u8,
    /// The subset font file (TrueType, no cmap).
    pub subset: Vec<u8>,
    /// Per code (new glyph id): advance, for the `W` array.
    pub widths: BTreeMap<u16, f64>,
    /// Per code: its char, for the ToUnicode map.
    pub unicode: BTreeMap<u16, char>,
    pub ascent: f64,
    pub descent: f64,
    pub cap_height: f64,
    /// `[x min, y min, x max, y max]`.
    pub bbox: [f64; 4],
}

fn style_label(key: u8) -> String {
    let style = match key % 4 {
        1 => "bold",
        2 => "italic",
        3 => "bold italic",
        _ => "regular",
    };
    match FAMILY_NAMES.get(usize::from(key / 4)) {
        Some(f) if key >= 4 => format!("{style} {f}"),
        _ => style.to_owned(),
    }
}

/// The bytes of the system font of a key. Auto (family 0) takes the first of the first three families that has the style;
/// a chosen family without the style is refused (no fake slant or weight, no other family).
pub fn system_font(key: u8) -> Result<Vec<u8>, String> {
    let dir = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from).join("Fonts");
    let (family, k) = (usize::from(key / 4), usize::from(key % 4));
    let tried: &[[&str; 4]] = if family == 0 { &FILES[..3] } else { FILES.get(family - 1..family).unwrap_or(&[]) };
    tried.iter().find_map(|f| std::fs::read(dir.join(f[k])).ok()).ok_or_else(|| {
        let names: Vec<&str> = tried.iter().map(|f| f[k]).collect();
        format!("No {} system font found in {} (tried {}).", style_label(key), dir.display(), names.join(", "))
    })
}

/// Width of the longest line of `text` in `font`, in sizes: the same advances the export lays the lines out with.
pub fn text_width(font: &[u8], text: &str) -> Option<f64> {
    let font = FontRef::new(font).ok()?;
    let upem = f64::from(font.metrics(Size::unscaled(), LocationRef::default()).units_per_em);
    if upem <= 0.0 {
        return None;
    }
    let (charmap, metrics) = (font.charmap(), font.glyph_metrics(Size::unscaled(), LocationRef::default()));
    let advance = |c: char| charmap.map(if c == '\t' { ' ' } else { c }).and_then(|g| metrics.advance_width(g)).map_or(0.0, f64::from);
    Some(text.lines().map(|l| l.chars().map(advance).sum::<f64>()).fold(0.0, f64::max) / upem)
}

/// One style while the jobs are laid out: its font file and what the glyphs asked for.
struct Used {
    data: Vec<u8>,
    remap: subsetter::GlyphRemapper,
    widths: BTreeMap<u16, f64>,
    unicode: BTreeMap<u16, char>,
}

/// All `jobs` of a page: the content blocks (one after the other) and one font per style used (in style order).
/// `Err` = why not (font missing or not TrueType, characters the font lacks, listed). No glyphs at all = no font.
pub fn embed_all(jobs: &[Job]) -> Result<(Vec<u8>, Vec<EditFont>), String> {
    let mut used: BTreeMap<u8, Used> = BTreeMap::new();
    let mut blocks = Vec::new();
    for job in jobs {
        let style = job.style;
        if !used.contains_key(&style) {
            let data = system_font(style)?;
            // 0x00010000 or `true` = TrueType outlines; `OTTO` = CFF, which this writer does not embed yet
            if !(data.starts_with(&[0, 1, 0, 0]) || data.starts_with(b"true")) {
                return Err(format!("The {} system font has no TrueType outlines.", style_label(style)));
            }
            used.insert(style, Used { data, remap: subsetter::GlyphRemapper::new(), widths: BTreeMap::new(), unicode: BTreeMap::new() });
        }
        let Some(u) = used.get_mut(&style) else { continue };
        let font = FontRef::new(&u.data).map_err(|e| format!("The font cannot be read: {e}"))?;
        let m = font.metrics(Size::unscaled(), LocationRef::default());
        let upem = f64::from(m.units_per_em);
        if upem <= 0.0 {
            return Err("The font has no size unit.".to_owned());
        }
        let per = 1000.0 / upem;
        let charmap = font.charmap();
        let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());
        let remap = &mut u.remap;
        let laid = typeset::layout(&job.text, job.size, &job.colour, &job.m, (job.at.0, job.at.1 + job.drop), job.width, job.align, style, &job.tints, |ch| {
            let gid = charmap.map(ch).filter(|g| g.to_u32() != 0)?;
            let old = u16::try_from(gid.to_u32()).ok()?;
            let adv = f64::from(metrics.advance_width(gid)?) * per;
            Some((remap.remap(old), adv))
        })?;
        if let Some(c) = job.cover {
            blocks.extend_from_slice(&typeset::cover(&job.m, c, job.at, job.width, laid.rows, job.size));
        }
        blocks.extend_from_slice(&laid.content);
        u.widths.extend(laid.widths);
        for (code, ch) in laid.unicode {
            u.unicode.entry(code).or_insert(ch);
        }
    }
    let mut fonts = Vec::new();
    for (style, u) in used {
        if u.widths.is_empty() {
            continue;
        }
        let font = FontRef::new(&u.data).map_err(|e| format!("The font cannot be read: {e}"))?;
        let m = font.metrics(Size::unscaled(), LocationRef::default());
        let per = 1000.0 / f64::from(m.units_per_em);
        let subset = subsetter::subset(&u.data, 0, &u.remap).map_err(|e| format!("The font could not be cut down: {e:?}"))?;
        let bbox = m.bounds.map_or([0.0, f64::from(m.descent) * per, 1000.0, f64::from(m.ascent) * per], |b| {
            [f64::from(b.x_min) * per, f64::from(b.y_min) * per, f64::from(b.x_max) * per, f64::from(b.y_max) * per]
        });
        fonts.push(EditFont {
            name: typeset::font_name(style),
            style,
            subset,
            widths: u.widths,
            unicode: u.unicode,
            ascent: f64::from(m.ascent) * per,
            descent: f64::from(m.descent) * per,
            cap_height: m.cap_height.map_or(f64::from(m.ascent) * per * 0.9, |c| f64::from(c) * per),
            bbox,
        });
    }
    Ok((blocks, fonts))
}
