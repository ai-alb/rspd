//! R6b: a copy of a font dict whose `/Widths` and `/ToUnicode` no longer tell what a black box cut (PETS 2023 reads cut
//! words back from them). The cut codes get the missing width, and the new ToUnicode map holds only the codes the page
//! still draws. The font program (outlines) stays: the UI says so. Type0 fonts with Identity-H / Identity-V (code = CID): `/W` of the
//! descendant is rewritten too (R6b-3); other encodings with a CMap (predefined or embedded) and codes of one length (1 or 2 bytes) go through the
//! CMap to CIDs (R6b-4); a mixed length keeps its `/W`.

use std::fmt::Write as _;

use std::collections::BTreeSet;

use hayro::hayro_interpret::hayro_cmap::{load_embedded, BfString, CMap, CMapName};
use hayro_syntax::object::{Array, Dict, MaybeRef, Name as SrcName, Object, Stream};
use pdf_writer::{Name, Ref};

use super::cidw::{self, W};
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

/// A CID in `/W`: a whole number 0..=65535.
fn cid(f: f32) -> Option<u32> {
    (f.is_finite() && (0.0..=65535.0).contains(&f) && f.fract() == 0.0).then_some(f as u32)
}

/// The `/W` array of a CID font. `None` on anything unusual (indirect items, bad numbers): the caller keeps the original.
fn parse_w(a: &Array<'_>) -> Option<Vec<W>> {
    let num = |m: Option<MaybeRef<Object<'_>>>| match m? {
        MaybeRef::NotRef(Object::Number(n)) => Some(n.as_f32()),
        _ => None,
    };
    let mut it = a.raw_iter();
    let mut out = Vec::new();
    while let Some(first) = it.next() {
        let c = cid(num(Some(first))?)?;
        match it.next()? {
            MaybeRef::NotRef(Object::Array(list)) => {
                let ws = list.raw_iter().map(|m| num(Some(m))).collect::<Option<Vec<f32>>>()?;
                out.push(W::List(c, ws));
            }
            MaybeRef::NotRef(Object::Number(n)) => {
                let end = cid(n.as_f32())?;
                if end < c {
                    return None;
                }
                out.push(W::Range(c, end, num(it.next())?));
            }
            _ => return None,
        }
    }
    Some(out)
}

fn write_w(mut a: pdf_writer::Array<'_>, w: &[W]) {
    for e in w {
        match e {
            W::List(c, ws) => {
                a.push().primitive(*c as i32);
                let mut l = a.push().array();
                for x in ws {
                    l.push().primitive(*x);
                }
            }
            W::Range(x, y, v) => {
                a.push().primitive(*x as i32);
                a.push().primitive(*y as i32);
                a.push().primitive(*v);
            }
        }
    }
}

/// The CIDs of `cut.gone` for a Type0 font whose `/Encoding` is a CMap (name or stream) with codes of one length (R6b-4).
/// A CID that a code the page still draws maps to stays. `None` = not readable this way (the caller keeps `/W`).
fn cid_codes(font: &Dict<'_>, cut: &FontCut) -> Option<Vec<u32>> {
    let map = if let Some(n) = font.get::<SrcName<'_>>(b"Encoding") {
        let n: &[u8] = &n;
        CMap::parse(load_embedded(CMapName::from_bytes(n))?, |m| load_embedded(m))?
    } else {
        let data = font.get::<Stream<'_>>(b"Encoding")?.decoded_data().ok()?;
        CMap::parse(&data, |m| load_embedded(m))?
    };
    let mut lens = map.codespace_ranges().iter().map(|r| r.byte_len());
    let len = lens.next()?;
    if !(1..=2).contains(&len) || lens.any(|l| l != len) {
        return None;
    }
    let kept: BTreeSet<u32> = cut.kept.iter().filter_map(|&c| map.lookup_cid_code(c, len)).collect();
    Some(cut.gone.iter().filter_map(|&c| map.lookup_cid_code(c, len)).filter(|c| !kept.contains(c)).collect())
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
    // Type0 with Identity encoding: the code is the CID, so the cut codes are the CIDs whose `/W` width goes
    let identity = font.get::<SrcName<'_>>(b"Encoding").is_some_and(|n| {
        let n: &[u8] = &n;
        n == b"Identity-H" || n == b"Identity-V"
    });
    let gone_cids: Option<Vec<u32>> = if !type0 {
        None
    } else if identity {
        Some(cut.gone.clone())
    } else {
        cid_codes(font, cut)
    };
    let cid_font: Option<(Dict<'_>, Vec<W>)> = if gone_cids.is_some() {
        font.get::<Array<'_>>(b"DescendantFonts").and_then(|a| a.iter::<Dict<'_>>().next()).and_then(|desc| {
            let w = parse_w(&desc.get::<Array<'_>>(b"W")?)?;
            Some((desc, w))
        })
    } else {
        None
    };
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
    if tu.is_none() && widths.is_none() && cid_font.is_none() {
        return None;
    }
    let id = alloc.next();
    // the map is a stream: written before the font dict (the dict writer holds `out`)
    let tu_id = tu.map(|text| {
        let id = alloc.next();
        out.stream(id, text.as_bytes());
        id
    });
    // the descendant CID font again, with the new `/W`
    let desc_id = match &cid_font {
        Some((desc, w)) => {
            let did = alloc.next();
            let mut d = out.indirect(did).dict();
            for (key, value) in desc.entries() {
                let k: &[u8] = &key;
                if k == b"Parent" || k == b"W" {
                    continue;
                }
                copier.value(value, d.insert(Name(k)), alloc, 1);
            }
            write_w(d.insert(Name(b"W")).array(), &cidw::scrub(w, gone_cids.as_deref().unwrap_or(&cut.gone)));
            Some(did)
        }
        None => None,
    };
    let mut w = out.indirect(id).dict();
    for (key, value) in font.entries() {
        let k: &[u8] = &key;
        if k == b"Parent" || (tu_id.is_some() && k == b"ToUnicode") || (widths.is_some() && k == b"Widths") || (desc_id.is_some() && k == b"DescendantFonts") {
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
    if let Some(did) = desc_id {
        w.insert(Name(b"DescendantFonts")).array().push().primitive(did);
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
