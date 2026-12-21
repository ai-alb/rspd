//! E3a: the installed font side of a text change. Reads a font file, maps the new text to glyphs (`skrifa`: cmap, advances),
//! lays it out (`typeset`) and cuts the font down to the glyphs used (`subsetter`). The subset has no cmap: the PDF font
//! must be a CID font, Identity-H, code = new glyph id (subsetter docs, 0.2.6). Not unit tested (needs a font file and
//! rustc 1.85): CI compiles it, the user tests it. Reviewed once at write time.

use std::collections::BTreeMap;

use skrifa::prelude::{FontRef, LocationRef, MetadataProvider, Size};

use super::apply::Job;
use super::{catalog, embedded, typeset};

/// Families tried for `Auto` (family 0): the first that has the style.
const AUTO: [&str; 3] = ["Arial", "Segoe UI", "Calibri"];

/// A font file and the face in it.
#[derive(Clone, Debug)]
pub struct FontFile {
    pub data: Vec<u8>,
    pub index: u32,
}

/// The font of a page's new texts in one style: the subset file and what the PDF font objects need (all in 1/1000 em).
#[derive(Clone, Debug)]
pub struct EditFont {
    /// Resource name in the page's resources (`typeset::font_name`).
    pub name: String,
    /// Font key: family x 4 + style (0 regular, 1 bold, 2 italic, 3 bold italic).
    pub style: u32,
    /// The subset font file (TrueType, or OpenType with CFF outlines; no cmap).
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

fn style_label(key: u32) -> String {
    let style = match key % 4 {
        1 => "bold",
        2 => "italic",
        3 => "bold italic",
        _ => "regular",
    };
    match u16::try_from(key / 4).ok().and_then(|f| catalog::get().family_name(f)) {
        Some(f) => format!("{style} {f}"),
        None => style.to_owned(),
    }
}

/// The installed font of a key. Auto (family 0) takes the first of `AUTO` that has the style; a chosen family without
/// the style is refused (no fake slant or weight, no other family).
pub fn system_font(key: u32) -> Result<FontFile, String> {
    // the font of a PDF is one face: the style bits say nothing
    if let Ok(family) = u16::try_from(key / 4) {
        if embedded::is(family) {
            let data = embedded::data(family).ok_or("The font of the PDF is no longer held. Open the words again.")?;
            return Ok(FontFile { data, index: 0 });
        }
    }
    let all = catalog::get();
    let (bold, italic) = (key & 1 != 0, key & 2 != 0);
    let face = match u16::try_from(key / 4) {
        Ok(0) => AUTO.iter().find_map(|n| all.face(all.family_id(n)?, bold, italic)),
        Ok(family) => all.face(family, bold, italic),
        Err(_) => None,
    };
    let face = face.ok_or_else(|| format!("No {} font is installed on this PC.", style_label(key)))?;
    let data = std::fs::read(&face.path).map_err(|e| format!("The font {} could not be read: {e}", face.path.display()))?;
    Ok(FontFile { data, index: face.index })
}

/// Advance of a char in sizes; 0 for a char the font lacks.
fn advances<'a>(font: &FontRef<'a>) -> Option<impl Fn(char) -> f64 + 'a> {
    let upem = f64::from(font.metrics(Size::unscaled(), LocationRef::default()).units_per_em);
    if upem <= 0.0 {
        return None;
    }
    let (charmap, metrics) = (font.charmap(), font.glyph_metrics(Size::unscaled(), LocationRef::default()));
    Some(move |c: char| charmap.map(if c == '\t' { ' ' } else { c }).and_then(|g| metrics.advance_width(g)).map_or(0.0, f64::from) / upem)
}

/// Where the lines of `text` really lie in a box `width` points wide: `(left from the box, width, height)` in points,
/// with the wrap and the advances of the export (v9.61: the outline of retyped words).
pub fn extent(key: u32, text: &str, size: f64, width: f64, align: typeset::Align) -> Option<(f64, f64, f64)> {
    let file = system_font(key).ok()?;
    let font = FontRef::from_index(&file.data, file.index).ok()?;
    let advance = advances(&font)?;
    let (x, w, rows) = typeset::extent(text, size, width, align, |c| advance(c) * 1000.0);
    Some((x, w, rows.max(1) as f64 * typeset::LINE_STEP * size))
}

/// Width of the longest line of `text` in `font`, in sizes: the same advances the export lays the lines out with.
pub fn text_width(font: &FontFile, text: &str) -> Option<f64> {
    let font = FontRef::from_index(&font.data, font.index).ok()?;
    let advance = advances(&font)?;
    Some(text.lines().map(|l| l.chars().map(&advance).sum::<f64>()).fold(0.0, f64::max))
}

/// One style while the jobs are laid out: its font file and what the glyphs asked for.
struct Used {
    file: FontFile,
    remap: subsetter::GlyphRemapper,
    widths: BTreeMap<u16, f64>,
    unicode: BTreeMap<u16, char>,
}

/// All `jobs` of a page: the content blocks (one after the other) and one font per style used (in style order).
/// `Err` = why not (font missing or not TrueType, characters the font lacks, listed). No glyphs at all = no font.
pub fn embed_all(jobs: &[Job]) -> Result<(Vec<u8>, Vec<EditFont>), String> {
    let mut used: BTreeMap<u32, Used> = BTreeMap::new();
    let mut blocks = Vec::new();
    for job in jobs {
        let style = job.style;
        if !used.contains_key(&style) {
            let file = system_font(style)?;
            used.insert(style, Used { file, remap: subsetter::GlyphRemapper::new(), widths: BTreeMap::new(), unicode: BTreeMap::new() });
        }
        let Some(u) = used.get_mut(&style) else { continue };
        let font = FontRef::from_index(&u.file.data, u.file.index).map_err(|e| format!("The font cannot be read: {e}"))?;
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
        let font = FontRef::from_index(&u.file.data, u.file.index).map_err(|e| format!("The font cannot be read: {e}"))?;
        let m = font.metrics(Size::unscaled(), LocationRef::default());
        let per = 1000.0 / f64::from(m.units_per_em);
        let subset = subsetter::subset(&u.file.data, u.file.index, &u.remap)
            .map_err(|e| format!("The {} font cannot be put into the file ({e:?}). Choose another font.", style_label(style)))?;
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
