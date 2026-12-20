//! Hidden text layer for a PDF page: recognised lines become invisible text (render mode 3) placed over the picture,
//! so the page can be searched and selected. Pure geometry + bytes, no I/O.
//! Lines come as pixel boxes of the page picture as shown (page rotation already applied). The content stream uses
//! font resource `FONT_NAME` (Helvetica, WinAnsi, not embedded); the caller adds that font to the page resources.
//! Only ASCII and a few punctuation marks are written; other characters are dropped (English first, design.md s65).
#![allow(dead_code)] // the source of the lines (helper exe) comes in the next slice

use std::sync::Arc;

use crate::model::page::Page;

/// Resource name of the font used by the stream.
pub const FONT_NAME: &str = "RsTx";

/// One recognised line: box in pixels of the shown page picture (y down) and its text.
#[derive(Clone, Debug)]
pub struct TextLine {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub text: String,
}

/// Recognised lines of one page and the size in pixels of the picture they were read from (the page as shown).
#[derive(Clone, Debug)]
pub struct PageText {
    pub lines: Vec<TextLine>,
    pub px_w: f32,
    pub px_h: f32,
}

/// Gives the lines of an output page (`None` = no text layer for it). Called once per page while the PDF is written.
#[derive(Clone)]
pub struct TextSource(Arc<dyn Fn(&Page, u16) -> Option<PageText> + Send + Sync>);

impl TextSource {
    pub fn new(f: impl Fn(&Page, u16) -> Option<PageText> + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    /// `own` = the turn of the page in the list.
    pub fn get(&self, page: &Page, own: u16) -> Option<PageText> {
        (self.0)(page, own)
    }
}

impl std::fmt::Debug for TextSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TextSource")
    }
}

/// Lines of a helper box file: `n<TAB>x0<TAB>y0<TAB>x1<TAB>y1<TAB>text` per line; a line that does not fit is skipped.
pub fn parse_boxes(tsv: &str) -> Vec<TextLine> {
    let mut out = Vec::new();
    for row in tsv.lines() {
        let mut f = row.splitn(6, '\t');
        let _n = f.next();
        let mut v = [0.0f32; 4];
        let mut ok = true;
        for slot in v.iter_mut() {
            match f.next().and_then(|t| t.trim().parse::<f32>().ok()).filter(|x| x.is_finite()) {
                Some(x) => *slot = x,
                None => ok = false,
            }
        }
        if let (true, Some(text)) = (ok, f.next()) {
            out.push(TextLine { x0: v[0], y0: v[1], x1: v[2], y1: v[3], text: text.to_owned() });
        }
    }
    out
}

/// Page geometry. `x`, `y`, `w`, `h`: the unrotated page box in PDF user space (origin at its lower left corner);
/// `rotate`: clockwise page rotation in degrees (0, 90, 180, 270). `px_w` / `px_h`: size of the shown picture in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub rotate: u32,
    pub px_w: f32,
    pub px_h: f32,
}

// Helvetica advance widths (1/1000 em) for codes 32..=126, from the Adobe core font metrics (hayro-font 0.6.0 generated/metrics.rs, HELVETICA).
const WIDTHS: [u16; 95] = [278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584];

/// Widest horizontal scale (percent) written; a wrong box must not make a huge or flat glyph run.
const TZ_MIN: f32 = 5.0;
const TZ_MAX: f32 = 1000.0;
/// Font size share of the box height; the baseline sits this far above the box bottom.
const SIZE_SHARE: f32 = 0.8;

/// ASCII text of `s` (curly quotes, dashes, bullet mapped, rest dropped).
fn ascii_of(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            ' '..='~' => Some(c),
            '\u{2018}' | '\u{2019}' => Some('\''),
            '\u{201C}' | '\u{201D}' => Some('"'),
            '\u{2013}' | '\u{2014}' | '\u{2212}' => Some('-'),
            '\u{00A0}' => Some(' '),
            _ => None,
        })
        .collect()
}

/// Width of ASCII `s` in 1/1000 em.
fn width_1000(s: &str) -> u32 {
    s.bytes().map(|b| WIDTHS[(b - 32) as usize] as u32).sum()
}

fn esc(s: &str, out: &mut Vec<u8>) {
    for b in s.bytes() {
        if matches!(b, b'(' | b')' | b'\\') {
            out.push(b'\\');
        }
        out.push(b);
    }
}

