//! Pictures and drawing objects (`Do`) of a page as boxes the person can move, scale, turn or delete (picture tool P1,
//! design.md "v7.3"). `scan` lists every `Do` with the matrix that puts its unit square on the page; `apply` wraps an
//! edited `Do` in `q <matrix> cm ... Q` (the matrix works in the space the `Do` is drawn in) or removes it. Pure, unit
//! tests. Fails closed: an edit whose picture is not on the page is an error, never dropped.

use super::apply::{inv, mul, Mat};
use super::lex::{self, Arg};

/// Saved states kept (the PDF limit is 28).
const MAX_STACK: usize = 256;

/// One `Do` of the page content, in drawing order.
#[derive(Clone, Debug)]
pub struct PicBox {
    /// Place among the `Do` of the content (0 = the first).
    pub n: usize,
    #[allow(dead_code)] // read by the tests, kept to name an object in messages
    pub name: Vec<u8>,
    /// All bytes of the instruction (`/Name Do`).
    pub start: usize,
    pub end: usize,
    /// Unit square of the object to device space.
    pub dev: Mat,
}

/// What was done to one object.
#[derive(Clone, Debug, PartialEq)]
pub struct PicEdit {
    pub n: usize,
    /// Where the object goes: a transform in device space (points from the top left of the page as turned).
    pub t: Mat,
    /// False = the object is deleted.
    pub keep: bool,
}

/// Lists the `Do` of `d` (`init` = user space to device).
pub fn scan(d: &[u8], init: &Mat) -> Result<Vec<PicBox>, String> {
    let mut ctm: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut stack: Vec<Mat> = Vec::new();
    let mut out = Vec::new();
    for i in lex::parse(d) {
        match i.op.as_slice() {
            b"q" => {
                if stack.len() >= MAX_STACK {
                    return Err("The page nests more saved states than the program reads.".to_owned());
                }
                stack.push(ctm);
            }
            b"Q" => {
                if let Some(m) = stack.pop() {
                    ctm = m;
                }
            }
            b"cm" => {
                let n = i.nums();
                if n.len() == 6 && n.iter().all(|v| v.is_finite()) {
                    ctm = mul(&ctm, &[n[0], n[1], n[2], n[3], n[4], n[5]]);
                }
            }
            b"Do" => {
                if let Some(Arg::Name(name)) = i.args.first() {
                    out.push(PicBox { n: out.len(), name: name.clone(), start: i.start, end: i.end, dev: mul(init, &ctm) });
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// A number for a content stream: no exponent, no trailing zeros.
fn num(v: f64) -> String {
    let t = format!("{v:.6}");
    let t = t.trim_end_matches('0').trim_end_matches('.');
    if t.is_empty() || t == "-" || t == "-0" { "0".to_owned() } else { t.to_owned() }
}

/// `d` with the edits applied. `Err` when an edit names an object the page does not have, or has no usable matrix.
pub fn apply(d: &[u8], init: &Mat, edits: &[PicEdit]) -> Result<Vec<u8>, String> {
    let boxes = scan(d, init)?;
    if let Some(e) = edits.iter().find(|e| !boxes.iter().any(|b| b.n == e.n)) {
        return Err(format!("Picture {} of the edit is not on the page.", e.n + 1));
    }
    let mut out = Vec::with_capacity(d.len() + 80 * edits.len());
    let mut at = 0;
    for b in &boxes {
        let Some(e) = edits.iter().find(|e| e.n == b.n) else { continue };
        out.extend_from_slice(d.get(at..b.start).ok_or("A picture is out of range.")?);
        if e.keep {
            if !e.t.iter().all(|v| v.is_finite()) {
                return Err("The picture has no usable place.".to_owned());
            }
            let back = inv(&b.dev).ok_or("A picture has no usable place on the page.")?;
            let x = mul(&back, &mul(&e.t, &b.dev));
            let nums: Vec<String> = x.iter().map(|v| num(*v)).collect();
            out.extend_from_slice(format!("q {} cm ", nums.join(" ")).as_bytes());
            out.extend_from_slice(d.get(b.start..b.end).ok_or("A picture is out of range.")?);
            out.extend_from_slice(b" Q");
        } else {
            out.push(b' ');
        }
        at = b.end;
    }
    out.extend_from_slice(d.get(at..).ok_or("A picture is out of range.")?);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    const INIT: Mat = [1.0, 0.0, 0.0, -1.0, 0.0, 792.0];

    fn close(a: &Mat, b: &Mat) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-3)
    }

    #[test]
    fn scan_lists_dos_in_order() {
        let d = b"q 100 0 0 50 10 20 cm /Im1 Do Q /Fm2 Do";
        let s = scan(d, &INIT).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].name, b"Im1");
        assert_eq!(s[1].n, 1);
        assert!(close(&s[0].dev, &mul(&INIT, &[100.0, 0.0, 0.0, 50.0, 10.0, 20.0])));
        assert!(close(&s[1].dev, &INIT));
    }

    #[test]
    fn move_puts_the_object_where_t_says() {
        let d = b"q 100 0 0 50 10 20 cm /Im1 Do Q";
        let before = scan(d, &INIT).unwrap()[0].dev;
        let t: Mat = [1.0, 0.0, 0.0, 1.0, 30.0, -12.0];
        let out = apply(d, &INIT, &[PicEdit { n: 0, t, keep: true }]).unwrap();
        let after = scan(&out, &INIT).unwrap();
        assert_eq!(after.len(), 1);
        assert!(close(&after[0].dev, &mul(&t, &before)));
    }

    #[test]
    fn turn_and_scale_in_a_turned_page() {
        let init: Mat = [0.0, 1.0, 1.0, 0.0, 0.0, 0.0];
        let d = b"1 0 0 1 5 5 cm q 40 0 0 40 100 100 cm /A Do Q q 2 0 0 2 0 0 cm /B Do Q";
        let t: Mat = [0.0, 1.5, -1.5, 0.0, 60.0, 10.0];
        let boxes = scan(d, &init).unwrap();
        let out = apply(d, &init, &[PicEdit { n: 1, t, keep: true }]).unwrap();
        let after = scan(&out, &init).unwrap();
        assert!(close(&after[0].dev, &boxes[0].dev), "the other object stays");
        assert!(close(&after[1].dev, &mul(&t, &boxes[1].dev)));
    }

    #[test]
    fn delete_removes_only_that_do() {
        let d = b"/A Do /B Do /C Do";
        let out = apply(d, &ID, &[PicEdit { n: 1, t: ID, keep: false }]).unwrap();
        let s = scan(&out, &ID).unwrap();
        assert_eq!(s.iter().map(|b| b.name.clone()).collect::<Vec<_>>(), vec![b"A".to_vec(), b"C".to_vec()]);
    }

    #[test]
    fn missing_object_is_an_error() {
        assert!(apply(b"/A Do", &ID, &[PicEdit { n: 3, t: ID, keep: true }]).is_err());
    }

    #[test]
    fn no_edits_keeps_every_byte() {
        let d = b"q 1 0 0 1 0 0 cm /A Do Q\n(x) Tj";
        assert_eq!(apply(d, &ID, &[]).unwrap(), d.to_vec());
    }

    #[test]
    fn numbers_have_no_exponent() {
        assert_eq!(num(0.0000001), "0");
        assert_eq!(num(-0.5), "-0.5");
        assert_eq!(num(12.0), "12");
    }
}
