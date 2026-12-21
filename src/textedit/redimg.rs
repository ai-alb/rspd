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
    /// A form `Do` was seen (any place: its unit square says nothing of what it draws): pictures inside it are not in `hits`, so the caller must still run the picture
    /// grab and refuse when it finds one (R6c-5, fail closed).
    pub forms_under: bool,
}

/// Box (min x, min y, max x, max y) of the unit square under `m`.
pub(super) fn unit_box(m: &Mat) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
        let (x, y) = (m[0] * u + m[2] * v + m[4], m[1] * u + m[3] * v + m[5]);
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    b
}

pub(super) fn over(b: [f64; 4], rects: &[Redact]) -> bool {
    rects.iter().any(|r| b[0] < r.at.0 + r.w && b[2] > r.at.0 && b[1] < r.at.1 + r.h && b[3] > r.at.1)
}

/// Name of a form the cut itself made (`copier::cut_forms`): not in the page's XObjects yet.
pub fn is_cut_form(name: &[u8]) -> bool {
    name.starts_with(b"RdFm")
}

/// Walks `d` (`init` = user space to device) and lists the `Do` whose unit square meets a box. `is_form(name)` = the
/// name is a Form XObject: it is no picture, so it is no hit (its own text and art are cut elsewhere).
pub fn scan(d: &[u8], init: &Mat, rects: &[Redact], is_form: &dyn Fn(&[u8]) -> bool) -> Result<ImgScan, String> {
    let id: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut ctm = id;
    let mut stack: Vec<Mat> = Vec::new();
    let (mut hits, mut kept): (Vec<ImgHit>, Vec<Vec<u8>>) = (Vec::new(), Vec::new());
    let mut forms_under = false;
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
                if is_cut_form(name) || is_form(name) {
                    // a form's unit square is no measure of what it draws
                    forms_under = true;
                } else if over(unit_box(&dev), rects) {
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
    Ok(ImgScan { hits, forms_under })
}

/// Names of all XObjects the content `d` draws with `Do` (R6a: the rest of the page's XObject group is not copied).
pub fn do_names(d: &[u8]) -> Vec<Vec<u8>> {
    let mut v: Vec<Vec<u8>> = Vec::new();
    for i in super::lex::parse(d) {
        if i.op == b"Do" {
            if let Some(super::lex::Arg::Name(n)) = i.args.first() {
                if !v.contains(n) {
                    v.push(n.clone());
                }
            }
        }
    }
    v
}

/// Paints in each box's colour, later boxes on top, every pixel of `rgb` (`w` x `h`, 3 bytes a pixel, first row = top of the picture) whose square meets a
/// box. `dev` = unit square of the picture to device space. Returns the number of pixels painted.
pub fn paint(rgb: &mut [u8], w: usize, h: usize, dev: &Mat, rects: &[Redact]) -> Result<usize, String> {
    if w == 0 || h == 0 || rgb.len() != w.checked_mul(h).and_then(|n| n.checked_mul(3)).ok_or("The picture is too big.")? {
        return Err("The picture has a size that does not match its data.".to_owned());
    }
    if !dev.iter().all(|v| v.is_finite()) {
        return Err("The picture has no usable place on the page.".to_owned());
    }
    let mut n = 0;
    for r in rects {
        for_cells_under(w, h, dev, std::slice::from_ref(r), |k| {
            rgb[k * 3..k * 3 + 3].fill(r.level());
            n += 1;
        });
    }
    Ok(n)
}

/// A picture the page draws under a box, as the interpreter decoded it.
#[derive(Clone, Debug)]
pub struct Pic {
    /// Unit square of the picture to device space.
    pub dev: Mat,
    pub w: usize,
    pub h: usize,
    /// 3 bytes a pixel, first row = top.
    pub rgb: Vec<u8>,
    /// Transparency of the picture (soft mask, mask, colour key), when it has one (R6d).
    pub alpha: Option<Alpha>,
    /// A stencil (`ImageMask`, R6d-2): `rgb` is empty and `alpha` holds the coverage (255 = painted, 0 = not painted).
    pub stencil: bool,
}

/// An 8 bit alpha plane with its own size (a soft mask need not match the picture), first row = top.
#[derive(Clone, Debug)]
pub struct Alpha {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

/// Calls `f(index)` for every pixel of a `w` x `h` grid on the unit square under `dev` whose square meets a box.
pub(super) fn for_cells_under(w: usize, h: usize, dev: &Mat, rects: &[Redact], mut f: impl FnMut(usize)) {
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
                f(j * w + i);
            }
        }
    }
}

