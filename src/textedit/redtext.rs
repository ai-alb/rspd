//! Cuts glyphs out of the text of one show operator (redaction R2a, design.md "R2"). Pure: bytes in, bytes out.
//! The text of `Tj` is a string, of `TJ` an array of strings and numbers. Codes of the glyphs to cut are dropped and every
//! cut stretch leaves a `TJ` number as wide as the glyphs were, so the text after it keeps its place. Never panics.

/// One element of the text of a show operator.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Str(Vec<u8>),
    /// A `TJ` number: thousandths of the font size, positive = the next glyph moves left.
    Num(f64),
}

fn is_ws(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

fn skip_ws(d: &[u8], i: &mut usize) {
    while d.get(*i).is_some_and(|&b| is_ws(b)) {
        *i += 1;
    }
}

/// Nesting of parentheses in one literal string, at most.
const NEST_MAX: usize = 64;
/// Pieces at most (a hostile stream).
const PIECES_MAX: usize = 200_000;

/// A literal string at `d[*i] == '('`; leaves `*i` after the closing parenthesis.
fn literal(d: &[u8], i: &mut usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut depth = 1usize;
    *i += 1;
    while let Some(&b) = d.get(*i) {
        *i += 1;
        match b {
            b'(' => {
                depth += 1;
                if depth > NEST_MAX {
                    return None;
                }
                out.push(b);
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(out);
                }
                out.push(b);
            }
            b'\\' => {
                let e = *d.get(*i)?;
                *i += 1;
                match e {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    b'0'..=b'7' => {
                        let mut v = u32::from(e - b'0');
                        for _ in 0..2 {
                            match d.get(*i) {
                                Some(&c @ b'0'..=b'7') => {
                                    v = v * 8 + u32::from(c - b'0');
                                    *i += 1;
                                }
                                _ => break,
                            }
                        }
                        out.push((v & 0xff) as u8);
                    }
                    // a backslash before a line end continues the string on the next line
                    b'\r' => {
                        if d.get(*i) == Some(&b'\n') {
                            *i += 1;
                        }
                    }
                    b'\n' => {}
                    other => out.push(other),
                }
            }
            // a line end inside a string is one \n
            b'\r' => {
                if d.get(*i) == Some(&b'\n') {
                    *i += 1;
                }
                out.push(b'\n');
            }
            _ => out.push(b),
        }
    }
    None
}

/// A hex string at `d[*i] == '<'`; leaves `*i` after `>`.
fn hex(d: &[u8], i: &mut usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut half: Option<u8> = None;
    *i += 1;
    while let Some(&b) = d.get(*i) {
        *i += 1;
        let v = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            b'>' => {
                if let Some(h) = half {
                    out.push(h << 4);
                }
                return Some(out);
            }
            c if is_ws(c) => continue,
            _ => return None,
        };
        match half.take() {
            Some(h) => out.push(h << 4 | v),
            None => half = Some(v),
        }
    }
    None
}

fn number(d: &[u8], i: &mut usize) -> Option<f64> {
    let a = *i;
    while d.get(*i).is_some_and(|&b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.')) {
        *i += 1;
    }
    let n: f64 = std::str::from_utf8(d.get(a..*i)?).ok()?.parse().ok()?;
    n.is_finite().then_some(n)
}

/// Reads the text operand `d`: one string, or an array of strings and numbers. `None` for anything else.
pub fn parse(d: &[u8]) -> Option<Vec<Piece>> {
    let mut i = 0usize;
    skip_ws(d, &mut i);
    let mut out = Vec::new();
    match d.get(i)? {
        b'(' => out.push(Piece::Str(literal(d, &mut i)?)),
        b'<' if d.get(i + 1) != Some(&b'<') => out.push(Piece::Str(hex(d, &mut i)?)),
        b'[' => {
            i += 1;
            loop {
                skip_ws(d, &mut i);
                match d.get(i)? {
                    b']' => {
                        i += 1;
                        break;
                    }
                    b'(' => out.push(Piece::Str(literal(d, &mut i)?)),
                    b'<' if d.get(i + 1) != Some(&b'<') => out.push(Piece::Str(hex(d, &mut i)?)),
                    b'0'..=b'9' | b'+' | b'-' | b'.' => out.push(Piece::Num(number(d, &mut i)?)),
                    _ => return None,
                }
                if out.len() > PIECES_MAX {
                    return None;
                }
            }
        }
        _ => return None,
    }
    skip_ws(d, &mut i);
    (i == d.len()).then_some(out)
}

/// Number of codes in the strings of `p` when every code is `code_len` bytes. `None` when a string does not divide: the
/// code length is then not known and the caller refuses the page.
pub fn codes(p: &[Piece], code_len: usize) -> Option<usize> {
    if code_len == 0 {
        return None;
    }
    let mut n = 0usize;
    for x in p {
        if let Piece::Str(s) = x {
            if s.len() % code_len != 0 {
                return None;
            }
            n += s.len() / code_len;
        }
    }
    Some(n)
}