fn num(v: f32, out: &mut Vec<u8>) {
    let t = format!("{v:.3}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    out.extend_from_slice(if t.is_empty() || t == "-0" { "0" } else { t }.as_bytes());
}

/// Shown-page point (u right, v up, origin lower left of the shown page) to user space.
fn to_user(g: &Geometry, u: f32, v: f32) -> (f32, f32) {
    match g.rotate % 360 {
        90 => (g.x + g.w - v, g.y + u),
        180 => (g.x + g.w - u, g.y + g.h - v),
        270 => (g.x + v, g.y + g.h - u),
        _ => (g.x + u, g.y + v),
    }
}

/// Unit vectors of the shown page's right and up directions in user space.
fn axes(rotate: u32) -> ((f32, f32), (f32, f32)) {
    match rotate % 360 {
        90 => ((0.0, 1.0), (-1.0, 0.0)),
        180 => ((-1.0, 0.0), (0.0, -1.0)),
        270 => ((0.0, -1.0), (1.0, 0.0)),
        _ => ((1.0, 0.0), (0.0, 1.0)),
    }
}

/// Content stream bytes for `lines`; empty when no line has usable text or the geometry is degenerate.
pub fn content(lines: &[TextLine], g: &Geometry) -> Vec<u8> {
    let (dw, dh) = if g.rotate % 180 == 90 { (g.h, g.w) } else { (g.w, g.h) }; // shown page size
    if !(g.px_w > 0.0 && g.px_h > 0.0 && dw > 0.0 && dh > 0.0) {
        return Vec::new();
    }
    let (sx, sy) = (dw / g.px_w, dh / g.px_h);
    let ((rx, ry), (ux, uy)) = axes(g.rotate);
    let mut body: Vec<u8> = Vec::new();
    for l in lines {
        let t = ascii_of(&l.text);
        let wd = width_1000(&t);
        let (bw, bh) = ((l.x1 - l.x0) * sx, (l.y1 - l.y0) * sy);
        if t.trim().is_empty() || wd == 0 || !(bw > 0.0 && bh > 0.0) {
            continue;
        }
        let fs = bh * SIZE_SHARE;
        let tz = (100.0 * bw / (wd as f32 * fs / 1000.0)).clamp(TZ_MIN, TZ_MAX);
        let (e, f) = to_user(g, l.x0 * sx, dh - l.y1 * sy + (1.0 - SIZE_SHARE) * bh);
        body.extend_from_slice(format!("/{FONT_NAME} ").as_bytes());
        num(fs, &mut body);
        body.extend_from_slice(b" Tf\n");
        num(tz, &mut body);
        body.extend_from_slice(b" Tz\n");
        for v in [rx, ry, ux, uy] {
            num(v, &mut body);
            body.push(b' ');
        }
        num(e, &mut body);
        body.push(b' ');
        num(f, &mut body);
        body.extend_from_slice(b" Tm\n(");
        esc(&t, &mut body);
        body.extend_from_slice(b") Tj\n");
    }
    if body.is_empty() {
        return body;
    }
    let mut out = b"q\nBT\n3 Tr\n".to_vec();
    out.extend_from_slice(&body);
    out.extend_from_slice(b"ET\nQ\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(rotate: u32) -> Geometry {
        // page 200 x 100 (unrotated) at origin (10, 20); picture shows it at 4 px per unit
        let (w, h) = (200.0, 100.0);
        let (pw, ph) = if rotate % 180 == 90 { (h * 4.0, w * 4.0) } else { (w * 4.0, h * 4.0) };
        Geometry { x: 10.0, y: 20.0, w, h, rotate, px_w: pw, px_h: ph }
    }

    fn line(t: &str) -> TextLine {
        TextLine { x0: 40.0, y0: 40.0, x1: 240.0, y1: 80.0, text: t.into() }
    }

    fn s(v: Vec<u8>) -> String {
        String::from_utf8(v).unwrap()
    }

    #[test]
    fn widths_match_helvetica() {
        assert_eq!(width_1000("A"), 667);
        assert_eq!(width_1000("i"), 222);
        assert_eq!(width_1000(" W"), 278 + 944);
    }

    #[test]
    fn upright_page_matrix() {
        let out = s(content(&[line("Hi")], &g(0)));
        // box 200 x 40 px = 50 x 10 units; size 8; baseline 2 above the box bottom; box bottom = 100 - 20 = 80 from page bottom
        assert!(out.starts_with("q\nBT\n3 Tr\n/RsTx 8 Tf\n"), "{out}");
        assert!(out.contains("1 0 0 1 20 102 Tm\n(Hi) Tj\n"), "{out}");
        assert!(out.ends_with("ET\nQ\n"));
        // width: (722 + 222) * 8 / 1000 = 7.552; Tz = 100 * 50 / 7.552 = 662.07
        assert!(out.contains("662.076 Tz"), "{out}");
    }

    #[test]
    fn turned_pages_keep_text_inside_and_upright_as_shown() {
        // the baseline origin of the shown picture point (40 px, 80 px) is the same shown point for every turn
        for r in [0u32, 90, 180, 270] {
            let out = s(content(&[line("x")], &g(r)));
            let tm = out.lines().find(|l| l.ends_with(" Tm")).unwrap();
            let v: Vec<f32> = tm.split(' ').take(6).map(|x| x.parse().unwrap()).collect();
            let dh = if r % 180 == 90 { 200.0 } else { 100.0 };
            let (u, vv) = (10.0f32, dh - 20.0 + 2.0); // shown units
            let (ex, ey) = to_user(&g(r), u, vv);
            assert!((v[4] - ex).abs() < 0.01 && (v[5] - ey).abs() < 0.01, "r={r} {tm}");
            assert!(v[4] >= 10.0 && v[4] <= 210.0 && v[5] >= 20.0 && v[5] <= 120.0, "r={r} {tm}");
            // right axis of the shown page is perpendicular to the up axis and both unit length
            assert!((v[0] * v[2] + v[1] * v[3]).abs() < 1e-6 && (v[0].hypot(v[1]) - 1.0).abs() < 1e-6, "r={r}");
        }
    }

    #[test]
    fn rotation_axes() {
        // shown right = user up for 90 (page turned clockwise)
        assert_eq!(axes(90), ((0.0, 1.0), (-1.0, 0.0)));
        // the axes are the steps of the point map
        for r in [0u32, 90, 180, 270] {
            let (a, b, c) = (to_user(&g(r), 5.0, 5.0), to_user(&g(r), 6.0, 5.0), to_user(&g(r), 5.0, 6.0));
            let ((rx, ry), (ux, uy)) = axes(r);
            assert_eq!((b.0 - a.0, b.1 - a.1), (rx, ry), "r={r}");
            assert_eq!((c.0 - a.0, c.1 - a.1), (ux, uy), "r={r}");
        }
        // shown lower left corner (0, 0) is user lower right for 90, upper right for 180, upper left for 270
        assert_eq!(to_user(&g(90), 0.0, 0.0), (210.0, 20.0));
        assert_eq!(to_user(&g(180), 0.0, 0.0), (210.0, 120.0));
        assert_eq!(to_user(&g(270), 0.0, 0.0), (10.0, 120.0));
    }

    #[test]
    fn text_is_cleaned_and_escaped() {
        let out = s(content(&[line("a(b)\\\u{2019}\u{4E2D}\u{2014}")], &g(0)));
        assert!(out.contains("(a\\(b\\)\\\\'-) Tj"), "{out}");
    }

    #[test]
    fn boxes_file_is_parsed() {
        let v = parse_boxes("0\t10\t20\t110\t40\tHello there\n1\tx\t2\t3\t4\tbad\n2\t1\t2\t3\t4\n3\t1\t2\t3\t4\ta\tb\n");
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].x0, v[0].y1, v[0].text.as_str()), (10.0, 40.0, "Hello there"));
        assert_eq!(v[1].text, "a\tb");
    }

    #[test]
    fn unusable_input_gives_nothing() {
        assert!(content(&[line("   ")], &g(0)).is_empty());
        assert!(content(&[line("\u{4E2D}")], &g(0)).is_empty());
        assert!(content(&[], &g(0)).is_empty());
        let mut bad = g(0);
        bad.px_w = 0.0;
        assert!(content(&[line("x")], &bad).is_empty());
        let flat = TextLine { x0: 5.0, y0: 5.0, x1: 5.0, y1: 9.0, text: "x".into() };
        assert!(content(&[flat], &g(0)).is_empty());
    }
}
