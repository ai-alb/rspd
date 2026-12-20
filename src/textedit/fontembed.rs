//! E3a: the system font side of a text change. Reads a font file, maps the new text to glyphs (`skrifa`: cmap, advances),
//! lays it out (`typeset`) and cuts the font down to the glyphs used (`subsetter`). The subset has no cmap: the PDF font
//! must be a CID font, Identity-H, code = new glyph id (subsetter docs, 0.2.6). Not unit tested (needs a font file and
//! rustc 1.85): CI compiles it, the user tests it. Reviewed once at write time.

use std::collections::BTreeMap;
use std::path::PathBuf;

use skrifa::prelude::{FontRef, LocationRef, MetadataProvider, Size};

use super::apply::Job;
use super::typeset;

/// Font files tried in order, in `%WINDIR%\Fonts` (design.md E3).
const FILES: [&str; 3] = ["arial.ttf", "segoeui.ttf", "calibri.ttf"];

/// The font of a page's new texts: the subset file and what the PDF font objects need (all in 1/1000 em).
#[derive(Clone, Debug)]
pub struct EditFont {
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

/// The bytes of the first system font found.
pub fn system_font() -> Result<Vec<u8>, String> {
    let dir = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from).join("Fonts");
    FILES
        .iter()
        .find_map(|f| std::fs::read(dir.join(f)).ok())
        .ok_or_else(|| format!("No system font found in {} (tried {}).", dir.display(), FILES.join(", ")))
}

/// All `jobs` of a page in the font `data`: the content blocks (one after the other) and one font for all of them.
/// `Err` = why not (font unreadable or not TrueType, characters the font lacks, listed). No glyphs at all = no font.
pub fn embed_all(data: &[u8], jobs: &[Job]) -> Result<(Vec<u8>, Option<EditFont>), String> {
    // 0x00010000 or `true` = TrueType outlines; `OTTO` = CFF, which this writer does not embed yet
    if !(data.starts_with(&[0, 1, 0, 0]) || data.starts_with(b"true")) {
        return Err("The system font has no TrueType outlines.".to_owned());
    }
    let font = FontRef::new(data).map_err(|e| format!("The font cannot be read: {e}"))?;
    let m = font.metrics(Size::unscaled(), LocationRef::default());
    let upem = f64::from(m.units_per_em);
    if upem <= 0.0 {
        return Err("The font has no size unit.".to_owned());
    }
    let per = 1000.0 / upem;
    let charmap = font.charmap();
    let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());
    let mut remap = subsetter::GlyphRemapper::new();
    let (mut blocks, mut widths, mut unicode) = (Vec::new(), BTreeMap::new(), BTreeMap::new());
    for job in jobs {
        let laid = typeset::layout(&job.text, job.size, &job.colour, &job.m, job.at, job.width, job.align, |ch| {
            let gid = charmap.map(ch).filter(|g| g.to_u32() != 0)?;
            let old = u16::try_from(gid.to_u32()).ok()?;
            let adv = f64::from(metrics.advance_width(gid)?) * per;
            Some((remap.remap(old), adv))
        })?;
        blocks.extend_from_slice(&laid.content);
        widths.extend(laid.widths);
        for (code, ch) in laid.unicode {
            unicode.entry(code).or_insert(ch);
        }
    }
    if widths.is_empty() {
        return Ok((blocks, None));
    }
    let subset = subsetter::subset(data, 0, &remap).map_err(|e| format!("The font could not be cut down: {e:?}"))?;
    let bbox = m.bounds.map_or([0.0, f64::from(m.descent) * per, 1000.0, f64::from(m.ascent) * per], |b| {
        [f64::from(b.x_min) * per, f64::from(b.y_min) * per, f64::from(b.x_max) * per, f64::from(b.y_max) * per]
    });
    let font = EditFont {
        subset,
        widths,
        unicode,
        ascent: f64::from(m.ascent) * per,
        descent: f64::from(m.descent) * per,
        cap_height: m.cap_height.map_or(f64::from(m.ascent) * per * 0.9, |c| f64::from(c) * per),
        bbox,
    };
    Ok((blocks, Some(font)))
}
