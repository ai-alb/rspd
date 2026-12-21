//! E3a: new text of a box as a block of PDF content (CID font, Identity-H, 2-byte codes). Pure: the font is reached
//! through a closure (char to remapped glyph id + advance), so the layout runs in unit tests without a font file.
//! Lines are left aligned, no reflow (E4). Device space is y down, so each line gets a flipped text matrix.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use super::apply::Mat;

/// Distance of two baselines, in sizes.
pub const LINE_STEP: f64 = 1.2;
/// First baseline below the top of the box, in sizes (the finder's ASCENT guess).
pub const BASELINE: f64 = 0.8;
/// Resource name of the embedded font of a key (family x 4 + style; style 0 regular, 1 bold, 2 italic, 3 bold italic).
pub fn font_name(key: u32) -> String {
    format!("RsEdit{}", u64::from(key) + 1)
}

/// What `layout` made.
#[derive(Debug, PartialEq)]
pub struct Laid {
    /// Rows the text took (blank lines and wrapped lines counted).
    pub rows: usize,
    /// `q M cm <colour> BT ... ET Q`, ready to append to the page content.
    pub content: Vec<u8>,
    /// Per code (CID) used: advance in 1/1000 em, for the font's `W` array.
    pub widths: BTreeMap<u16, f64>,
    /// Per code used: its text, for the font's ToUnicode map.
    pub unicode: BTreeMap<u16, char>,
}

fn num(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" { "0".to_owned() } else { s.to_owned() }
}

/// How the lines of a box sit inside its width.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Align {
    #[default]
    Left,
    Centre,
    Right,
}

/// One char of the text: its code (remapped glyph id) and advance in 1/1000 em.
#[derive(Clone, Copy)]
struct G {
    code: u16,
    adv: f64,
    space: bool,
    /// Which letter of the whole text this is (white space not counted), for its own colour.
    ink: usize,
}

fn width_of(g: &[G]) -> f64 {
    g.iter().map(|x| x.adv).sum()
}

/// One paragraph cut into lines of at most `max` (1/1000 em, 0 = no limit). Words are never cut.
fn wrap(glyphs: &[G], max: f64) -> Vec<Vec<G>> {
    let (mut lines, mut cur, mut pending): (Vec<Vec<G>>, Vec<G>, Vec<G>) = (Vec::new(), Vec::new(), Vec::new());
    let mut k = 0;
    while k < glyphs.len() {
        let space = glyphs[k].space;
        let mut e = k;
        while e < glyphs.len() && glyphs[e].space == space {
            e += 1;
        }
        let tok = &glyphs[k..e];
        k = e;
        if space {
            pending = tok.to_vec();
            continue;
        }
        if max > 0.0 && !cur.is_empty() && width_of(&cur) + width_of(&pending) + width_of(tok) > max {
            lines.push(std::mem::take(&mut cur));
            pending.clear();
        }
        cur.append(&mut pending);
        cur.extend_from_slice(tok);
    }
    // spaces at the end of the paragraph are dropped, unless the paragraph is only spaces
    if cur.is_empty() {
        cur = pending;
    }
    lines.push(cur);
    lines
}

/// The part of a box `width` points wide the lines of `text` take: `(left, width, rows)`, left from the box's left edge.
/// Same wrap as `layout`; `advance` in 1/1000 em. A char without a glyph counts as nothing here, `layout` refuses it.
pub fn extent(text: &str, size: f64, width: f64, align: Align, mut advance: impl FnMut(char) -> f64) -> (f64, f64, usize) {
    let max = if width.is_finite() && width > 0.0 && size > 0.0 { width / size * 1000.0 } else { 0.0 };
    let (mut left, mut right, mut rows) = (f64::MAX, f64::MIN, 0usize);
    for para in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let glyphs: Vec<G> = para.chars().map(|c| if c == '\t' { ' ' } else { c }).map(|c| G { code: 0, adv: advance(c), space: c == ' ', ink: 0 }).collect();
        for line in wrap(&glyphs, max) {
            rows += 1;
            if line.is_empty() {
                continue;
            }
            let w = width_of(&line) * size / 1000.0;
            let free = if max > 0.0 { (width - w).max(0.0) } else { 0.0 };
            let x = match align {
                Align::Left => 0.0,
                Align::Centre => free / 2.0,
                Align::Right => free,
            };
            (left, right) = (left.min(x), right.max(x + w));
        }
    }
    if left > right {
        return (0.0, size, rows);
    }
    (left, right - left, rows)
}

