//! Walks a content stream and lists the text-showing operators that draw glyphs (E2a), with the graphics state a copy of
//! the text needs (font, size, spacing, render mode, fill colour). No matrices: the place of a run comes from the
//! interpreter (`find.rs`), only the state that decides how the text looks is kept here. Then `rewrite` hides chosen
//! operators and appends moved copies. Pure, unit tests.

use super::lex::{self, Arg, Inst};

/// Saved states kept (the PDF limit is 28).
const MAX_STACK: usize = 256;

/// The text-showing operators.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShowOp {
    Tj,
    TJ,
    Quote,
    DoubleQuote,
}

/// One operator that draws glyphs.
#[derive(Clone, Debug)]
pub struct Show {
    pub op: ShowOp,
    /// All bytes of the instruction (operands and operator).
    pub start: usize,
    pub end: usize,
    /// Span of the string or array that holds the text.
    pub text: (usize, usize),
    pub font: Option<Vec<u8>>,
    pub size: f64,
    pub tc: f64,
    pub tw: f64,
    pub tr: i64,
    /// Fill colour: the `cs` and the `sc` / `g` / `rg` / `k` instruction that set it (byte spans).
    pub cs: Option<(usize, usize)>,
    pub val: Option<(usize, usize)>,
    /// Number of device runs this operator makes: 2 for fill + stroke.
    pub runs: usize,
}

/// One `Do` of the page (R6c): the name and the text state a form drawn there inherits (hayro runs a form with the
/// caller's graphics state), so a copy of the form's cut stream can start with the same state.
#[derive(Clone, Debug)]
pub struct DoCall {
    pub name: Vec<u8>,
    pub start: usize,
    pub end: usize,
    pub font: Option<Vec<u8>>,
    pub size: f64,
    pub tc: f64,
    pub tw: f64,
    pub tr: i64,
    pub cs: Option<(usize, usize)>,
    pub val: Option<(usize, usize)>,
}

/// What the walk found.
pub struct Walk {
    pub shows: Vec<Show>,
    /// Invisible text (`Tr` 3 and 7, an OCR layer), one run each: only the cut under a black box reads these (R5a).
    pub hidden: Vec<Show>,
    /// The page calls `Do`: a form may hold text the walk does not see.
    pub has_do: bool,
    /// Every `Do` with a name operand, in stream order.
    pub dos: Vec<DoCall>,
}

#[derive(Clone)]
struct Gs {
    font: Option<Vec<u8>>,
    size: f64,
    tc: f64,
    tw: f64,
    tr: i64,
    cs: Option<(usize, usize)>,
    val: Option<(usize, usize)>,
}

fn num(i: &Inst, k: usize) -> Option<f64> {
    match i.args.get(k) {
        Some(Arg::Num(n)) => Some(*n),
        _ => None,
    }
}

/// Walks `d`.
pub fn walk(d: &[u8]) -> Walk {
    walk_from(d, None)
}

