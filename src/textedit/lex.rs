//! Content stream lexer with byte spans (E2a). hayro's `UntypedIter` gives no spans, and a rewrite must keep every byte
//! it does not touch. Reads operands and operators only; no PDF objects are built. Never panics: odd input ends a token.

/// One operand.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Num(f64),
    Name(Vec<u8>),
    /// A string; `len` = bytes after decoding (hex pairs, escapes).
    Str { len: usize },
    /// An array: the numbers in it, and how many of its strings are not empty (`TJ`).
    Array { nums: Vec<f64>, strings: usize },
    /// A dictionary or anything else.
    Other,
}

/// One instruction: operands then operator, `start..end` = all its bytes, `op_start..end` = the operator.
#[derive(Clone, Debug)]
pub struct Inst {
    pub start: usize,
    pub op_start: usize,
    pub end: usize,
    pub op: Vec<u8>,
    pub args: Vec<Arg>,
    /// Byte span of each operand, in the same order as `args`.
    pub spans: Vec<(usize, usize)>,
}

impl Inst {
    /// Numbers among the operands, in order.
    pub fn nums(&self) -> Vec<f64> {
        self.args.iter().filter_map(|a| if let Arg::Num(n) = a { Some(*n) } else { None }).collect()
    }
}

const NEST_MAX: usize = 16;