/// The lines `layout` breaks `text` into at `max` (1/1000 em, 0 = no limit): per line its width and its chars, each with
/// its place along the line and its number among the inked chars (for its colour). Same unit as `max`.
pub fn lines(text: &str, max: f64, mut advance: impl FnMut(char) -> f64) -> Vec<(f64, Vec<(char, f64, usize)>)> {
    let (mut out, mut ink) = (Vec::new(), 0usize);
    for para in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let chars: Vec<char> = para.chars().map(|c| if c == '\t' { ' ' } else { c }).collect();
        let glyphs: Vec<G> = chars.iter().enumerate().map(|(i, &c)| G { code: 0, adv: advance(c), space: c == ' ', ink: i }).collect();
        for line in wrap(&glyphs, max) {
            let mut x = 0.0;
            let mut row = Vec::with_capacity(line.len());
            for g in &line {
                let c = chars[g.ink];
                row.push((c, x, ink));
                x += g.adv;
                ink += usize::from(!c.is_whitespace());
            }
            out.push((x, row));
        }
    }
    out
}

/// How far the cover reaches past the box on every side, in points: the edge of the old ink is soft (E6c).
const COVER_PAD: f64 = 1.0;

/// A filled rectangle under a box: `q M cm r g b rg x y w h re f Q`, in the box's device space (y down, like the lines),
/// `COVER_PAD` wider on every side.
pub fn cover(m: &Mat, rgb: [u8; 3], origin: (f64, f64), width: f64, rows: usize, size: f64) -> Vec<u8> {
    let h = rows.max(1) as f64 * LINE_STEP * size;
    fill(m, rgb, (origin.0 - COVER_PAD, origin.1 - COVER_PAD), width + 2.0 * COVER_PAD, h + 2.0 * COVER_PAD)
}

/// A filled rectangle: `q M cm r g b rg x y w h re f Q`, `origin` = top left in the device space of `m`.
pub fn fill(m: &Mat, rgb: [u8; 3], origin: (f64, f64), w: f64, h: f64) -> Vec<u8> {
    let c = |v: u8| num(f64::from(v) / 255.0);
    format!(
        "q {} {} {} {} {} {} cm {} {} {} rg {} {} {} {} re f Q\n",
        num(m[0]), num(m[1]), num(m[2]), num(m[3]), num(m[4]), num(m[5]), c(rgb[0]), c(rgb[1]), c(rgb[2]),
        num(origin.0), num(origin.1), num(w), num(h)
    )
    .into_bytes()
}

