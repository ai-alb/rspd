//! Pictures under black boxes (redaction R3a, design.md "R3"). Finds the `Do` of pictures that lie under a box, with the
//! matrix that puts the picture on the page, and paints the pixels under a box black. Pure, unit tests. Fails closed: an
//! inline picture under a box, or a picture drawn twice (once under a box, once not), is refused.

use super::apply::{mul, Mat, Redact};
use super::lex::{self, Arg};

/// Saved states kept (the PDF limit is 28).
const MAX_STACK: usize = 256;

/// One `Do` that draws a picture under a box.
#[derive(Clone, Debug)]
pub struct ImgHit {
    /// All bytes of the instruction (`/Name Do`).
    pub start: usize,
    pub end: usize,
    pub name: Vec<u8>,
    /// Unit square of the picture to device space.
    pub dev: Mat,
}

/// What the scan found.
#[derive(Debug)]
pub struct ImgScan {
    pub hits: Vec<ImgHit>,
}

/// Box (min x, min y, max x, max y) of the unit square under `m`.
fn unit_box(m: &Mat) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        let (x, y) = (m[0] * u + m[2] * v + m[4], m[1] * u + m[3] * v + m[5]);
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    b
}

fn over(b: [f64; 4], rects: &[Redact]) -> bool {
    rects.iter().any(|r| b[0] < r.at.0 + r.w && b[2] > r.at.0 && b[1] < r.at.1 + r.h && b[3] > r.at.1)
}

/// Walks `d` (`init` = user space to device) and lists the `Do` whose unit square meets a box.
pub fn scan(d: &[u8], init: &Mat, rects: &[Redact]) -> Result<ImgScan, String> {
    let id: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut ctm = id;
    let mut stack: Vec<Mat> = Vec::new();
    let (mut hits, mut kept): (Vec<ImgHit>, Vec<Vec<u8>>) = (Vec::new(), Vec::new());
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
            b"BI" => {
                if over(unit_box(&mul(init, &ctm)), rects) {
                    return Err("An inline picture lies under a black box.".to_owned());
                }
            }
            b"Do" => {
                let Some(Arg::Name(name)) = i.args.first() else { continue };
                let dev = mul(init, &ctm);
                if over(unit_box(&dev), rects) {
                    hits.push(ImgHit { start: i.start, end: i.end, name: name.clone(), dev });
                } else {
                    kept.push(name.clone());
                }
            }
            _ => {}
        }
    }
    if hits.iter().any(|h| kept.contains(&h.name)) {
        return Err("A picture is drawn twice, once under a black box and once not.".to_owned());
    }
    Ok(ImgScan { hits })
}

/// Paints black every pixel of `rgb` (`w` x `h`, 3 bytes a pixel, first row = top of the picture) whose square meets a
/// box. `dev` = unit square of the picture to device space. Returns the number of pixels painted.
pub fn paint(rgb: &mut [u8], w: usize, h: usize, dev: &Mat, rects: &[Redact]) -> Result<usize, String> {
    if w == 0 || h == 0 || rgb.len() != w.checked_mul(h).and_then(|n| n.checked_mul(3)).ok_or("The picture is too big.")? {
        return Err("The picture has a size that does not match its data.".to_owned());
    }
    if !dev.iter().all(|v| v.is_finite()) {
        return Err("The picture has no usable place on the page.".to_owned());
    }
    let mut n = 0;
    for j in 0..h {
        let (v0, v1) = (1.0 - (j + 1) as f64 / h as f64, 1.0 - j as f64 / h as f64);
        for i in 0..w {
            let (u0, u1) = (i as f64 / w as f64, (i + 1) as f64 / w as f64);
            let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
            for (u, v) in [(u0, v0), (u1, v0), (u0, v1), (u1, v1)] {
                let (x, y) = (dev[0] * u + dev[2] * v + dev[4], dev[1] * u + dev[3] * v + dev[5]);
                b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
            if over(b, rects) {
                let k = (j * w + i) * 3;
                rgb[k..k + 3].fill(0);
                n += 1;
            }
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    fn red(x: f64, y: f64, w: f64, h: f64) -> Redact {
        Redact { at: (x, y), w, h }
    }

    #[test]
    fn do_under_box_found_with_matrix() {
        let d = b"q 100 0 0 50 10 20 cm /Im1 Do Q /Im2 Do";
        let s = scan(d, &ID, &[red(20.0, 30.0, 10.0, 10.0)]).unwrap();
        assert_eq!(s.hits.len(), 1);
        assert_eq!(s.hits[0].name, b"Im1");
        assert_eq!(s.hits[0].dev, [100.0, 0.0, 0.0, 50.0, 10.0, 20.0]);
        assert_eq!(&d[s.hits[0].start..s.hits[0].end], b"/Im1 Do");
    }

    #[test]
    fn q_restores_matrix_and_miss_is_no_hit() {
        let d = b"q 10 0 0 10 0 0 cm Q /Im1 Do";
        // Im1 is drawn on the unit square at the origin, outside the box
        assert!(scan(d, &ID, &[red(50.0, 50.0, 5.0, 5.0)]).unwrap().hits.is_empty());
        assert_eq!(scan(d, &ID, &[red(0.0, 0.0, 5.0, 5.0)]).unwrap().hits.len(), 1);
    }

    #[test]
    fn inline_and_twice_refused() {
        let b = b"q 10 0 0 10 0 0 cm BI /W 1 /H 1 /BPC 8 /CS /G ID \xff EI Q";
        assert!(scan(b, &ID, &[red(1.0, 1.0, 2.0, 2.0)]).is_err());
        assert!(scan(b, &ID, &[red(50.0, 50.0, 2.0, 2.0)]).is_ok());
        let t = b"q 10 0 0 10 0 0 cm /Im1 Do Q q 10 0 0 10 100 100 cm /Im1 Do Q";
        assert!(scan(t, &ID, &[red(1.0, 1.0, 2.0, 2.0)]).is_err());
    }

    #[test]
    fn paint_blacks_only_pixels_under_box() {
        let mut p = vec![255u8; 4 * 4 * 3];
        let n = paint(&mut p, 4, 4, &[4.0, 0.0, 0.0, 4.0, 0.0, 0.0], &[red(0.0, 0.0, 2.0, 2.0)]).unwrap();
        assert_eq!(n, 4);
        for j in 0..4 {
            for i in 0..4 {
                let black = j >= 2 && i < 2;
                assert_eq!(p[(j * 4 + i) * 3], if black { 0 } else { 255 }, "pixel {i},{j}");
            }
        }
        assert!(paint(&mut p[..5], 4, 4, &ID, &[]).is_err());
    }

    #[test]
    fn paint_turned_picture_still_covers_box() {
        // turned 90 degrees: x' = -y, y' = x, picture 4 x 4 at device (4..0)
        let mut p = vec![255u8; 4 * 4 * 3];
        let n = paint(&mut p, 4, 4, &[0.0, 4.0, -4.0, 0.0, 4.0, 0.0], &[red(0.0, 0.0, 1.0, 1.0)]).unwrap();
        assert_eq!(n, 1);
    }
}
