//! Removes the text under black boxes from a content stream (redaction R2b, design.md "R2"). Pure: the glyph data comes
//! from the finder (`find.rs`), the operators from the walk (`walk.rs`). An operator with no glyph under a box stays byte
//! for byte; one with a hit is written again as `TJ` without the cut codes (`redtext.rs`). Any doubt = `Err`: a page
//! the filter cannot handle is refused, never half redacted.

use super::apply::Redact;
use super::redtext;
use super::walk::{Show, ShowOp, Walk};

/// One glyph as the page draws it.
#[derive(Clone, Debug)]
pub struct GlyphInfo {
    /// Box in device space (points from the top left of the page as turned): left, top, right, bottom.
    pub rect: [f64; 4],
    /// Distance to the origin of the next glyph of the run, in `TJ` units (1000 = one font size). `None` for the last.
    pub adv_next: Option<f64>,
    /// The font's own advance of this glyph, in the same units.
    pub adv_font: f64,
    /// The text the glyph stands for (empty when the font gives none).
    pub text: String,
}

/// The glyphs of one visible glyph run (one call of the device).
#[derive(Clone, Debug, Default)]
pub struct CallGlyphs {
    pub glyphs: Vec<GlyphInfo>,
    /// Why this run cannot be cut (Type 3, vertical, turned), `None` = it can.
    pub lock: Option<&'static str>,
}

/// Words of 4 or more letters or digits (lower case) in the glyphs under `rects`, over the runs `runs` (R6a: a bookmark
/// title that shares one is left out). A glyph that is not under a box, or a space, ends a word.
pub fn cut_words(runs: &[CallGlyphs], rects: &[Redact]) -> Vec<String> {
    fn flush(cur: &mut String, out: &mut Vec<String>) {
        if cur.chars().count() >= 4 && !out.contains(cur) {
            out.push(cur.clone());
        }
        cur.clear();
    }
    let mut out: Vec<String> = Vec::new();
    for run in runs {
        let mut cur = String::new();
        for g in &run.glyphs {
            if !hits(g, rects) {
                flush(&mut cur, &mut out);
                continue;
            }
            for c in g.text.chars() {
                if c.is_alphanumeric() {
                    cur.extend(c.to_lowercase());
                } else {
                    flush(&mut cur, &mut out);
                }
            }
        }
        flush(&mut cur, &mut out);
    }
    out
}

/// A glyph box is shrunk this much on the left and right before the test, so a glyph that only touches a box stays.
const SIDE_SHRINK: f64 = 0.08;

pub(super) fn hits(g: &GlyphInfo, rects: &[Redact]) -> bool {
    let w = g.rect[2] - g.rect[0];
    let (x0, x1) = (g.rect[0] + w * SIDE_SHRINK, g.rect[2] - w * SIDE_SHRINK);
    rects.iter().any(|r| x0 < r.at.0 + r.w && x1 > r.at.0 && g.rect[1] < r.at.1 + r.h && g.rect[3] > r.at.1)
}

/// The cuts of one list of show operators: (start, end, new operator bytes) per operator with a glyph under a box.
/// `calls` = per glyph run the finder saw for this list, in drawing order.
fn cuts(d: &[u8], shows: &[Show], calls: &[CallGlyphs], rects: &[Redact]) -> Result<Vec<(usize, usize, Vec<u8>)>, String> {
    let (mut list, mut call) = (Vec::new(), 0usize);
    for s in shows {
        let first = call;
        call += s.runs;
        let Some(cg) = calls.get(first).filter(|_| s.runs > 0) else { continue };
        if !cg.glyphs.iter().any(|g| hits(g, rects)) {
            continue;
        }
        if let Some(why) = cg.lock {
            return Err(format!("Text under a black box cannot be removed: {why}."));
        }
        if !matches!(s.op, ShowOp::Tj | ShowOp::TJ) {
            return Err("Text under a black box is drawn by a quote operator, which cannot be cut yet.".to_owned());
        }
        let text = d.get(s.text.0..s.text.1).ok_or("Text operand out of range.")?;
        let pieces = redtext::parse(text).ok_or("The text under a black box has an operand the program cannot read.")?;
        let n = cg.glyphs.len();
        let code_len = [1usize, 2].into_iter().find(|&l| redtext::codes(&pieces, l) == Some(n)).ok_or("The text under a black box uses codes of a length the program cannot split.")?;
        let codes: Vec<&[u8]> = pieces.iter().filter_map(|p| if let redtext::Piece::Str(b) = p { Some(b.chunks(code_len)) } else { None }).flatten().collect();
        let gone: Vec<bool> = cg.glyphs.iter().map(|g| hits(g, rects)).collect();
        let mut adv = Vec::with_capacity(n);
        for (k, g) in cg.glyphs.iter().enumerate() {
            adv.push(match g.adv_next {
                Some(a) => a,
                None => {
                    // the last glyph: its own advance and the spacing that follows it (horizontal scaling not known here;
                    // the proof of the later step catches a page where it matters)
                    let space = code_len == 1 && codes.get(k).is_some_and(|c| c.first() == Some(&32));
                    let spacing = s.tc + if space { s.tw } else { 0.0 };
                    g.adv_font + if s.size > 0.0 { spacing / s.size * 1000.0 } else { 0.0 }
                }
            });
        }
        let mut array = redtext::cut(&pieces, code_len, &gone, &adv).ok_or("The text under a black box could not be cut.")?;
        array.extend_from_slice(b" TJ");
        list.push((s.start, s.end, array));
    }
    Ok(list)
}

