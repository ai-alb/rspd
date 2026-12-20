//! R6b: a copy of a font dict whose `/Widths` and `/ToUnicode` no longer tell what a black box cut (PETS 2023 reads cut
//! words back from them). The cut codes get the missing width, and the new ToUnicode map holds only the codes the page
//! still draws. The font program (outlines) stays: the UI says so. Type0 fonts: only ToUnicode (their `/W` stays, R6b-3).

use std::fmt::Write as _;

use hayro::hayro_interpret::hayro_cmap::{BfString, CMap};
use hayro_syntax::object::{Array, Dict, Name as SrcName, Stream};
use pdf_writer::{Name, Ref};

use super::copier::{Alloc, Copier};
use super::sink::Sink;
use crate::textedit::FontCut;

/// bfchar entries per block (the CMap limit is 100).
const BLOCK: usize = 100;

/// A ToUnicode CMap of `entries` (code, text), codes `byte_len` bytes long (1 or 2).
pub fn cmap_text(entries: &[(u32, String)], byte_len: usize) -> String {
    let hex = if byte_len == 1 { 2 } else { 4 };
    let top = if byte_len == 1 { "FF" } else { "FFFF" };
    let mut s = String::from("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n");
    let _ = writeln!(s, "<{:0w$X}> <{top}>", 0, w = hex);
    s.push_str("endcodespacerange\n");
    for chunk in entries.chunks(BLOCK) {
        let _ = writeln!(s, "{} beginbfchar", chunk.len());
        for (code, text) in chunk {
            let _ = write!(s, "<{code:0w$X}> <", w = hex);
            for u in text.encode_utf16() {
                let _ = write!(s, "{u:04X}");
            }
            s.push_str(">\n");
        }
        s.push_str("endbfchar\n");
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s
}

/// `widths` (the entry of code `first` + index) with every code in `gone` set to `missing`.
pub fn scrub_widths(first: i64, widths: &[f32], gone: &[u32], missing: f32) -> Vec<f32> {
    widths.iter().enumerate().map(|(i, &w)| if gone.iter().any(|&c| i64::from(c) == first + i as i64) { missing } else { w }).collect()
}

/// Writes the scrubbed copy of `font` as a new object. `None` = nothing to scrub in this font (the caller keeps the
/// original) and nothing was written.
pub fn write(out: &mut Sink<'_>, alloc: &mut Alloc, copier: &mut Copier<'_>, font: &Dict<'_>, cut: &FontCut) -> Option<Ref> {
    let type0 = font.get::<SrcName<'_>>(b"Subtype").is_some_and(|n| &*n == b"Type0");
    // the new ToUnicode: the old map asked for each code the page still draws
    let tu = font.get::<Stream<'_>>(b"ToUnicode").and_then(|s| {
        let data = s.decoded_data().ok()?;
        let old = CMap::parse(&data, |_| None)?;
        let len = old.codespace_ranges().first().map_or(if type0 { 2 } else { 1 }, |r| usize::from(r.byte_len())).clamp(1, 2);
        let entries: Vec<(u32, String)> = cut
            .kept
            .iter()
            .filter_map(|&c| {
                old.lookup_bf_string(c).map(|b| {
                    (c, match b {
                        BfString::Char(ch) => ch.to_string(),
                        BfString::String(t) => t,
                    })
                })
            })
            .collect();
        Some(cmap_text(&entries, len))
    });
    let widths: Option<Vec<f32>> = if type0 {
        None
    } else {
        let first = font.get::<u32>(b"FirstChar");
        let list = font.get::<Array<'_>>(b"Widths");
        match (first, list) {
            (Some(first), Some(a)) => {
                let missing = font.get::<Dict<'_>>(b"FontDescriptor").and_then(|d| d.get::<f32>(b"MissingWidth")).unwrap_or(0.0);
                let ws: Vec<f32> = a.iter::<f32>().collect();
                Some(scrub_widths(i64::from(first), &ws, &cut.gone, missing))
            }
            _ => None,
        }
    };
    if tu.is_none() && widths.is_none() {
        return None;
    }
    let id = alloc.next();
    // the map is a stream: written before the font dict (the dict writer holds `out`)
    let tu_id = tu.map(|text| {
        let id = alloc.next();
        out.stream(id, text.as_bytes());
        id
    });
    let mut w = out.indirect(id).dict();
    for (key, value) in font.entries() {
        let k: &[u8] = &key;
        if k == b"Parent" || (tu_id.is_some() && k == b"ToUnicode") || (widths.is_some() && k == b"Widths") {
            continue;
        }
        copier.value(value, w.insert(Name(k)), alloc, 1);
    }
    if let Some(ws) = &widths {
        let mut a = w.insert(Name(b"Widths")).array();
        for v in ws {
            a.push().primitive(*v);
        }
    }
    if let Some(t) = tu_id {
        w.pair(Name(b"ToUnicode"), t);
    }
    Some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_of_gone_codes_reset() {
        let w = scrub_widths(65, &[10.0, 20.0, 30.0], &[66], 0.0);
        assert_eq!(w, vec![10.0, 0.0, 30.0]);
        assert_eq!(scrub_widths(65, &[10.0], &[200], 7.0), vec![10.0]);
    }

    #[test]
    fn cmap_has_only_given_codes() {
        let t = cmap_text(&[(0x41, "A".to_owned()), (0x63, "\u{1F600}".to_owned())], 1);
        assert!(t.contains("<00> <FF>"));
        assert!(t.contains("2 beginbfchar\n<41> <0041>\n<63> <D83DDE00>\n"));
        assert!(!t.contains("<42>"));
        assert!(cmap_text(&[], 2).contains("<0000> <FFFF>"));
    }
}
