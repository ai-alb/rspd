//! Line art under black boxes (redaction R4a, design.md "R4"). Walks the page content with its own `q` / `Q` / `cm` stack and
//! looks at every path that is painted: outside all boxes = kept; inside one box = the path is deleted; a filled
//! rectangle that crosses a box = cut into the pieces outside the boxes (exact); anything else that crosses a box (a curve,
//! a stroke, a clip that is painted) = refused, never a half cut. Pure, unit tests.

use super::apply::{inv, mul, Mat, Redact};
use super::lex::{self, Inst};
use super::redcrop::{self, Seg, Sub};

/// Saved states kept (the PDF limit is 28).
const MAX_STACK: usize = 256;
/// Pieces a rectangle may be cut into (boxes x 4 at most; a hostile page).
const MAX_PIECES: usize = 512;

type R = [f64; 4];

const LINE_ART: &str = "Line art crosses the edge of a black box. Make the box cover all of it, or leave it out.";
const DASH: &str = "A dashed line crosses the edge of the cropped part. Cutting it would shift its dashes.";
const SOFT: &str = "A soft mask (a transparency effect) is active where the page paints under a black box. The program cannot cut it out yet.";

struct Path {
    /// First byte of the first path operator.
    start: usize,
    /// Points in user space (control points included).
    pts: Vec<(f64, f64)>,
    /// The only operator so far is `re` (an `h` may follow): x y w h.
    rect: Option<R>,
    ops: usize,
    /// The segments in user space (for a stroke: does it really touch a box, not only its bounding box).
    segs: Vec<Seg>,
    cur: (f64, f64),
    sub: (f64, f64),
    /// The subpaths with their segments (for the exact cut at the edge of a cropped page, `redcrop`).
    subs: Vec<Sub>,
}

impl Path {
    fn move_to(&mut self, to: (f64, f64)) {
        self.sub = to;
        self.cur = to;
        self.subs.push(Sub { start: to, segs: Vec::new(), closed: false });
    }

    fn push(&mut self, g: Seg, to: (f64, f64)) {
        if self.subs.last().is_none_or(|s| s.closed) {
            let start = self.cur;
            self.subs.push(Sub { start, segs: Vec::new(), closed: false });
        }
        if let Some(s) = self.subs.last_mut() {
            s.segs.push(g);
        }
        self.segs.push(g);
        self.cur = to;
    }

    fn line_to(&mut self, to: (f64, f64)) {
        let from = self.cur;
        self.push(Seg::Line(from, to), to);
    }

    fn curve_to(&mut self, c1: (f64, f64), c2: (f64, f64), to: (f64, f64)) {
        let from = self.cur;
        self.push(Seg::Curve([from, c1, c2, to]), to);
    }

    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let g = [Seg::Line((x, y), (x + w, y)), Seg::Line((x + w, y), (x + w, y + h)), Seg::Line((x + w, y + h), (x, y + h)), Seg::Line((x, y + h), (x, y))];
        self.segs.extend(g);
        self.subs.push(Sub { start: (x, y), segs: g.to_vec(), closed: true });
        self.cur = (x, y);
        self.sub = (x, y);
    }

    fn close(&mut self) {
        let g = Seg::Line(self.cur, self.sub);
        self.segs.push(g);
        if let Some(s) = self.subs.last_mut() {
            if !s.closed {
                s.segs.push(g);
                s.closed = true;
            }
        }
        self.cur = self.sub;
    }
}

fn mpt(m: &Mat, p: (f64, f64)) -> (f64, f64) {
    (m[0] * p.0 + m[2] * p.1 + m[4], m[1] * p.0 + m[3] * p.1 + m[5])
}