/// Walks the content `d` of a form that is drawn by `from` (R6c-3c): hayro runs a form with the graphics state of its caller,
/// so the text state at the `Do` (font, size, `Tc`, `Tw`, `Tr`) is where the form starts. The colour spans point into the
/// caller's bytes and are not carried over. `None` = a page, which starts with the defaults.
pub fn walk_from(d: &[u8], from: Option<&DoCall>) -> Walk {
    let mut gs = match from {
        Some(c) => Gs { font: c.font.clone(), size: c.size, tc: c.tc, tw: c.tw, tr: c.tr, cs: None, val: None },
        None => Gs { font: None, size: 1.0, tc: 0.0, tw: 0.0, tr: 0, cs: None, val: None },
    };
    let mut stack: Vec<Gs> = Vec::new();
    let (mut shows, mut hidden, mut has_do, mut dos) = (Vec::new(), Vec::new(), false, Vec::new());
    for i in lex::parse(d) {
        let span = (i.start, i.end);
        let mut show: Option<(ShowOp, usize)> = None;
        match i.op.as_slice() {
            b"q" => {
                if stack.len() < MAX_STACK {
                    stack.push(gs.clone());
                }
            }
            b"Q" => {
                if let Some(g) = stack.pop() {
                    gs = g;
                }
            }
            b"Tf" => {
                if let (Some(Arg::Name(n)), Some(s)) = (i.args.first(), num(&i, 1)) {
                    gs.font = Some(n.clone());
                    gs.size = s;
                }
            }
            b"Tc" => gs.tc = num(&i, 0).unwrap_or(gs.tc),
            b"Tw" => gs.tw = num(&i, 0).unwrap_or(gs.tw),
            b"Tr" => gs.tr = num(&i, 0).map_or(gs.tr, |n| n as i64),
            b"g" | b"rg" | b"k" => {
                gs.cs = None;
                gs.val = Some(span);
            }
            b"cs" => {
                gs.cs = Some(span);
                gs.val = None;
            }
            b"sc" | b"scn" => gs.val = Some(span),
            b"Do" => {
                has_do = true;
                if let Some(Arg::Name(n)) = i.args.first() {
                    dos.push(DoCall { name: n.clone(), start: i.start, end: i.end, font: gs.font.clone(), size: gs.size, tc: gs.tc, tw: gs.tw, tr: gs.tr, cs: gs.cs, val: gs.val });
                }
            }
            b"Tj" => show = Some((ShowOp::Tj, 0)),
            b"TJ" => show = Some((ShowOp::TJ, 0)),
            b"'" => show = Some((ShowOp::Quote, 0)),
            b"\"" => {
                gs.tw = num(&i, 0).unwrap_or(gs.tw);
                gs.tc = num(&i, 1).unwrap_or(gs.tc);
                show = Some((ShowOp::DoubleQuote, 2));
            }
            _ => {}
        }
        let Some((op, k)) = show else { continue };
        let holds_glyphs = match i.args.get(k) {
            Some(Arg::Str { len }) => *len > 0,
            Some(Arg::Array { strings, .. }) => *strings > 0,
            _ => false,
        };
        if !holds_glyphs {
            continue;
        }
        let Some(&text) = i.spans.get(k) else { continue };
        // invisible (3) and clip only (7) text reaches the interpreter's device as hidden: not a run of `shows`
        let hid = gs.tr == 3 || gs.tr == 7;
        let entry = Show {
            op,
            start: i.start,
            end: i.end,
            text,
            font: gs.font.clone(),
            size: gs.size,
            tc: gs.tc,
            tw: gs.tw,
            tr: gs.tr,
            cs: gs.cs,
            val: gs.val,
            runs: if gs.tr == 2 || gs.tr == 6 { 2 } else { 1 },
        };
        if hid {
            hidden.push(entry);
        } else {
            shows.push(entry);
        }
    }
    Walk { shows, hidden, has_do, dos }
}