/// Makes every alpha pixel under a box fully opaque (the black box must show). Returns the number of pixels set.
pub fn paint_alpha(a: &mut Alpha, dev: &Mat, rects: &[Redact]) -> Result<usize, String> {
    fill_alpha(a, dev, rects, 255)
}

/// Makes every coverage pixel of a stencil under a box 0 (nothing painted there, R6d-2). Returns the number of pixels set.
pub fn paint_mask(a: &mut Alpha, dev: &Mat, rects: &[Redact]) -> Result<usize, String> {
    fill_alpha(a, dev, rects, 0)
}

fn fill_alpha(a: &mut Alpha, dev: &Mat, rects: &[Redact], value: u8) -> Result<usize, String> {
    if a.w == 0 || a.h == 0 || a.data.len() != a.w.checked_mul(a.h).ok_or("The picture is too big.")? {
        return Err("The transparency of a picture has a size that does not match its data.".to_owned());
    }
    if !dev.iter().all(|v| v.is_finite()) {
        return Err("The picture has no usable place on the page.".to_owned());
    }
    let mut n = 0;
    let data = &mut a.data;
    for_cells_under(a.w, a.h, dev, rects, |k| {
        data[k] = value;
        n += 1;
    });
    Ok(n)
}

/// A stencil as PDF sample data (1 bit, rows padded to bytes, first bit = left): bit 0 = painted, 1 = not painted (the
/// default `/Decode [0 1]`). Coverage below 128 = not painted.
pub fn stencil_bits(a: &Alpha) -> Result<Vec<u8>, String> {
    if a.w == 0 || a.h == 0 || a.data.len() != a.w.checked_mul(a.h).ok_or("The picture is too big.")? {
        return Err("A stencil picture has a size that does not match its data.".to_owned());
    }
    let row = a.w.div_ceil(8);
    let mut out = vec![0u8; row * a.h];
    for j in 0..a.h {
        for i in 0..a.w {
            if a.data[j * a.w + i] < 128 {
                out[j * row + i / 8] |= 0x80 >> (i % 8);
            }
        }
    }
    Ok(out)
}

/// How far two matrices may differ and still be the same placement (device points, the unit square is page sized).
const SAME_MAX: f64 = 0.01;

fn same(a: &Mat, b: &Mat) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= SAME_MAX * (1.0 + x.abs().max(y.abs()) * 1e-3))
}

/// The pictures in the order of `hits` (each picture used once). Fail closed: every hit needs its picture and every
/// picture its hit, else a picture under a box is drawn some way the content walk did not see (form, pattern).
pub fn match_up(hits: &[ImgHit], pics: Vec<Pic>) -> Result<Vec<Pic>, String> {
    if hits.len() != pics.len() {
        return Err("A picture under a black box is drawn in a way the program does not read (form or pattern).".to_owned());
    }
    let mut left: Vec<Option<Pic>> = pics.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(hits.len());
    for h in hits {
        let k = left.iter().position(|p| p.as_ref().is_some_and(|p| same(&p.dev, &h.dev)));
        match k.and_then(|k| left[k].take()) {
            Some(p) => out.push(p),
            None => return Err("A picture under a black box was not found where the page draws it.".to_owned()),
        }
    }
    Ok(out)
}

/// The proof of a painted picture: no pixel whose square meets a box is anything but black. `Err` = why not.
pub fn verify(p: &Pic, rects: &[Redact]) -> Result<(), String> {
    if p.stencil {
        let Some(a) = &p.alpha else {
            return Err("A painted stencil picture has lost its data.".to_owned());
        };
        if !p.rgb.is_empty() || a.w == 0 || a.h == 0 || a.data.len() != a.w * a.h {
            return Err("A painted stencil picture has data that does not match its size.".to_owned());
        }
        let mut bad = false;
        for_cells_under(a.w, a.h, &p.dev, rects, |k| bad |= a.data[k] != 0);
        return if bad { Err("A pixel under a black box is still painted by a stencil.".to_owned()) } else { Ok(()) };
    }
    if p.rgb.len() != p.w * p.h * 3 {
        return Err("A painted picture has data that does not match its size.".to_owned());
    }
    let mut bad = false;
    // painted right = painting once more changes nothing
    let mut again = p.rgb.clone();
    paint(&mut again, p.w, p.h, &p.dev, rects)?;
    bad |= again != p.rgb;
    if bad {
        return Err("A pixel under a box does not have the colour of the box after painting.".to_owned());
    }
    if let Some(a) = &p.alpha {
        if a.w == 0 || a.h == 0 || a.data.len() != a.w * a.h {
            return Err("The transparency of a painted picture has data that does not match its size.".to_owned());
        }
        let mut thin = false;
        for_cells_under(a.w, a.h, &p.dev, rects, |k| thin |= a.data[k] != 255);
        if thin {
            return Err("A pixel under a black box is not opaque after painting.".to_owned());
        }
    }
    Ok(())
}

