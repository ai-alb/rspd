//! E3b: the PDF objects of the font that holds the new text of edited boxes: Type0 font, CIDFontType2 (TrueType subset) or
//! CIDFontType0 (CFF subset in OpenType), Identity-H, codes = glyph ids of the subset, font descriptor, font file and ToUnicode map (design.md E3).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use pdf_writer::{Filter, Finish, Name, Ref, Str};

use super::copier::Alloc;
use super::imgpage;
use super::sink::Sink;
use crate::textedit::EditFont;

/// bfchar entries per block (the CMap limit is 100).
const BLOCK: usize = 100;
/// Name of a subset in the file (tag, plus sign, name: PDF 32000 9.6.4), one per style.
fn base_font(font: &EditFont) -> Vec<u8> {
    format!("AAAAAA+{}", font.name).into_bytes()
}

/// ToUnicode CMap of `unicode` (code to char).
pub fn to_unicode(unicode: &BTreeMap<u16, char>) -> String {
    let mut s = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let all: Vec<(&u16, &char)> = unicode.iter().collect();
    for chunk in all.chunks(BLOCK) {
        let _ = writeln!(s, "{} beginbfchar", chunk.len());
        for (code, ch) in chunk {
            let mut buf = [0u16; 2];
            let units = ch.encode_utf16(&mut buf);
            let _ = write!(s, "<{code:04X}> <");
            for u in units.iter() {
                let _ = write!(s, "{u:04X}");
            }
            s.push_str(">\n");
        }
        s.push_str("endbfchar\n");
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s
}

/// Writes the font objects, gives the Type0 font (the one the page resources name).
pub fn write(out: &mut Sink<'_>, alloc: &mut Alloc, font: &EditFont) -> Ref {
    let base = base_font(font);
    let (bold, italic) = (font.style % 4 & 1 != 0, font.style % 4 & 2 != 0);
    let (type0, cid, desc, file, tu) = (alloc.next(), alloc.next(), alloc.next(), alloc.next(), alloc.next());
    // OpenType with CFF outlines (v9.61): another CID font type and another font file key (PDF 32000 9.9)
    let cff = font.subset.starts_with(b"OTTO");
    {
        let data = imgpage::flate(&font.subset);
        let mut s = out.stream(file, &data);
        s.filter(Filter::FlateDecode);
        if cff {
            s.pair(Name(b"Subtype"), Name(b"OpenType"));
        } else {
            s.pair(Name(b"Length1"), font.subset.len() as i32);
        }
    }
    let cmap = to_unicode(&font.unicode);
    out.stream(tu, &imgpage::flate(cmap.as_bytes())).filter(Filter::FlateDecode);
    {
        let mut d = out.indirect(desc).dict();
        d.pair(Name(b"Type"), Name(b"FontDescriptor")).pair(Name(b"FontName"), Name(&base));
        d.pair(Name(b"Flags"), if italic { 4i32 | 64 } else { 4i32 });
        d.insert(Name(b"FontBBox")).array().items(font.bbox.map(|v| v as f32));
        d.pair(Name(b"ItalicAngle"), if italic { -12i32 } else { 0i32 }).pair(Name(b"Ascent"), font.ascent as f32).pair(Name(b"Descent"), font.descent as f32);
        d.pair(Name(b"CapHeight"), font.cap_height as f32).pair(Name(b"StemV"), if bold { 140i32 } else { 80i32 }).pair(Name(if cff { b"FontFile3" } else { b"FontFile2" }), file);
        d.finish();
    }
    {
        let mut d = out.indirect(cid).dict();
        d.pair(Name(b"Type"), Name(b"Font")).pair(Name(b"Subtype"), Name(if cff { b"CIDFontType0" } else { b"CIDFontType2" })).pair(Name(b"BaseFont"), Name(&base));
        {
            let mut info = d.insert(Name(b"CIDSystemInfo")).dict();
            info.pair(Name(b"Registry"), Str(b"Adobe")).pair(Name(b"Ordering"), Str(b"Identity")).pair(Name(b"Supplement"), 0i32);
            info.finish();
        }
        d.pair(Name(b"FontDescriptor"), desc).pair(Name(b"DW"), 1000i32);
        if !cff {
            d.pair(Name(b"CIDToGIDMap"), Name(b"Identity"));
        }
        {
            let mut w = d.insert(Name(b"W")).array();
            for (code, adv) in &font.widths {
                w.item(i32::from(*code));
                w.push().array().item(*adv as f32);
            }
            w.finish();
        }
        d.finish();
    }
    {
        let mut d = out.indirect(type0).dict();
        d.pair(Name(b"Type"), Name(b"Font")).pair(Name(b"Subtype"), Name(b"Type0")).pair(Name(b"BaseFont"), Name(&base));
        d.pair(Name(b"Encoding"), Name(b"Identity-H")).pair(Name(b"ToUnicode"), tu);
        d.insert(Name(b"DescendantFonts")).array().item(cid);
        d.finish();
    }
    type0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmap_lists_each_code() {
        let mut m = BTreeMap::new();
        m.insert(3u16, 'A');
        m.insert(4u16, '\u{1F600}');
        let s = to_unicode(&m);
        assert!(s.contains("2 beginbfchar\n<0003> <0041>\n<0004> <D83DDE00>\nendbfchar"), "{s}");
        assert!(s.contains("<0000> <FFFF>"));
    }

    #[test]
    fn cmap_blocks_of_100() {
        let m: BTreeMap<u16, char> = (1..=150u16).map(|k| (k, 'x')).collect();
        let s = to_unicode(&m);
        assert!(s.contains("100 beginbfchar") && s.contains("50 beginbfchar"));
    }
}