/// `d` wrapped so that nothing it leaves behind (a `cm` never undone, a clip, colours, an unclosed `q`) reaches what is
/// appended after it: the page's own drawing runs inside `q` ... `Q`, and every `q` it left open is closed. Copies, new
/// text and black boxes are computed from the page's initial transform, so they must be drawn in that state. Empty
/// content stays empty.
pub fn closed(d: &[u8]) -> Vec<u8> {
    if d.iter().all(u8::is_ascii_whitespace) {
        return d.to_vec();
    }
    let mut depth = 0usize;
    for i in lex::parse(d) {
        match i.op.as_slice() {
            b"q" => depth += 1,
            b"Q" => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    let mut out = Vec::with_capacity(d.len() + 8 + 2 * depth);
    out.extend_from_slice(b"q\n");
    out.extend_from_slice(d);
    out.push(b'\n');
    for _ in 0..=depth {
        out.extend_from_slice(b"Q\n");
    }
    out
}

/// A copy of text to draw at the end of the page: the operator `show` of the walk, with the matrix that puts it where
/// the first glyph of the run goes (`ctm` = the six numbers of a `cm`, built by the caller from the glyph transform).
pub struct Copy {
    pub show: usize,
    pub ctm: [f64; 6],
}

fn n(x: f64) -> String {
    if x == x.trunc() && x.abs() < 1e12 {
        format!("{}", x as i64)
    } else {
        let t = format!("{x:.6}");
        t.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// `d` with the operators in `hide` shown invisible (the text advance stays, so following operators keep their place)
/// and the `copies` appended. `None` when a number cannot be written (not finite) or a show index is out of range.
pub fn rewrite(d: &[u8], w: &Walk, hide: &[usize], copies: &[Copy]) -> Option<Vec<u8>> {
    let mut order: Vec<usize> = hide.to_vec();
    order.sort_unstable();
    order.dedup();
    let mut out = Vec::with_capacity(d.len() + 64 * (hide.len() + copies.len()));
    let mut at = 0usize;
    for &k in &order {
        let s = w.shows.get(k)?;
        out.extend_from_slice(d.get(at..s.start)?);
        out.extend_from_slice(b"3 Tr ");
        out.extend_from_slice(d.get(s.start..s.end)?);
        out.extend_from_slice(format!(" {} Tr", s.tr).as_bytes());
        at = s.end;
    }
    out.extend_from_slice(d.get(at..)?);
    for c in copies {
        let s = w.shows.get(c.show)?;
        let font = s.font.as_ref()?;
        if c.ctm.iter().any(|v| !v.is_finite()) || !(s.size.abs() > f64::EPSILON) {
            return None;
        }
        out.extend_from_slice(b"\nq ");
        for v in c.ctm {
            out.extend_from_slice(n(v).as_bytes());
            out.push(b' ');
        }
        out.extend_from_slice(b"cm\nBT\n/");
        out.extend_from_slice(font);
        out.extend_from_slice(format!(" 1 Tf {} Tc {} Tw 100 Tz 0 Ts {} Tr 1 0 0 1 0 0 Tm\n", n(s.tc / s.size), n(s.tw / s.size), s.tr).as_bytes());
        for (a, b) in [s.cs, s.val].into_iter().flatten() {
            out.extend_from_slice(d.get(a..b)?);
            out.push(b'\n');
        }
        out.extend_from_slice(d.get(s.text.0..s.text.1)?);
        out.extend_from_slice(if s.op == ShowOp::TJ { b" TJ\nET\nQ" } else { b" Tj\nET\nQ" });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &[u8] = b"q 1 0 0 rg BT /F1 12 Tf 1 Tc 10 20 Td (Hi) Tj [(A) -20 (B)] TJ () Tj ET Q BT 3 Tr (x) Tj ET";

    #[test]
    fn lists_glyph_shows_only() {
        let w = walk(PAGE);
        assert_eq!(w.shows.len(), 2);
        assert_eq!(w.shows[0].op, ShowOp::Tj);
        assert_eq!(w.shows[1].op, ShowOp::TJ);
        assert_eq!(w.shows[0].font.as_deref(), Some(&b"F1"[..]));
        assert_eq!(w.shows[0].size, 12.0);
        assert_eq!(w.shows[0].tc, 1.0);
        assert_eq!(&PAGE[w.shows[0].start..w.shows[0].end], b"(Hi) Tj");
        let v = w.shows[0].val.unwrap();
        assert_eq!(&PAGE[v.0..v.1], b"1 0 0 rg");
    }

    #[test]
    fn do_calls_carry_state() {
        let d = b"BT /F1 9 Tf 2 Tr ET q 0 g /Fm0 Do Q /Im1 Do 5 Do";
        let w = walk(d);
        assert!(w.has_do);
        assert_eq!(w.dos.len(), 2);
        assert_eq!(w.dos[0].name, b"Fm0".to_vec());
        assert_eq!(w.dos[0].font.as_deref(), Some(&b"F1"[..]));
        assert_eq!((w.dos[0].size, w.dos[0].tr), (9.0, 2));
        assert_eq!(&d[w.dos[0].start..w.dos[0].end], b"/Fm0 Do");
        let v = w.dos[0].val.unwrap();
        assert_eq!(&d[v.0..v.1], b"0 g");
        assert_eq!(w.dos[1].name, b"Im1".to_vec());
        assert!(w.dos[1].val.is_none());
    }

    #[test]
    fn closed_wraps_and_closes_open_q() {
        assert_eq!(closed(b"1 0 0 -1 0 792 cm BT ET"), b"q\n1 0 0 -1 0 792 cm BT ET\nQ\n".to_vec());
        assert_eq!(closed(b"q q 1 0 0 1 5 5 cm Q"), b"q\nq q 1 0 0 1 5 5 cm Q\nQ\nQ\n".to_vec());
        // a stray Q does not count below zero
        assert_eq!(closed(b"Q Q"), b"q\nQ Q\nQ\n".to_vec());
        assert!(closed(b"  \n").iter().all(u8::is_ascii_whitespace));
        assert!(closed(b"").is_empty());
    }

    #[test]
    fn state_comes_back_after_q() {
        let w = walk(b"BT /F1 10 Tf q /F2 20 Tf Q (a) Tj ET");
        assert_eq!(w.shows[0].font.as_deref(), Some(&b"F1"[..]));
        assert_eq!(w.shows[0].size, 10.0);
    }

    #[test]
    fn rewrite_hides_and_copies() {
        let w = walk(PAGE);
        let out = rewrite(PAGE, &w, &[0], &[Copy { show: 0, ctm: [1.0, 0.0, 0.0, 1.0, 5.5, 0.0] }]).unwrap();
        let t = String::from_utf8(out).unwrap();
        assert!(t.contains("3 Tr (Hi) Tj 0 Tr [(A)"));
        assert!(t.contains("\nq 1 0 0 1 5.5 0 cm\nBT\n/F1 1 Tf 0.083333 Tc 0 Tw 100 Tz 0 Ts 0 Tr"));
        assert!(t.ends_with("(Hi) Tj\nET\nQ"));
    }
}
