//! Which codes of each font the black boxes cut, and which stay (redaction R6b, design.md "R6"). Pure: the show
//! operators come from the walk, the glyph boxes from the finder. A font program keeps the outlines of cut letters, but
//! `/Widths` and `/ToUnicode` can be scrubbed (PETS 2023 reads cut words back from them): the copier needs, per font
//! name, the codes that are gone for good and the codes still drawn.

use std::collections::{BTreeMap, BTreeSet};

use super::apply::Redact;
use super::redapply::{hits, CallGlyphs};
use super::redtext;
use super::walk::{Show, Walk};

/// One font of the page (resource name) and its codes after the cut.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontCut {
    pub font: Vec<u8>,
    /// Codes cut under a box and drawn nowhere else on the page.
    pub gone: Vec<u32>,
    /// Codes the page still draws with this font.
    pub kept: Vec<u32>,
}

/// The codes of `s` (one per glyph, `n` glyphs), `None` when the operand cannot be split.
fn codes_of(d: &[u8], s: &Show, n: usize) -> Option<Vec<u32>> {
    let pieces = redtext::parse(d.get(s.text.0..s.text.1)?)?;
    let len = [1usize, 2].into_iter().find(|&l| redtext::codes(&pieces, l) == Some(n))?;
    let all = pieces.iter().filter_map(|p| if let redtext::Piece::Str(b) = p { Some(b.chunks(len)) } else { None }).flatten();
    Some(all.map(|c| c.iter().fold(0u32, |a, &b| (a << 8) | u32::from(b))).collect())
}

type Tally = BTreeMap<Vec<u8>, (BTreeSet<u32>, BTreeSet<u32>)>;

/// `id(font name)` = the key the font is tallied under (`None` = this font is not tallied, nothing of it is scrubbed).
fn tally(d: &[u8], shows: &[Show], calls: &[CallGlyphs], rects: &[Redact], id: &dyn Fn(&[u8]) -> Option<Vec<u8>>, map: &mut Tally, bad: &mut BTreeSet<Vec<u8>>) {
    let mut call = 0usize;
    for s in shows {
        let first = call;
        call += s.runs;
        let (Some(font), Some(cg)) = (s.font.as_ref(), calls.get(first).filter(|_| s.runs > 0)) else { continue };
        let Some(key) = id(font) else { continue };
        let Some(codes) = codes_of(d, s, cg.glyphs.len()) else {
            bad.insert(key);
            continue;
        };
        let e = map.entry(key).or_default();
        for (g, c) in cg.glyphs.iter().zip(codes) {
            if hits(g, rects) {
                e.0.insert(c);
            } else {
                e.1.insert(c);
            }
        }
    }
}

fn finish(map: Tally, bad: &BTreeSet<Vec<u8>>) -> Vec<FontCut> {
    map.into_iter()
        .filter(|(f, _)| !bad.contains(f))
        .filter_map(|(font, (cut, kept))| {
            let gone: Vec<u32> = cut.difference(&kept).copied().collect();
            (!gone.is_empty()).then(|| FontCut { font, gone, kept: kept.into_iter().collect() })
        })
        .collect()
}

/// The fonts that lost a code on this page (tests; the program uses `font_cuts_parts`). A font with a show the program cannot split is left out (its kept codes are
/// not known, so nothing may be scrubbed). Call after `remove_text` succeeded (shows and runs then match).
#[cfg(test)]
pub fn font_cuts(d: &[u8], w: &Walk, calls: &[CallGlyphs], hidden: &[CallGlyphs], rects: &[Redact]) -> Vec<FontCut> {
    let (mut map, mut bad) = (Tally::new(), BTreeSet::new());
    let same = |name: &[u8]| Some(name.to_vec());
    tally(d, &w.shows, calls, rects, &same, &mut map, &mut bad);
    tally(d, &w.hidden, hidden, rects, &same, &mut map, &mut bad);
    finish(map, &bad)
}

/// One stream of a page tree (R6c-3c(4)): its bytes, walk, and the runs of its shows and of its hidden shows.
pub type Part<'a> = (&'a [u8], &'a Walk, &'a [CallGlyphs], &'a [CallGlyphs]);

/// `font_cuts` over the page and its forms: the codes a font draws in any stream count as kept, so a code cut on the page
/// that a form still draws is not scrubbed. `id(part, font name)` gives the key of the font in that stream's resources.
pub fn font_cuts_parts(parts: &[Part<'_>], rects: &[Redact], id: &dyn Fn(usize, &[u8]) -> Option<Vec<u8>>) -> Vec<FontCut> {
    let (mut map, mut bad) = (Tally::new(), BTreeSet::new());
    for (n, (d, w, calls, hidden)) in parts.iter().enumerate() {
        let key = |name: &[u8]| id(n, name);
        tally(d, &w.shows, calls, rects, &key, &mut map, &mut bad);
        tally(d, &w.hidden, hidden, rects, &key, &mut map, &mut bad);
    }
    finish(map, &bad)
}

#[cfg(test)]
mod tests {
    use super::super::redapply::GlyphInfo;
    use super::super::walk::walk;
    use super::*;

    fn run(n: usize) -> CallGlyphs {
        let glyphs = (0..n).map(|k| GlyphInfo { rect: [100.0 + 10.0 * k as f64, 90.0, 110.0 + 10.0 * k as f64, 102.0], adv_next: None, adv_font: 500.0, text: String::new() }).collect();
        CallGlyphs { glyphs, lock: None }
    }

    fn red(x: f64, w: f64) -> Redact {
        Redact { at: (x, 80.0), w, h: 30.0, white: false }
    }

    #[test]
    fn gone_is_cut_and_not_kept() {
        // "abca": a box over the first two glyphs cuts a and b; a is drawn again (last glyph), so only b is gone
        let d = b"BT /F1 12 Tf (abca) Tj ET";
        let w = walk(d);
        let f = font_cuts(d, &w, &[run(4)], &[], &[red(95.0, 25.0)]);
        assert_eq!(f, vec![FontCut { font: b"F1".to_vec(), gone: vec![u32::from(b'b')], kept: vec![u32::from(b'a'), u32::from(b'c')] }]);
    }

    #[test]
    fn nothing_cut_no_entry() {
        let d = b"BT /F1 12 Tf (abc) Tj ET";
        assert!(font_cuts(d, &walk(d), &[run(3)], &[], &[red(500.0, 10.0)]).is_empty());
    }

    #[test]
    fn two_byte_codes() {
        let d = b"BT /F2 12 Tf <00410042> Tj ET";
        let f = font_cuts(d, &walk(d), &[run(2)], &[], &[red(95.0, 12.0)]);
        assert_eq!(f[0].gone, vec![0x41]);
        assert_eq!(f[0].kept, vec![0x42]);
    }
}
