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
/// Resource name of the embedded font in the page's resources.
pub const FONT_NAME: &str = "RsEdit1";

/// What `layout` made.
#[derive(Debug, PartialEq)]
pub struct Laid {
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

/// Lines of `text` as content. `m` = the matrix of the block (initial transform inverse x box transform), `origin` = top
/// left of the box in device space (points), `colour` = raw fill colour operators (empty = black). `glyph` gives for a
/// char its code (remapped glyph id) and advance in 1/1000 em, `None` = the font has no glyph.
pub fn layout(text: &str, size: f64, colour: &[u8], m: &Mat, origin: (f64, f64), mut glyph: impl FnMut(char) -> Option<(u16, f64)>) -> Result<Laid, String> {
    if !(size.is_finite() && size > 0.0) {
        return Err("The text size is not usable.".to_owned());
    }
    let (mut widths, mut unicode, mut missing) = (BTreeMap::new(), BTreeMap::new(), String::new());
    let mut body = String::new();
    for (k, line) in text.replace("\r\n", "\n").replace('\r', "\n").split('\n').enumerate() {
        let mut hex = String::new();
        for ch in line.chars() {
            let ch = if ch == '\t' { ' ' } else { ch };
            match glyph(ch) {
                Some((code, adv)) => {
                    let _ = write!(hex, "{code:04X}");
                    widths.insert(code, adv);
                    unicode.entry(code).or_insert(ch);
                }
                None if !missing.contains(ch) => missing.push(ch),
                None => {}
            }
        }
        if hex.is_empty() {
            continue;
        }
        let y = origin.1 + (BASELINE + k as f64 * LINE_STEP) * size;
        let _ = writeln!(body, "1 0 0 -1 {} {} Tm <{hex}> Tj", num(origin.0), num(y));
    }
    if !missing.is_empty() {
        return Err(format!("The font has no glyph for: {missing}"));
    }
    let mut content = format!("q {} {} {} {} {} {} cm\n", num(m[0]), num(m[1]), num(m[2]), num(m[3]), num(m[4]), num(m[5])).into_bytes();
    content.extend_from_slice(if colour.is_empty() { b"0 g" } else { colour });
    content.extend_from_slice(format!("\nBT\n/{FONT_NAME} {} Tf\n{body}ET\nQ\n", num(size)).as_bytes());
    Ok(Laid { content, widths, unicode })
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
        let l = layout("Hi\nyo", 10.0, b"1 0 0 rg", &ID, (100.0, 50.0), fake).unwrap();
        let t = String::from_utf8(l.content).unwrap();
        assert!(t.starts_with("q 1 0 0 1 0 0 cm\n1 0 0 rg\nBT\n/RsEdit1 10 Tf\n"), "{t}");
        assert!(t.contains("1 0 0 -1 100 58 Tm <0029004A> Tj"), "{t}");
        assert!(t.contains("1 0 0 -1 100 70 Tm <005A0050> Tj"), "{t}");
        assert!(t.ends_with("ET\nQ\n"), "{t}");
    }

    #[test]
    fn tables_hold_each_code_once() {
        let l = layout("aa a", 12.0, &[], &ID, (0.0, 0.0), fake).unwrap();
        assert_eq!(l.widths.len(), 2);
        assert_eq!(l.unicode.get(&(b'a' as u16 - 31)), Some(&'a'));
        assert!(String::from_utf8(l.content).unwrap().contains("\n0 g\n"));
    }

    #[test]
    fn missing_glyphs_are_listed_not_skipped() {
        let e = layout("a\u{e9}\u{e9}b\u{20ac}", 12.0, &[], &ID, (0.0, 0.0), fake).unwrap_err();
        assert!(e.ends_with("\u{e9}\u{20ac}"), "{e}");
    }

    #[test]
    fn empty_lines_and_bad_size() {
        let l = layout("a\n\nb", 10.0, &[], &ID, (0.0, 0.0), fake).unwrap();
        let t = String::from_utf8(l.content).unwrap();
        assert_eq!(t.matches(" Tm ").count(), 2);
        assert!(t.contains("1 0 0 -1 0 32 Tm"), "{t}");
        assert!(layout("a", 0.0, &[], &ID, (0.0, 0.0), fake).is_err());
    }
}