/// Name of the new picture number `n`.
pub fn new_name(n: usize) -> String {
    format!("RdPx{n}")
}

/// `d` with the `Do` of each hit (in `hits` order, ascending) now drawing the new picture `RdPx<k>`. Bytes elsewhere stay.
pub fn rewrite(d: &[u8], hits: &[ImgHit]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(d.len() + hits.len() * 16);
    let mut at = 0;
    for (k, h) in hits.iter().enumerate() {
        if h.start < at || h.end > d.len() || h.start > h.end {
            return Err("The picture operators of the page are not in order.".to_owned());
        }
        out.extend_from_slice(&d[at..h.start]);
        out.extend_from_slice(format!("/{} Do", new_name(k)).as_bytes());
        at = h.end;
    }
    out.extend_from_slice(&d[at..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    fn red(x: f64, y: f64, w: f64, h: f64) -> Redact {
        Redact { at: (x, y), w, h, white: false }
    }

    #[test]
    fn do_under_box_found_with_matrix() {
        let d = b"q 100 0 0 50 10 20 cm /Im1 Do Q /Im2 Do";
        let s = scan(d, &ID, &[red(20.0, 30.0, 10.0, 10.0)], &|_| false).unwrap();
        assert_eq!(s.hits.len(), 1);
        assert_eq!(s.hits[0].name, b"Im1");
        assert_eq!(s.hits[0].dev, [100.0, 0.0, 0.0, 50.0, 10.0, 20.0]);
        assert_eq!(&d[s.hits[0].start..s.hits[0].end], b"/Im1 Do");
    }

    #[test]
    fn q_restores_matrix_and_miss_is_no_hit() {
        let d = b"q 10 0 0 10 0 0 cm Q /Im1 Do";
        // Im1 is drawn on the unit square at the origin, outside the box
        assert!(scan(d, &ID, &[red(50.0, 50.0, 5.0, 5.0)], &|_| false).unwrap().hits.is_empty());
        assert_eq!(scan(d, &ID, &[red(0.0, 0.0, 5.0, 5.0)], &|_| false).unwrap().hits.len(), 1);
    }

    #[test]
    fn form_do_is_no_hit_but_flags() {
        let d = b"q 100 0 0 50 0 0 cm /Fm1 Do Q /RdFm0 Do /Im1 Do";
        let r = [red(1.0, 1.0, 2.0, 2.0)];
        let s = scan(d, &ID, &r, &|n| n == b"Fm1").unwrap();
        assert!(s.forms_under);
        assert_eq!(s.hits.len(), 1);
        assert_eq!(s.hits[0].name, b"Im1");
        assert!(!scan(b"/Im1 Do", &ID, &r, &|_| false).unwrap().forms_under);
    }

    #[test]
    fn inline_and_twice_refused() {
        let b = b"q 10 0 0 10 0 0 cm BI /W 1 /H 1 /BPC 8 /CS /G ID \xff EI Q";
        assert!(scan(b, &ID, &[red(1.0, 1.0, 2.0, 2.0)], &|_| false).is_err());
        assert!(scan(b, &ID, &[red(50.0, 50.0, 2.0, 2.0)], &|_| false).is_ok());
        let t = b"q 10 0 0 10 0 0 cm /Im1 Do Q q 10 0 0 10 100 100 cm /Im1 Do Q";
        assert!(scan(t, &ID, &[red(1.0, 1.0, 2.0, 2.0)], &|_| false).is_err());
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

    #[test]
    fn do_names_lists_each_once() {
        let n = do_names(b"q /Im1 Do Q /Fm2 Do /Im1 Do BT (x) Tj ET");
        assert_eq!(n, vec![b"Im1".to_vec(), b"Fm2".to_vec()]);
    }

    #[test]
    fn match_up_orders_and_fails_closed() {
        let hit = |x: f64| ImgHit { start: 0, end: 1, name: b"A".to_vec(), dev: [10.0, 0.0, 0.0, 10.0, x, 0.0] };
        let pic = |x: f64| Pic { dev: [10.0, 0.0, 0.0, 10.0, x, 0.0], w: 1, h: 1, rgb: vec![1, 2, 3], alpha: None, stencil: false };
        let got = match_up(&[hit(5.0), hit(50.0)], vec![pic(50.0), pic(5.0)]).unwrap();
        assert_eq!(got[0].dev[4], 5.0);
        assert_eq!(got[1].dev[4], 50.0);
        assert!(match_up(&[hit(5.0)], vec![pic(5.0), pic(50.0)]).is_err());
        assert!(match_up(&[hit(5.0)], vec![pic(80.0)]).is_err());
    }

    #[test]
    fn verify_accepts_painted_and_refuses_plain() {
        let r = [red(0.0, 0.0, 2.0, 2.0)];
        let mut p = Pic { dev: [4.0, 0.0, 0.0, 4.0, 0.0, 0.0], w: 4, h: 4, rgb: vec![255; 48], alpha: None, stencil: false };
        assert!(verify(&p, &r).is_err());
        paint(&mut p.rgb, 4, 4, &p.dev.clone(), &r).unwrap();
        assert!(verify(&p, &r).is_ok());
    }

    #[test]
    fn alpha_made_opaque_under_box_on_its_own_grid() {
        let r = [red(0.0, 0.0, 2.0, 2.0)];
        let dev = [4.0, 0.0, 0.0, 4.0, 0.0, 0.0];
        // alpha plane 2 x 2 for a picture of 4 x 4: one alpha pixel covers 2 x 2 picture pixels
        let mut p = Pic { dev, w: 4, h: 4, rgb: vec![0; 48], alpha: Some(Alpha { w: 2, h: 2, data: vec![0; 4] }), stencil: false };
        assert!(verify(&p, &r).is_err());
        let n = paint_alpha(p.alpha.as_mut().unwrap(), &dev, &r).unwrap();
        assert_eq!(n, 1);
        assert!(verify(&p, &r).is_ok());
        // the box covers the bottom left pixel (device y up): row 1, column 0
        assert_eq!(p.alpha.as_ref().unwrap().data, vec![0, 0, 255, 0]);
        let mut bad = Alpha { w: 2, h: 2, data: vec![0; 3] };
        assert!(paint_alpha(&mut bad, &dev, &r).is_err());
    }

    #[test]
    fn stencil_cut_under_box_and_packed() {
        let r = [red(0.0, 0.0, 2.0, 2.0)];
        let dev = [4.0, 0.0, 0.0, 4.0, 0.0, 0.0];
        // 4 x 4 stencil, everything painted
        let mut p = Pic { dev, w: 4, h: 4, rgb: Vec::new(), alpha: Some(Alpha { w: 4, h: 4, data: vec![255; 16] }), stencil: true };
        assert!(verify(&p, &r).is_err());
        let n = paint_mask(p.alpha.as_mut().unwrap(), &dev, &r).unwrap();
        assert_eq!(n, 4);
        assert!(verify(&p, &r).is_ok());
        let a = p.alpha.as_ref().unwrap();
        // box = bottom left 2 x 2 (rows 2 and 3, columns 0 and 1)
        assert_eq!(a.data, vec![255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255]);
        // bit 1 = not painted, first bit = left, rows padded to a byte
        assert_eq!(stencil_bits(a).unwrap(), vec![0x00, 0x00, 0xC0, 0xC0]);
        // a stencil with an rgb plane, or a wrong size, is refused
        p.rgb = vec![0; 3];
        assert!(verify(&p, &r).is_err());
        assert!(stencil_bits(&Alpha { w: 2, h: 2, data: vec![0; 3] }).is_err());
    }

    #[test]
    fn rewrite_swaps_only_the_do() {
        let d = b"q 10 0 0 10 0 0 cm /Im1 Do Q /Im9 Do";
        let s = scan(d, &ID, &[red(1.0, 1.0, 2.0, 2.0)], &|_| false).unwrap();
        let out = rewrite(d, &s.hits).unwrap();
        assert_eq!(out, b"q 10 0 0 10 0 0 cm /RdPx0 Do Q /Im9 Do".to_vec());
    }
}