/// `d` with the glyphs under `rects` removed, visible text and hidden text (a scan's text layer, R5a). `calls` = per
/// visible glyph run of the page, `hidden` = per invisible glyph run, both in drawing order, as the finder saw them;
/// `truncated` = the finder stopped early.
pub fn remove_text(d: &[u8], w: &Walk, calls: &[CallGlyphs], hidden: &[CallGlyphs], truncated: bool, rects: &[Redact]) -> Result<Vec<u8>, String> {
    if rects.is_empty() {
        return Ok(d.to_vec());
    }
    if truncated {
        return Err("This page has more text than the program reads, so the text under a black box cannot be removed.".to_owned());
    }
    let total: usize = w.shows.iter().map(|s| s.runs).sum();
    if total != calls.len() {
        return Err("The text operators of this page do not match the text the program sees (a missing font), so the text under a black box cannot be removed.".to_owned());
    }
    let hidden_total: usize = w.hidden.iter().map(|s| s.runs).sum();
    if hidden_total != hidden.len() {
        return Err("The hidden text of this page (a scan's text layer) does not match the text operators the program reads (a missing font), so the hidden text under a black box cannot be removed.".to_owned());
    }
    let mut list = cuts(d, &w.shows, calls, rects)?;
    list.extend(cuts(d, &w.hidden, hidden, rects)?);
    list.sort_by_key(|c| c.0);
    let (mut out, mut at) = (Vec::with_capacity(d.len()), 0usize);
    for (start, end, bytes) in list {
        out.extend_from_slice(d.get(at..start).ok_or("Operator out of range.")?);
        out.extend_from_slice(&bytes);
        at = end;
    }
    out.extend_from_slice(d.get(at..).ok_or("Operator out of range.")?);
    Ok(out)
}

/// How far a kept glyph may have moved, in points (device space).
const MOVE_MAX: f64 = 0.5;

