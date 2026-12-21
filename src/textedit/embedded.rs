//! Fonts inside the PDF (v9.72): when the named font is not installed, the copy in the file is used for retyped words,
//! as long as it has every letter (most are subsets). Kept in memory while the program runs, under family ids of their own.

use std::sync::{Mutex, PoisonError};

use hayro_syntax::object::{Array, Dict, Name, Stream};
use skrifa::prelude::{FontRef, MetadataProvider};

/// Family ids from here on are fonts of PDF files, not of the PC.
const BASE: u16 = 0x8000;
/// Fonts kept, and the largest one (a hostile file).
const MAX_FONTS: usize = 256;
const MAX_BYTES: usize = 32 * 1024 * 1024;

static KEPT: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

fn kept<T>(f: impl FnOnce(&mut Vec<Vec<u8>>) -> T) -> T {
    f(&mut KEPT.lock().unwrap_or_else(PoisonError::into_inner))
}

/// True for the family id of a font from a PDF.
pub fn is(family: u16) -> bool {
    family >= BASE
}

/// The font file of an id.
pub fn data(family: u16) -> Option<Vec<u8>> {
    let at = usize::from(family.checked_sub(BASE)?);
    kept(|k| k.get(at).cloned())
}

/// True when the font has a glyph for every letter of `text`.
pub fn covers(family: u16, text: &str) -> bool {
    let Some(data) = data(family) else { return false };
    let Ok(font) = FontRef::new(&data) else { return false };
    let map = font.charmap();
    text.chars().filter(|c| !c.is_control()).all(|c| map.map(c).is_some_and(|g| g.to_u32() != 0))
}

/// The id of the TrueType / OpenType file in the font dictionary `font`, 0 = none that can be used (Type 1, bare CFF,
/// no Unicode map).
pub fn register(font: &Dict<'_>) -> u16 {
    let Some(data) = file_of(font) else { return 0 };
    if data.len() > MAX_BYTES || !FontRef::new(&data).is_ok_and(|f| f.charmap().mappings().next().is_some()) {
        return 0;
    }
    kept(|k| {
        let at = k.iter().position(|d| *d == data).or_else(|| {
            (k.len() < MAX_FONTS).then(|| {
                k.push(data);
                k.len() - 1
            })
        });
        at.and_then(|at| u16::try_from(at).ok()).map_or(0, |at| BASE + at)
    })
}

fn file_of(font: &Dict<'_>) -> Option<Vec<u8>> {
    // a composite font keeps its descriptor one level down
    let below = font.get::<Array<'_>>(&b"DescendantFonts"[..]).and_then(|a| a.iter::<Dict<'_>>().next());
    let descriptor = below.as_ref().unwrap_or(font).get::<Dict<'_>>(&b"FontDescriptor"[..])?;
    let stream = descriptor.get::<Stream<'_>>(&b"FontFile2"[..]).or_else(|| {
        descriptor.get::<Stream<'_>>(&b"FontFile3"[..]).filter(|s| s.dict().get::<Name<'_>>(&b"Subtype"[..]).is_some_and(|n| &*n == b"OpenType"))
    })?;
    stream.decoded().ok().map(|d| d.to_vec())
}
