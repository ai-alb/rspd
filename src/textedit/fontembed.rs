//! E3a: the system font side of a text change. Reads a font file, maps the new text to glyphs (`skrifa`: cmap, advances),
//! lays it out (`typeset`) and cuts the font down to the glyphs used (`subsetter`). The subset has no cmap: the PDF font
//! must be a CID font, Identity-H, code = new glyph id (subsetter docs, 0.2.6). Not unit tested (needs a font file and
//! rustc 1.85): CI compiles it, the user tests it. Reviewed once at write time.

use std::path::PathBuf;

use skrifa::prelude::{FontRef, LocationRef, MetadataProvider, Size};

use super::apply::Mat;
use super::typeset::{self, Laid};

/// Font files tried in order, in `%WINDIR%\Fonts` (design.md E3).
const FILES: [&str; 3] = ["arial.ttf", "segoeui.ttf", "calibri.ttf"];

/// New text ready for a page: its content block and the font subset it needs.
pub struct Embedded {
    pub laid: Laid,
    /// The subset font file (TrueType or CFF, no cmap).
    pub subset: Vec<u8>,
}

/// The bytes of the first system font found.
pub fn system_font() -> Result<Vec<u8>, String> {
    let dir = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from).join("Fonts");
    FILES
        .iter()
        .find_map(|f| std::fs::read(dir.join(f)).ok())
        .ok_or_else(|| format!("No system font found in {} (tried {}).", dir.display(), FILES.join(", ")))
}

/// `text` at `size` pt in the font `data`. See `typeset::layout` for `colour`, `m` and `origin`. `Err` = why not (font
/// unreadable, characters the font lacks, listed).
pub fn embed(data: &[u8], text: &str, size: f64, colour: &[u8], m: &Mat, origin: (f64, f64)) -> Result<Embedded, String> {
    let font = FontRef::new(data).map_err(|e| format!("The font cannot be read: {e}"))?;
    let upem = f64::from(font.metrics(Size::unscaled(), LocationRef::default()).units_per_em);
    if upem <= 0.0 {
        return Err("The font has no size unit.".to_owned());
    }
    let charmap = font.charmap();
    let metrics = font.glyph_metrics(Size::unscaled(), LocationRef::default());
    let mut remap = subsetter::GlyphRemapper::new();
    let laid = typeset::layout(text, size, colour, m, origin, |ch| {
        let gid = charmap.map(ch).filter(|g| g.to_u32() != 0)?;
        let old = u16::try_from(gid.to_u32()).ok()?;
        let adv = f64::from(metrics.advance_width(gid)?) * 1000.0 / upem;
        Some((remap.remap(old), adv))
    })?;
    let subset = subsetter::subset(data, 0, &remap).map_err(|e| format!("The font could not be cut down: {e:?}"))?;
    Ok(Embedded { laid, subset })
}