/// The proof of a cut (R2c): the page drawn again from the cut content has exactly the glyphs of the old page that were
/// not under a box, each where it was, and none under a box. `Err` = why the cut cannot be trusted.
pub fn prove(before: &[CallGlyphs], after: &[CallGlyphs], rects: &[Redact]) -> Result<(), String> {
    let kept: Vec<&GlyphInfo> = before.iter().flat_map(|c| c.glyphs.iter()).filter(|g| !hits(g, rects)).collect();
    let now: Vec<&GlyphInfo> = after.iter().flat_map(|c| c.glyphs.iter()).collect();
    if now.iter().any(|g| hits(g, rects)) {
        return Err("Text is still under a black box after the cut.".to_owned());
    }
    if kept.len() != now.len() {
        return Err(format!("The page has {} glyphs after the cut, {} were expected.", now.len(), kept.len()));
    }
    for (a, b) in kept.iter().zip(&now) {
        let d = (0..4).map(|i| (a.rect[i] - b.rect[i]).abs()).fold(0.0_f64, f64::max);
        if !(d <= MOVE_MAX) {
            return Err(format!("Text after a cut moved by {d:.1} pt."));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::textedit::walk;

    /// Four glyphs 10 wide from x = 100, one run.
    fn run(adv_last: f64) -> CallGlyphs {
        let glyphs = (0..4)
            .map(|k| GlyphInfo { rect: [100.0 + 10.0 * k as f64, 90.0, 110.0 + 10.0 * k as f64, 102.0], adv_next: (k < 3).then_some(800.0), adv_font: adv_last, text: String::new() })
            .collect();
        CallGlyphs { glyphs, lock: None }
    }

    fn red(x: f64, w: f64) -> Redact {
        Redact { at: (x, 80.0), w, h: 30.0, white: false }
    }

    const PAGE: &[u8] = b"BT /F1 12 Tf 100 700 Td (abcd) Tj ET\n";

    #[test]
    fn middle_glyphs_cut() {
        let w = walk::walk(PAGE);
        let out = remove_text(PAGE, &w, &[run(500.0)], &[], false, &[red(112.0, 16.0)]).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "BT /F1 12 Tf 100 700 Td [<61> -1600 <64>] TJ ET\n");
    }

    #[test]
    fn nothing_under_box_keeps_bytes() {
        let w = walk::walk(PAGE);
        let out = remove_text(PAGE, &w, &[run(500.0)], &[], false, &[red(300.0, 20.0)]).unwrap();
        assert_eq!(out, PAGE);
    }

    #[test]
    fn last_glyph_uses_font_advance_and_spacing() {
        let src: &[u8] = b"BT /F1 10 Tf 2 Tc 100 700 Td (abcd) Tj ET";
        let w = walk::walk(src);
        let out = remove_text(src, &w, &[run(500.0)], &[], false, &[red(131.0, 20.0)]).unwrap();
        // 500 + 2 / 10 x 1000 = 700
        assert_eq!(String::from_utf8(out).unwrap(), "BT /F1 10 Tf 2 Tc 100 700 Td [<616263> -700] TJ ET");
    }

    #[test]
    fn cut_words_from_glyphs_under_box() {
        let mut r = run(500.0);
        for (g, c) in r.glyphs.iter_mut().zip(["a", "b", "c", "d"]) {
            g.text = c.to_owned();
        }
        // glyph boxes are 10 wide from x = 100: a box over all four gives one word, over the first three none (3 letters)
        assert_eq!(cut_words(&[r.clone()], &[red(95.0, 50.0)]), vec!["abcd".to_owned()]);
        assert!(cut_words(&[r], &[red(95.0, 28.0)]).is_empty());
    }

    #[test]
    fn refusals() {
        let w = walk::walk(PAGE);
        let r = [red(108.0, 24.0)];
        assert!(remove_text(PAGE, &w, &[run(500.0)], &[], true, &r).is_err());
        assert!(remove_text(PAGE, &w, &[], &[], false, &r).is_err());
        let mut locked = run(500.0);
        locked.lock = Some("Type 3 font");
        assert!(remove_text(PAGE, &w, &[locked], &[], false, &r).unwrap_err().contains("Type 3"));
        let mut few = run(500.0);
        few.glyphs.pop();
        assert!(remove_text(PAGE, &w, &[few], &[], false, &r).is_err());
        let q: &[u8] = b"BT /F1 12 Tf 100 700 Td (abcd) ' ET";
        assert!(remove_text(q, &walk::walk(q), &[run(500.0)], &[], false, &r).is_err());
    }

    #[test]
    fn proof_accepts_exact_cut_and_refuses_shift() {
        let before = [run(500.0)];
        let r = [red(112.0, 16.0)];
        let mut after = run(500.0);
        after.glyphs.remove(2);
        after.glyphs.remove(1);
        assert!(prove(&before, &[after.clone()], &r).is_ok());
        after.glyphs[1].rect[0] += 3.0;
        assert!(prove(&before, &[after.clone()], &r).unwrap_err().contains("moved"));
        after.glyphs.pop();
        assert!(prove(&before, &[after], &r).is_err());
        // a glyph still under the box
        assert!(prove(&before, &[run(500.0)], &r).is_err());
    }

    #[test]
    fn two_operators_only_the_hit_one_changes() {
        let src: &[u8] = b"BT /F1 12 Tf 100 700 Td (abcd) Tj 0 -20 Td (efgh) Tj ET";
        let w = walk::walk(src);
        let mut second = run(500.0);
        for g in &mut second.glyphs {
            g.rect[1] += 20.0;
            g.rect[3] += 20.0;
        }
        let out = remove_text(src, &w, &[run(500.0), second], &[], false, &[Redact { at: (100.0, 85.0), w: 9.0, h: 20.0, white: false }]).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "BT /F1 12 Tf 100 700 Td [-800 <626364>] TJ 0 -20 Td (efgh) Tj ET");
    }

    #[test]
    fn hidden_text_is_cut_like_visible_text() {
        let src: &[u8] = b"BT /F1 12 Tf 100 700 Td 3 Tr (abcd) Tj ET\n";
        let w = walk::walk(src);
        assert_eq!((w.shows.len(), w.hidden.len()), (0, 1));
        let out = remove_text(src, &w, &[], &[run(500.0)], false, &[red(112.0, 16.0)]).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "BT /F1 12 Tf 100 700 Td 3 Tr [<61> -1600 <64>] TJ ET\n");
        // a hidden run the finder did not see: refused, never left in
        assert!(remove_text(src, &w, &[], &[], false, &[red(112.0, 16.0)]).unwrap_err().contains("hidden text"));
    }

    #[test]
    fn visible_and_hidden_cut_in_one_pass() {
        let src: &[u8] = b"BT /F1 12 Tf 100 700 Td (abcd) Tj 0 -20 Td 3 Tr (efgh) Tj ET";
        let w = walk::walk(src);
        let mut second = run(500.0);
        for g in &mut second.glyphs {
            g.rect[1] += 20.0;
            g.rect[3] += 20.0;
        }
        let out = remove_text(src, &w, &[run(500.0)], &[second], false, &[Redact { at: (100.0, 85.0), w: 9.0, h: 50.0, white: false }]).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "BT /F1 12 Tf 100 700 Td [-800 <626364>] TJ 0 -20 Td 3 Tr [-800 <666768>] TJ ET");
    }
}