fn num(v: f64) -> String {
    let t = format!("{v:.3}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    if t.is_empty() || t == "-" || t == "-0" { "0".to_owned() } else { t.to_owned() }
}

/// The array that draws `p` without the codes flagged in `gone`, as text (`[<hex> n <hex>]`), to be followed by `TJ`.
/// `adv[k]` = advance of code `k` in `TJ` units (1000 = one font size). `None` when `gone` or `adv` do not have one entry
/// per code, or a number is not finite.
pub fn cut(p: &[Piece], code_len: usize, gone: &[bool], adv: &[f64]) -> Option<Vec<u8>> {
    let n = codes(p, code_len)?;
    if gone.len() != n || adv.len() != n || adv.iter().any(|a| !a.is_finite()) {
        return None;
    }
    let (mut out, mut cur): (Vec<Piece>, Vec<u8>) = (Vec::new(), Vec::new());
    // the `TJ` number owed before the next kept code: positive = move left
    let mut shift = 0.0_f64;
    let mut k = 0usize;
    let flush = |out: &mut Vec<Piece>, cur: &mut Vec<u8>| {
        if !cur.is_empty() {
            out.push(Piece::Str(std::mem::take(cur)));
        }
    };
    for x in p {
        match x {
            Piece::Num(v) => shift += v,
            Piece::Str(s) => {
                for code in s.chunks(code_len) {
                    if gone[k] {
                        shift -= adv[k];
                    } else {
                        if shift.abs() > 1e-6 {
                            flush(&mut out, &mut cur);
                            out.push(Piece::Num(shift));
                        }
                        shift = 0.0;
                        cur.extend_from_slice(code);
                    }
                    k += 1;
                }
            }
        }
    }
    flush(&mut out, &mut cur);
    if shift.abs() > 1e-6 {
        out.push(Piece::Num(shift));
    }
    let mut text = String::from("[");
    for (j, x) in out.iter().enumerate() {
        if j > 0 {
            text.push(' ');
        }
        match x {
            Piece::Str(s) => {
                text.push('<');
                for b in s {
                    text.push_str(&format!("{b:02X}"));
                }
                text.push('>');
            }
            Piece::Num(v) => text.push_str(&num(*v)),
        }
    }
    text.push(']');
    Some(text.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(b: &[u8]) -> Piece {
        Piece::Str(b.to_vec())
    }

    #[test]
    fn parses_literal_with_escapes() {
        assert_eq!(parse(b"(a\\(b\\)\\101\\n(x))").unwrap(), vec![s(b"a(b)A\n(x)")]);
        assert_eq!(parse(b" (a\\\nb) ").unwrap(), vec![s(b"ab")]);
    }

    #[test]
    fn parses_hex_and_array() {
        assert_eq!(parse(b"<48 65 6C6>").unwrap(), vec![s(b"Hel`")]);
        assert_eq!(parse(b"[(A) -120 <42> 3.5 ()]").unwrap(), vec![s(b"A"), Piece::Num(-120.0), s(b"B"), Piece::Num(3.5), s(b"")]);
    }

    #[test]
    fn refuses_odd_operands() {
        assert!(parse(b"/Name").is_none());
        assert!(parse(b"<< /A 1 >>").is_none());
        assert!(parse(b"[(A) /N]").is_none());
        assert!(parse(b"(unclosed").is_none());
        assert!(parse(b"(A) (B)").is_none());
        assert!(parse(b"[(A)").is_none());
    }

    #[test]
    fn cuts_middle_and_keeps_place() {
        let p = parse(b"(abcd)").unwrap();
        let out = cut(&p, 1, &[false, true, true, false], &[500.0, 400.0, 300.0, 500.0]).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "[<61> -700 <64>]");
    }

    #[test]
    fn cut_at_end_still_moves_on() {
        let p = parse(b"(ab)").unwrap();
        let out = cut(&p, 1, &[false, true], &[500.0, 250.5]).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "[<61> -250.5]");
    }

    #[test]
    fn cut_all_and_nothing() {
        let p = parse(b"(ab)").unwrap();
        assert_eq!(String::from_utf8(cut(&p, 1, &[true, true], &[500.0, 500.0]).unwrap()).unwrap(), "[-1000]");
        assert_eq!(String::from_utf8(cut(&p, 1, &[false, false], &[500.0, 500.0]).unwrap()).unwrap(), "[<6162>]");
    }

    #[test]
    fn existing_numbers_merge_with_cut_advance() {
        let p = parse(b"[(a) 100 (b) -50 (c)]").unwrap();
        let out = cut(&p, 1, &[false, true, false], &[500.0, 400.0, 500.0]).unwrap();
        // 100 left, then b cut (400 right), then 50 right: net 350 right before c
        assert_eq!(String::from_utf8(out).unwrap(), "[<61> -350 <63>]");
    }

    #[test]
    fn two_byte_codes() {
        let p = parse(b"<00480049004A>").unwrap();
        assert_eq!(codes(&p, 2), Some(3));
        let out = cut(&p, 2, &[false, true, false], &[1000.0, 600.0, 1000.0]).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), "[<0048> -600 <004A>]");
        assert_eq!(codes(&parse(b"<004800>").unwrap(), 2), None);
    }

    #[test]
    fn wrong_lengths_refused() {
        let p = parse(b"(ab)").unwrap();
        assert!(cut(&p, 1, &[true], &[1.0, 2.0]).is_none());
        assert!(cut(&p, 1, &[true, false], &[1.0, f64::NAN]).is_none());
        assert!(cut(&p, 0, &[true, false], &[1.0, 2.0]).is_none());
    }
}