fn is_ws(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_delim(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

fn regular(b: u8) -> bool {
    !is_ws(b) && !is_delim(b)
}

fn skip_ws(d: &[u8], i: &mut usize) {
    while let Some(&b) = d.get(*i) {
        if is_ws(b) {
            *i += 1;
        } else if b == b'%' {
            while d.get(*i).is_some_and(|&c| c != b'\n' && c != b'\r') {
                *i += 1;
            }
        } else {
            break;
        }
    }
}

/// `(...)` from the open parenthesis: decoded length.
fn string(d: &[u8], i: &mut usize) -> usize {
    *i += 1;
    let (mut depth, mut len) = (1usize, 0usize);
    while let Some(&b) = d.get(*i) {
        *i += 1;
        match b {
            b'\\' => {
                // an escape is one byte, or up to 3 octal digits; a line break after it is dropped
                match d.get(*i) {
                    Some(b'0'..=b'7') => {
                        let mut n = 0;
                        while n < 3 && d.get(*i).is_some_and(|c| (b'0'..=b'7').contains(c)) {
                            *i += 1;
                            n += 1;
                        }
                        len += 1;
                    }
                    Some(b'\r') => {
                        *i += 1;
                        if d.get(*i) == Some(&b'\n') {
                            *i += 1;
                        }
                    }
                    Some(b'\n') => *i += 1,
                    Some(_) => {
                        *i += 1;
                        len += 1;
                    }
                    None => {}
                }
            }
            b'(' => {
                depth += 1;
                len += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return len;
                }
                len += 1;
            }
            _ => len += 1,
        }
    }
    len
}

/// `<...>` from the open bracket: decoded length.
fn hex(d: &[u8], i: &mut usize) -> usize {
    *i += 1;
    let mut digits = 0usize;
    while let Some(&b) = d.get(*i) {
        *i += 1;
        if b == b'>' {
            break;
        }
        if b.is_ascii_hexdigit() {
            digits += 1;
        }
    }
    digits.div_ceil(2)
}

/// `<<...>>` from the first bracket.
fn dict(d: &[u8], i: &mut usize) {
    *i += 2;
    let mut depth = 1usize;
    while depth > 0 {
        skip_ws(d, i);
        match d.get(*i) {
            None => return,
            Some(b'(') => {
                string(d, i);
            }
            Some(b'<') if d.get(*i + 1) == Some(&b'<') => {
                *i += 2;
                depth += 1;
            }
            Some(b'<') => {
                hex(d, i);
            }
            Some(b'>') if d.get(*i + 1) == Some(&b'>') => {
                *i += 2;
                depth -= 1;
            }
            Some(_) => *i += 1,
        }
        if depth > NEST_MAX * 4 {
            return;
        }
    }
}

fn token_end(d: &[u8], from: usize) -> usize {
    let mut j = from;
    while d.get(j).is_some_and(|&b| regular(b)) {
        j += 1;
    }
    j
}

/// `[...]` from the open bracket.
fn array(d: &[u8], i: &mut usize, depth: usize) -> Arg {
    *i += 1;
    let (mut nums, mut strings) = (Vec::new(), 0usize);
    loop {
        skip_ws(d, i);
        match d.get(*i) {
            None => break,
            Some(b']') => {
                *i += 1;
                break;
            }
            Some(b'(') => {
                if string(d, i) > 0 {
                    strings += 1;
                }
            }
            Some(b'<') if d.get(*i + 1) == Some(&b'<') => dict(d, i),
            Some(b'<') => {
                if hex(d, i) > 0 {
                    strings += 1;
                }
            }
            Some(b'[') if depth < NEST_MAX => {
                if let Arg::Array { nums: n, strings: s } = array(d, i, depth + 1) {
                    nums.extend(n);
                    strings += s;
                }
            }
            Some(b'/') => {
                *i = token_end(d, *i + 1);
            }
            Some(&b) if regular(b) => {
                let e = token_end(d, *i);
                if let Some(n) = std::str::from_utf8(&d[*i..e]).ok().and_then(|t| t.parse::<f64>().ok()) {
                    nums.push(n);
                }
                *i = e;
            }
            Some(_) => *i += 1,
        }
    }
    Arg::Array { nums, strings }
}

/// After the keyword `BI`: skips the dictionary and the data to `EI`. Returns the end.
fn inline_image(d: &[u8], from: usize) -> usize {
    let Some(id) = (from..d.len().saturating_sub(1)).find(|&k| d[k] == b'I' && d[k + 1] == b'D' && (k == 0 || is_ws(d[k - 1])) && d.get(k + 2).is_none_or(|&b| is_ws(b))) else {
        return d.len();
    };
    let data = id + 3;
    (data..d.len().saturating_sub(1)).find(|&k| d[k] == b'E' && d[k + 1] == b'I' && (k == 0 || is_ws(d[k - 1])) && d.get(k + 2).is_none_or(|&b| is_ws(b) || is_delim(b))).map_or(d.len(), |k| k + 2)
}

/// Every instruction of the stream, in order.
pub fn parse(d: &[u8]) -> Vec<Inst> {
    let (mut i, mut out) = (0usize, Vec::new());
    let (mut args, mut start): (Vec<Arg>, Option<usize>) = (Vec::new(), None);
    let mut spans: Vec<(usize, usize)> = Vec::new();
    loop {
        skip_ws(d, &mut i);
        let Some(&b) = d.get(i) else { break };
        let t0 = i;
        let arg = match b {
            b'/' => {
                i = token_end(d, i + 1);
                Some(Arg::Name(d[t0 + 1..i].to_vec()))
            }
            b'(' => Some(Arg::Str { len: string(d, &mut i) }),
            b'<' if d.get(i + 1) == Some(&b'<') => {
                dict(d, &mut i);
                Some(Arg::Other)
            }
            b'<' => Some(Arg::Str { len: hex(d, &mut i) }),
            b'[' => Some(array(d, &mut i, 0)),
            b if is_delim(b) => {
                // a stray closing bracket or brace
                i += 1;
                continue;
            }
            _ => {
                let e = token_end(d, i);
                i = e;
                match std::str::from_utf8(&d[t0..e]).ok().and_then(|t| t.parse::<f64>().ok()) {
                    Some(n) if n.is_finite() => Some(Arg::Num(n)),
                    _ => {
                        let op = d[t0..e].to_vec();
                        let end = if op == b"BI" { inline_image(d, e) } else { e };
                        i = end;
                        out.push(Inst { start: start.unwrap_or(t0), op_start: t0, end, op, args: std::mem::take(&mut args), spans: std::mem::take(&mut spans) });
                        start = None;
                        None
                    }
                }
            }
        };
        if let Some(a) = arg {
            start.get_or_insert(t0);
            args.push(a);
            spans.push((t0, i));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_block_has_spans() {
        let d = b"BT /F1 12 Tf 10 20 Td (Hi) Tj ET";
        let v = parse(d);
        let ops: Vec<&[u8]> = v.iter().map(|x| x.op.as_slice()).collect();
        assert_eq!(ops, [&b"BT"[..], b"Tf", b"Td", b"Tj", b"ET"]);
        let tj = &v[3];
        assert_eq!(&d[tj.start..tj.end], b"(Hi) Tj");
        assert_eq!(tj.args, [Arg::Str { len: 2 }]);
        assert_eq!(v[2].nums(), [10.0, 20.0]);
    }

    #[test]
    fn array_and_escapes() {
        let v = parse(b"[(A) -20 (B) <>] TJ (a\\)b) Tj");
        assert_eq!(v[0].args, [Arg::Array { nums: vec![-20.0], strings: 2 }]);
        assert_eq!(v[1].args, [Arg::Str { len: 3 }]);
    }

    #[test]
    fn inline_image_is_skipped() {
        let d = b"q BI /W 1 /H 1 /BPC 8 /CS /G ID \xff EI Q";
        let v = parse(d);
        let ops: Vec<&[u8]> = v.iter().map(|x| x.op.as_slice()).collect();
        assert_eq!(ops, [&b"q"[..], b"BI", b"Q"]);
    }
}