/// Lines of `text` as content. `m` = the matrix of the block (initial transform inverse x box transform), `origin` = top
/// left of the box in device space (points), `colour` = raw fill colour operators (empty = black). `width` = the box
/// width in points (0 = no wrap), lines wrap there and sit by `align`. `glyph` gives for a char its code (remapped glyph
/// id) and advance in 1/1000 em, `None` = the font has no glyph.
#[allow(clippy::too_many_arguments)]
pub fn layout(text: &str, size: f64, colour: &[u8], m: &Mat, origin: (f64, f64), width: f64, align: Align, style: u32, tints: &[Vec<u8>], mut glyph: impl FnMut(char) -> Option<(u16, f64)>) -> Result<Laid, String> {
    if !(size.is_finite() && size > 0.0) {
        return Err("The text size is not usable.".to_owned());
    }
    let (mut widths, mut unicode, mut missing) = (BTreeMap::new(), BTreeMap::new(), String::new());
    let mut body = String::new();
    let max = if width.is_finite() && width > 0.0 { width / size * 1000.0 } else { 0.0 };
    let mut k = 0usize;
    let mut ink = 0usize;
    // the colour in force inside the text object
    let mut now: &[u8] = if colour.is_empty() { b"0 g" } else { colour };
    for para in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let mut glyphs: Vec<G> = Vec::new();
        for ch in para.chars() {
            let ch = if ch == '\t' { ' ' } else { ch };
            match glyph(ch) {
                Some((code, adv)) => {
                    widths.insert(code, adv);
                    unicode.entry(code).or_insert(ch);
                    glyphs.push(G { code, adv, space: ch == ' ', ink });
                    ink += usize::from(!ch.is_whitespace());
                }
                None if !missing.contains(ch) => missing.push(ch),
                None => {}
            }
        }
        for line in wrap(&glyphs, max) {
            let row = k;
            k += 1;
            if line.is_empty() {
                continue;
            }
            // one string per colour; each `Tj` goes on where the last one ended
            let mut shown = String::new();
            let mut hex = String::new();
            for g in &line {
                let tint = if g.space { None } else { tints.get(g.ink) };
                if let Some(t) = tint.filter(|t| t.as_slice() != now) {
                    if !hex.is_empty() {
                        let _ = write!(shown, "<{hex}> Tj ");
                        hex.clear();
                    }
                    now = if t.is_empty() { b"0 g" } else { t };
                    let _ = write!(shown, "{} ", String::from_utf8_lossy(now).trim_end());
                }
                let _ = write!(hex, "{:04X}", g.code);
            }
            let _ = write!(shown, "<{hex}> Tj");
            let free = if max > 0.0 { ((max - width_of(&line)) * size / 1000.0).max(0.0) } else { 0.0 };
            let x = origin.0 + match align {
                Align::Left => 0.0,
                Align::Centre => free / 2.0,
                Align::Right => free,
            };
            let y = origin.1 + (BASELINE + row as f64 * LINE_STEP) * size;
            let _ = writeln!(body, "1 0 0 -1 {} {} Tm {shown}", num(x), num(y));
        }
    }
    if !missing.is_empty() {
        return Err(format!("The font has no glyph for: {missing}"));
    }
    let mut content = format!("q {} {} {} {} {} {} cm\n", num(m[0]), num(m[1]), num(m[2]), num(m[3]), num(m[4]), num(m[5])).into_bytes();
    content.extend_from_slice(if colour.is_empty() { b"0 g" } else { colour });
    content.extend_from_slice(format!("\nBT\n/{} {} Tf\n{body}ET\nQ\n", font_name(style), num(size)).as_bytes());
    Ok(Laid { rows: k, content, widths, unicode })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

    fn fake(c: char) -> Option<(u16, f64)> {
        (c.is_ascii() && !c.is_control()).then(|| (c as u16 - 31, 500.0))
    }

    #[test]
    fn two_lines_two_matrices() {
        let l = layout("Hi\nyo", 10.0, b"1 0 0 rg", &ID, (100.0, 50.0), 0.0, Align::Left, 0, &[], fake).unwrap();
        let t = String::from_utf8(l.content).unwrap();
        assert!(t.starts_with("q 1 0 0 1 0 0 cm\n1 0 0 rg\nBT\n/RsEdit1 10 Tf\n"), "{t}");
        assert!(t.contains("1 0 0 -1 100 58 Tm <0029004A> Tj"), "{t}");
        assert!(t.contains("1 0 0 -1 100 70 Tm <005A0050> Tj"), "{t}");
        assert!(t.ends_with("ET\nQ\n"), "{t}");
    }

    #[test]
    fn each_colour_has_its_own_string() {
        let tints = [b"1 0 0 rg\n".to_vec(), b"1 0 0 rg\n".to_vec(), Vec::new()];
        let l = layout("ab c", 10.0, b"1 0 0 rg\n", &ID, (0.0, 0.0), 0.0, Align::Left, 0, &tints, fake).unwrap();
        let t = String::from_utf8(l.content).unwrap();
        assert!(t.contains("Tm <004200430001> Tj 0 g <0044> Tj\n"), "{t}");
    }

    #[test]
    fn tables_hold_each_code_once() {
        let l = layout("aa a", 12.0, &[], &ID, (0.0, 0.0), 0.0, Align::Left, 0, &[], fake).unwrap();
        assert_eq!(l.widths.len(), 2);
        assert_eq!(l.unicode.get(&(b'a' as u16 - 31)), Some(&'a'));
        assert!(String::from_utf8(l.content).unwrap().contains("\n0 g\n"));
    }

    #[test]
    fn missing_glyphs_are_listed_not_skipped() {
        let e = layout("a\u{e9}\u{e9}b\u{20ac}", 12.0, &[], &ID, (0.0, 0.0), 0.0, Align::Left, 0, &[], fake).unwrap_err();
        assert!(e.ends_with("\u{e9}\u{20ac}"), "{e}");
    }

    #[test]
    fn wraps_at_the_width_and_aligns() {
        // 5 pt a char at size 10: "ab cd" is 25 pt, so a width of 25 holds it and "ef" goes below
        let l = layout("ab cd ef", 10.0, &[], &ID, (100.0, 0.0), 25.0, Align::Right, 0, &[], fake).unwrap();
        let t = String::from_utf8(l.content).unwrap();
        assert_eq!(t.matches(" Tm ").count(), 2, "{t}");
        assert!(t.contains("1 0 0 -1 100 8 Tm"), "{t}");
        assert!(t.contains("1 0 0 -1 115 20 Tm"), "{t}");
        let c = layout("ab", 10.0, &[], &ID, (0.0, 0.0), 30.0, Align::Centre, 0, &[], fake).unwrap();
        assert!(String::from_utf8(c.content).unwrap().contains("1 0 0 -1 10 8 Tm"));
    }

    #[test]
    fn extent_grows_down_and_has_no_gap() {
        // 5 pt a char at size 10: in a 100 pt box "ab cd" takes 25 pt, one row
        assert_eq!(extent("ab cd", 10.0, 100.0, Align::Left, |_| 500.0), (0.0, 25.0, 1));
        // wraps: two rows, the widest decides; right aligned lines start further in
        assert_eq!(extent("abcd ef", 10.0, 25.0, Align::Left, |_| 500.0), (0.0, 20.0, 2));
        assert_eq!(extent("ab", 10.0, 100.0, Align::Right, |_| 500.0), (90.0, 10.0, 1));
        assert_eq!(extent("", 10.0, 100.0, Align::Left, |_| 500.0), (0.0, 10.0, 1));
    }

    #[test]
    fn lines_wrap_and_count_ink() {
        let l = lines("ab cd\nef", 2500.0, |_| 1000.0);
        assert_eq!(l.len(), 3);
        assert_eq!(l[0], (2000.0, vec![('a', 0.0, 0), ('b', 1000.0, 1)]));
        assert_eq!(l[2].1[0], ('e', 0.0, 4));
    }

    #[test]
    fn long_word_stays_whole() {
        let l = layout("abcdefgh ij", 10.0, &[], &ID, (0.0, 0.0), 20.0, Align::Left, 0, &[], fake).unwrap();
        let t = String::from_utf8(l.content).unwrap();
        assert_eq!(t.matches(" Tm ").count(), 2, "{t}");
    }

    #[test]
    fn empty_lines_and_bad_size() {
        let l = layout("a\n\nb", 10.0, &[], &ID, (0.0, 0.0), 0.0, Align::Left, 0, &[], fake).unwrap();
        let t = String::from_utf8(l.content).unwrap();
        assert_eq!(t.matches(" Tm ").count(), 2);
        assert!(t.contains("1 0 0 -1 0 32 Tm"), "{t}");
        assert!(layout("a", 0.0, &[], &ID, (0.0, 0.0), 0.0, Align::Left, 0, &[], fake).is_err());
    }

    #[test]
    fn style_picks_font_name() {
        assert_eq!(font_name(0), "RsEdit1");
        assert_eq!(font_name(3), "RsEdit4");
        assert_eq!(font_name(9), "RsEdit10");
        let l = layout("a", 10.0, &[], &ID, (0.0, 0.0), 0.0, Align::Left, 2, &[], fake).unwrap();
        assert!(String::from_utf8_lossy(&l.content).contains("/RsEdit3 10 Tf"));
    }

    #[test]
    fn cover_rect_and_rows() {
        let c = cover(&ID, [255, 0, 0], (10.0, 20.0), 100.0, 2, 10.0);
        assert_eq!(String::from_utf8(c).unwrap(), "q 1 0 0 1 0 0 cm 1 0 0 rg 9 19 102 26 re f Q\n");
        let l = layout("a\n\nb", 10.0, &[], &ID, (0.0, 0.0), 0.0, Align::Left, 0, &[], fake).unwrap();
        assert_eq!(l.rows, 3);
    }

    #[test]
    fn fill_rect() {
        let c = fill(&ID, [0, 0, 0], (10.0, 20.0), 30.0, 40.0);
        assert_eq!(String::from_utf8(c).unwrap(), "q 1 0 0 1 0 0 cm 0 0 0 rg 10 20 30 40 re f Q\n");
    }
}