/// Does the segment a-b touch rectangle `r`? (Liang-Barsky clip.)
fn line_hits(a: (f64, f64), b: (f64, f64), r: R) -> bool {
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    for (p, q) in [(-dx, a.0 - r[0]), (dx, r[2] - a.0), (-dy, a.1 - r[1]), (dy, r[3] - a.1)] {
        if p.abs() < 1e-12 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

/// Can the curve (device points) touch `r`? Split 4 times (16 pieces), each piece tested by the box of its control
/// points: a curve lies inside that hull, so no touch is ever missed.
fn curve_hits(c: [(f64, f64); 4], r: R, depth: u8) -> bool {
    let bb = [c.iter().map(|p| p.0).fold(f64::MAX, f64::min), c.iter().map(|p| p.1).fold(f64::MAX, f64::min), c.iter().map(|p| p.0).fold(f64::MIN, f64::max), c.iter().map(|p| p.1).fold(f64::MIN, f64::max)];
    if !(bb[0] <= r[2] && bb[2] >= r[0] && bb[1] <= r[3] && bb[3] >= r[1]) {
        return false;
    }
    if depth == 0 {
        return true;
    }
    let mid = |a: (f64, f64), b: (f64, f64)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let (ab, bc, cd) = (mid(c[0], c[1]), mid(c[1], c[2]), mid(c[2], c[3]));
    let (abc, bcd) = (mid(ab, bc), mid(bc, cd));
    let m = mid(abc, bcd);
    curve_hits([c[0], ab, abc, m], r, depth - 1) || curve_hits([m, bcd, cd, c[3]], r, depth - 1)
}

/// A stroked path (`S`, `s`) really touches one of `cut` (device space), the line width `margin` taken in.
fn stroke_touches(segs: &[Seg], dev: &Mat, margin: f64, cut: &[R]) -> bool {
    cut.iter().any(|c| {
        let r = [c[0] - margin, c[1] - margin, c[2] + margin, c[3] + margin];
        segs.iter().any(|s| match s {
            Seg::Line(a, b) => line_hits(mpt(dev, *a), mpt(dev, *b), r),
            Seg::Curve(p) => curve_hits([mpt(dev, p[0]), mpt(dev, p[1]), mpt(dev, p[2]), mpt(dev, p[3])], r, 4),
        })
    })
}

fn nums(i: &Inst, n: usize) -> Option<Vec<f64>> {
    let v = i.nums();
    (v.len() == n && v.iter().all(|x| x.is_finite())).then_some(v)
}

fn over(a: R, b: R) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

fn inside(a: R, b: R) -> bool {
    a[0] >= b[0] && a[2] <= b[2] && a[1] >= b[1] && a[3] <= b[3]
}

fn boxes(rects: &[Redact]) -> Vec<R> {
    rects.iter().map(|r| [r.at.0, r.at.1, r.at.0 + r.w, r.at.1 + r.h]).collect()
}

/// `r` without the parts under `cut`: rectangles that do not overlap any of them.
fn subtract(r: R, cut: &[R]) -> Result<Vec<R>, String> {
    let mut pieces = vec![r];
    for c in cut {
        let mut next = Vec::new();
        for p in pieces {
            if !over(p, *c) {
                next.push(p);
                continue;
            }
            let (x0, x1) = (p[0].max(c[0]), p[2].min(c[2]));
            for q in [[p[0], p[1], c[0], p[3]], [c[2], p[1], p[2], p[3]], [x0, p[1], x1, c[1]], [x0, c[3], x1, p[3]]] {
                if q[2] - q[0] > 1e-6 && q[3] - q[1] > 1e-6 {
                    next.push(q);
                }
            }
        }
        if next.len() > MAX_PIECES {
            return Err("A filled area under the black boxes is cut into too many pieces.".to_owned());
        }
        pieces = next;
    }
    Ok(pieces)
}

fn bbox(pts: &[(f64, f64)], m: &Mat, margin: f64) -> R {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for (u, v) in pts {
        let (x, y) = (m[0] * u + m[2] * v + m[4], m[1] * u + m[3] * v + m[5]);
        b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    [b[0] - margin, b[1] - margin, b[2] + margin, b[3] + margin]
}

/// The CTM (in the space of `d`) at each `Do` with a name operand, in stream order: the order of `Walk::dos`. R6c-3d: a form is
/// drawn with this CTM and its own `/Matrix` on top of the space of the stream that draws it.
pub fn ctm_at_dos(d: &[u8]) -> Vec<Mat> {
    let mut ctm: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let mut stack: Vec<Mat> = Vec::new();
    let mut out = Vec::new();
    for i in lex::parse(d) {
        match i.op.as_slice() {
            b"q" => {
                if stack.len() < MAX_STACK {
                    stack.push(ctm);
                }
            }
            b"Q" => {
                if let Some(m) = stack.pop() {
                    ctm = m;
                }
            }
            b"cm" => {
                if let Some(n) = nums(&i, 6) {
                    ctm = mul(&ctm, &[n[0], n[1], n[2], n[3], n[4], n[5]]);
                }
            }
            b"Do" => {
                if let Some(lex::Arg::Name(_)) = i.args.first() {
                    out.push(ctm);
                }
            }
            _ => {}
        }
    }
    out
}

/// `d` with the line art under `rects` (device space) removed. `init` = user space to device.
#[cfg(test)]
pub fn cut(d: &[u8], init: &Mat, rects: &[Redact]) -> Result<Vec<u8>, String> {
    cut_gs(d, init, rects, None, &|_| None)
}

/// `keep` = the rectangle a cropped page keeps (device space, the complement of `rects`): line art that crosses its edge is then
/// cut exactly (`redcrop`) instead of refused; a dashed line, a clip or a filled curve crossing it is still refused.
/// `cut` that also knows the ExtGState names (R6e-2): `smask(name)` = `Some(true)` when the state sets a soft mask,
/// `Some(false)` when it clears it, `None` when it leaves it. The mask group holds content the program does not cut, so a
/// soft mask active where something is painted under a box is refused.
pub fn cut_gs(d: &[u8], init: &Mat, rects: &[Redact], keep: Option<R>, smask: &dyn Fn(&[u8]) -> Option<bool>) -> Result<Vec<u8>, String> {
    let cut_boxes = boxes(rects);
    if cut_boxes.is_empty() {
        return Ok(d.to_vec());
    }
    let id: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let (mut ctm, mut lw) = (id, 1.0_f64);
    let mut stack: Vec<(Mat, f64, Option<R>, bool, bool)> = Vec::new();
    let mut masked = false;
    // a dash pattern is set: cutting a line would shift its dashes
    let mut dashed = false;
    // device box that the clip limits painting to (R6e): None = no clip seen, painting is unbounded
    let mut clipbox: Option<R> = None;
    let mut path: Option<Path> = None;
    let mut clip = false;
    let mut out = Vec::with_capacity(d.len());
    let mut at = 0;
    for i in lex::parse(d) {
        let op = i.op.as_slice();
        let add = |p: &mut Option<Path>, pts: &[(f64, f64)], is_rect: Option<R>| {
            let pa = p.get_or_insert(Path { start: i.start, pts: Vec::new(), rect: None, ops: 0, segs: Vec::new(), cur: (0.0, 0.0), sub: (0.0, 0.0), subs: Vec::new() });
            pa.pts.extend_from_slice(pts);
            pa.rect = if pa.ops == 0 { is_rect } else { None };
            pa.ops += 1;
        };
        match op {
            b"q" => {
                if stack.len() >= MAX_STACK {
                    return Err("The page nests more saved states than the program reads.".to_owned());
                }
                stack.push((ctm, lw, clipbox, masked, dashed));
            }
            b"Q" => {
                if let Some((m, w, c, k, dash)) = stack.pop() {
                    ctm = m;
                    lw = w;
                    clipbox = c;
                    masked = k;
                    dashed = dash;
                }
            }
            b"cm" => {
                if let Some(n) = nums(&i, 6) {
                    ctm = mul(&ctm, &[n[0], n[1], n[2], n[3], n[4], n[5]]);
                }
            }
            b"w" => {
                if let Some(n) = nums(&i, 1) {
                    lw = n[0].abs();
                }
            }
            b"d" => {
                if let Some(lex::Arg::Array { nums, .. }) = i.args.first() {
                    dashed = !nums.is_empty();
                }
            }
            b"m" | b"l" => {
                if let Some(n) = nums(&i, 2) {
                    add(&mut path, &[(n[0], n[1])], None);
                    if let Some(p) = path.as_mut() {
                        let to = (n[0], n[1]);
                        if op == b"l" {
                            p.line_to(to);
                        } else {
                            p.move_to(to);
                        }
                    }
                }
            }
            b"c" => {
                if let Some(n) = nums(&i, 6) {
                    add(&mut path, &[(n[0], n[1]), (n[2], n[3]), (n[4], n[5])], None);
                    if let Some(p) = path.as_mut() {
                        p.curve_to((n[0], n[1]), (n[2], n[3]), (n[4], n[5]));
                    }
                }
            }
            b"v" | b"y" => {
                if let Some(n) = nums(&i, 4) {
                    add(&mut path, &[(n[0], n[1]), (n[2], n[3])], None);
                    if let Some(p) = path.as_mut() {
                        let (c1, c2) = if op == b"v" { (p.cur, (n[0], n[1])) } else { ((n[0], n[1]), (n[2], n[3])) };
                        p.curve_to(c1, c2, (n[2], n[3]));
                    }
                }
            }
            b"re" => {
                if let Some(n) = nums(&i, 4) {
                    let (x, y, w, h) = (n[0], n[1], n[2], n[3]);
                    add(&mut path, &[(x, y), (x + w, y), (x + w, y + h), (x, y + h)], Some([x, y, w, h]));
                    if let Some(p) = path.as_mut() {
                        p.rect(x, y, w, h);
                    }
                }
            }
            b"h" => {
                if let Some(p) = path.as_mut() {
                    p.close();
                    // a close after a lone `re` keeps it a rectangle
                    if p.ops != 1 || p.rect.is_none() {
                        p.rect = None;
                    }
                }
            }
            b"gs" => {
                if let Some(lex::Arg::Name(n)) = i.args.first() {
                    if let Some(v) = smask(n) {
                        masked = v;
                    }
                }
            }
            // no box position is known for these: under a soft mask they are refused (R6e-2)
            b"Do" | b"Tj" | b"TJ" | b"'" | b"\"" | b"BI" if masked => {
                return Err(SOFT.to_owned());
            }
            b"W" | b"W*" => clip = true,
            // a shading paints its whole clip (R6e): fine when the clip box stays clear of every black box, else refused
            b"sh" => {
                if masked {
                    return Err(SOFT.to_owned());
                }
                if clipbox.is_none_or(|c| cut_boxes.iter().any(|x| over(c, *x))) {
                    return Err("A colour gradient (shading) may paint under a black box. The program cannot cut it out yet.".to_owned());
                }
            }
            b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"n" => {
                let was_clip = std::mem::take(&mut clip);
                let Some(p) = path.take() else { continue };
                // a clip limits what is painted after it (a curve's control points hold it: the box is a superset)
                if was_clip && !p.pts.is_empty() {
                    let c = bbox(&p.pts, &mul(init, &ctm), 0.0);
                    clipbox = Some(clipbox.map_or(c, |o| [o[0].max(c[0]), o[1].max(c[1]), o[2].min(c[2]), o[3].min(c[3])]));
                }
                if op == b"n" || p.pts.is_empty() {
                    continue;
                }
                let stroke = matches!(op, b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*");
                let dev = mul(init, &ctm);
                let scale = (dev[0] * dev[3] - dev[1] * dev[2]).abs().sqrt();
                let b = bbox(&p.pts, &dev, if stroke { lw * scale * 0.5 } else { 0.0 });
                if !cut_boxes.iter().any(|c| over(b, *c)) {
                    continue;
                }
                if masked {
                    return Err(SOFT.to_owned());
                }
                let end = i.end;
                if cut_boxes.iter().any(|c| inside(b, *c)) && !was_clip {
                    out.extend_from_slice(&d[at..p.start]);
                    at = end;
                    continue;
                }
                // a stroke whose bounding box covers a box but whose lines do not touch it (a page frame, a table, a
                // diagonal) stays as it is
                if matches!(op, b"S" | b"s") && !was_clip && !stroke_touches(&p.segs, &dev, lw * scale * 0.75, &cut_boxes) {
                    continue;
                }
                let flat = dev[1].abs() < 1e-9 && dev[2].abs() < 1e-9 || dev[0].abs() < 1e-9 && dev[3].abs() < 1e-9;
                let fill_only = matches!(op, b"f" | b"F" | b"f*");
                match (p.rect, fill_only && flat && !was_clip) {
                    (Some([x, y, w, h]), true) => {
                        let back = inv(&dev).ok_or("A filled area has no usable place on the page.")?;
                        let pieces = subtract(bbox(&[(x, y), (x + w, y + h)], &dev, 0.0), &cut_boxes)?;
                        out.extend_from_slice(&d[at..p.start]);
                        for q in pieces {
                            let u = bbox(&[(q[0], q[1]), (q[2], q[3])], &back, 0.0);
                            out.extend_from_slice(format!("{} {} {} {} re ", u[0], u[1], u[2] - u[0], u[3] - u[1]).as_bytes());
                            out.extend_from_slice(&d[i.op_start..end]);
                            out.push(b'\n');
                        }
                        at = end;
                    }
                    _ => {
                        let Some(k) = keep else { return Err(LINE_ART.to_owned()) };
                        let back = inv(&dev).ok_or("Line art has no usable place on the page.")?;
                        let subs = redcrop::moved(&p.subs, &dev);
                        // all of it inside the kept rectangle already: left as it is
                        if redcrop::all_inside(&subs, k) {
                            continue;
                        }
                        let map = |q: (f64, f64)| mpt(&back, q);
                        let text = if op == b"S" && !was_clip {
                            if dashed {
                                return Err(DASH.to_owned());
                            }
                            redcrop::crop_stroke(&subs, k, &map)
                        } else if fill_only && !was_clip {
                            redcrop::crop_fill(&subs, k, &map)?
                        } else {
                            return Err(LINE_ART.to_owned());
                        };
                        out.extend_from_slice(&d[at..p.start]);
                        if !text.is_empty() {
                            out.extend_from_slice(text.as_bytes());
                            out.extend_from_slice(&d[i.op_start..end]);
                            out.push(b'\n');
                        }
                        at = end;
                    }
                }
            }
            _ => {}
        }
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
    fn s(v: Vec<u8>) -> String {
        String::from_utf8(v).unwrap()
    }

    #[test]
    fn outside_kept_inside_deleted() {
        let d = b"0 0 10 10 re f 50 50 5 5 re f";
        let o = s(cut(d, &ID, &[red(48.0, 48.0, 20.0, 20.0)]).unwrap());
        assert_eq!(o, "0 0 10 10 re f ");
        assert_eq!(s(cut(d, &ID, &[red(500.0, 500.0, 2.0, 2.0)]).unwrap()), "0 0 10 10 re f 50 50 5 5 re f");
    }

    /// The four bands round the part 10..90 of a 100 x 100 page.
    fn bands() -> Vec<Redact> {
        vec![red(0.0, 0.0, 100.0, 10.0), red(0.0, 90.0, 100.0, 10.0), red(0.0, 10.0, 10.0, 80.0), red(90.0, 10.0, 10.0, 80.0)]
    }

    #[test]
    fn crop_cuts_a_line_at_the_edge_and_refuses_a_dashed_one() {
        let keep = Some([10.0, 10.0, 90.0, 90.0]);
        let o = s(cut_gs(b"0 50 m 100 50 l S", &ID, &bands(), keep, &|_| None).unwrap());
        assert!(o.contains("10 50 m 90 50 l S"), "{o}");
        // without the kept rectangle (black boxes) the same line is refused
        assert!(cut_gs(b"0 50 m 100 50 l S", &ID, &bands(), None, &|_| None).is_err());
        assert!(cut_gs(b"[3 2] 0 d 0 50 m 100 50 l S", &ID, &bands(), keep, &|_| None).is_err());
        // a line inside stays byte for byte
        assert_eq!(s(cut_gs(b"20 50 m 80 50 l S", &ID, &bands(), keep, &|_| None).unwrap()), "20 50 m 80 50 l S");
    }

    #[test]
    fn crop_clips_a_filled_triangle() {
        let keep = Some([10.0, 10.0, 90.0, 90.0]);
        let o = s(cut_gs(b"0 0 m 100 0 l 100 100 l f", &ID, &bands(), keep, &|_| None).unwrap());
        assert!(o.contains(" h f"), "{o}");
        assert!(!o.contains("100 0 l"), "{o}");
    }

    #[test]
    fn crossing_rect_is_cut_into_pieces_outside_box() {
        let o = s(cut(b"0 0 100 100 re f", &ID, &[red(40.0, 40.0, 20.0, 20.0)]).unwrap());
        // left, right, top and bottom parts
        assert_eq!(o.matches(" re f").count(), 4);
        assert!(o.contains("0 0 40 100 re f"));
        assert!(o.contains("60 0 40 100 re f"));
        assert!(o.contains("40 0 20 40 re f"));
        assert!(o.contains("40 60 20 40 re f"));
    }

    #[test]
    fn ctm_and_q_are_followed() {
        // the rectangle is 10 x 10 at (100, 100) after the matrix; the box sits on it
        let d = b"q 1 0 0 1 100 100 cm 0 0 10 10 re f Q 0 0 5 5 re f";
        let o = s(cut(d, &ID, &[red(98.0, 98.0, 20.0, 20.0)]).unwrap());
        assert_eq!(o, "q 1 0 0 1 100 100 cm  Q 0 0 5 5 re f");
    }

    #[test]
    fn soft_mask_active_under_box_refused() {
        let b = [red(40.0, 40.0, 20.0, 20.0)];
        let gs = |n: &[u8]| match n {
            b"M1" => Some(true),
            b"N1" => Some(false),
            _ => None,
        };
        // fill that misses the box, Do / text without a place, and a fill over the box, all under the mask
        assert!(cut_gs(b"q /M1 gs 0 0 10 10 re f Q", &ID, &b, None, &gs).is_ok());
        assert!(cut_gs(b"q /M1 gs /Im1 Do Q", &ID, &b, None, &gs).is_err());
        assert!(cut_gs(b"q /M1 gs 30 30 40 40 re f Q", &ID, &b, None, &gs).is_err());
        // cleared by a state that says None, ended by Q, or not set at all
        assert!(cut_gs(b"/M1 gs /N1 gs /Im1 Do", &ID, &b, None, &gs).is_ok());
        assert!(cut_gs(b"q /M1 gs Q /Im1 Do", &ID, &b, None, &gs).is_ok());
        assert!(cut_gs(b"/G1 gs /Im1 Do", &ID, &b, None, &gs).is_ok());
    }

    #[test]
    fn curve_stroke_clip_and_shading_crossing_refused() {
        let b = [red(40.0, 40.0, 20.0, 20.0)];
        assert!(cut(b"0 0 m 100 100 l S", &ID, &b).is_err());
        assert!(cut(b"0 0 100 100 re S", &ID, &[red(90.0, 40.0, 20.0, 20.0)]).is_err());
        assert!(cut(b"0 0 100 100 re W f", &ID, &b).is_err());
        assert!(cut(b"/Sh1 sh", &ID, &b).is_err());
        // a shading inside a clip that stays clear of the box is no leak (R6e); a clip over the box, or a Q that ends it, is
        assert!(cut(b"q 0 0 20 20 re W n /Sh1 sh Q", &ID, &b).is_ok());
        assert!(cut(b"q 0 0 50 50 re W n /Sh1 sh Q", &ID, &b).is_err());
        assert!(cut(b"q 0 0 20 20 re W n Q /Sh1 sh", &ID, &b).is_err());
        // a clip that is not painted, and a path that ends with n, stay
        assert_eq!(s(cut(b"0 0 100 100 re W n", &ID, &b).unwrap()), "0 0 100 100 re W n");
    }

    #[test]
    fn stroke_that_misses_the_box_stays() {
        let b = [red(40.0, 40.0, 20.0, 20.0)];
        // a frame around the box, a diagonal far from it, a curve that bends away
        assert_eq!(s(cut(b"0 0 100 100 re S", &ID, &[red(40.0, 40.0, 20.0, 20.0)]).unwrap_or_default()), "0 0 100 100 re S");
        assert!(cut(b"0 0 m 100 0 l 100 100 l 0 100 l h S", &ID, &b).is_ok());
        assert_eq!(s(cut(b"0 100 m 30 100 l S", &ID, &b).unwrap()), "0 100 m 30 100 l S");
        assert!(cut(b"0 100 m 100 0 l S", &ID, &[red(0.0, 0.0, 20.0, 20.0)]).is_ok());
        assert!(cut(b"0 0 m 0 100 100 100 100 0 c S", &ID, &b).is_ok());
        // touching ones are still refused
        assert!(cut(b"0 100 m 100 0 l S", &ID, &b).is_err());
        assert!(cut(b"0 50 m 100 50 l S", &ID, &b).is_err());
        assert!(cut(b"0 0 m 50 100 100 0 100 100 c S", &ID, &b).is_err());
    }

    #[test]
    fn stroke_width_widens_the_path() {
        // line at y = 38, width 6: reaches y = 41, so it crosses a box that starts at 40
        assert!(cut(b"6 w 0 38 m 100 38 l S", &ID, &[red(40.0, 40.0, 20.0, 20.0)]).is_err());
        assert!(cut(b"1 w 0 38 m 100 38 l S", &ID, &[red(40.0, 40.0, 20.0, 20.0)]).is_ok());
    }
}
