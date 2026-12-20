//! Exact cuts of line art at the edge of the kept rectangle (I12 remove mode, design.md "I12 PDF-page crop / split plan", C3).
//! Pure geometry in device space: a straight stroke is split at the edge, a curved stroke is split at the roots (de Casteljau,
//! scan + bisection), a filled polygon is clipped (Sutherland-Hodgman). A filled curve that crosses the edge is refused.

pub type P = (f64, f64);
/// x0, y0, x1, y1.
pub type R = [f64; 4];
type Mat = [f64; 6];

const EPS: f64 = 1e-7;
/// Pieces of the parameter range scanned for a crossing of an edge.
const SCAN: usize = 64;

pub const CURVE_FILL: &str = "A filled curve crosses the edge of the cropped part. The program cannot cut it exactly.";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    Line(P, P),
    Curve([P; 4]),
}

/// One subpath: where it starts, its segments (a closing line included), and whether it was closed.
#[derive(Clone, Debug)]
pub struct Sub {
    pub start: P,
    pub segs: Vec<Seg>,
    pub closed: bool,
}

fn xf(m: &Mat, p: P) -> P {
    (m[0] * p.0 + m[2] * p.1 + m[4], m[1] * p.0 + m[3] * p.1 + m[5])
}

/// The subpaths with every point moved by `m`.
pub fn moved(subs: &[Sub], m: &Mat) -> Vec<Sub> {
    subs.iter()
        .map(|s| Sub {
            start: xf(m, s.start),
            closed: s.closed,
            segs: s
                .segs
                .iter()
                .map(|g| match g {
                    Seg::Line(a, b) => Seg::Line(xf(m, *a), xf(m, *b)),
                    Seg::Curve(c) => Seg::Curve([xf(m, c[0]), xf(m, c[1]), xf(m, c[2]), xf(m, c[3])]),
                })
                .collect(),
        })
        .collect()
}

fn inside(p: P, r: R) -> bool {
    p.0 >= r[0] - EPS && p.0 <= r[2] + EPS && p.1 >= r[1] - EPS && p.1 <= r[3] + EPS
}

fn points(s: &Sub) -> Vec<P> {
    let mut v = vec![s.start];
    for g in &s.segs {
        match g {
            Seg::Line(a, b) => v.extend([*a, *b]),
            Seg::Curve(c) => v.extend(c.iter().copied()),
        }
    }
    v
}

/// Every control point of the subpath lies in `r`: so does the whole subpath.
pub fn all_inside(subs: &[Sub], r: R) -> bool {
    subs.iter().all(|s| points(s).into_iter().all(|p| inside(p, r)))
}

/// The part of the segment a-b inside `r` (Liang-Barsky); untouched ends stay exactly as they were.
fn clip_line(a: P, b: P, r: R) -> Option<(P, P)> {
    let (mut t0, mut t1) = (0.0_f64, 1.0_f64);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    for (p, q) in [(-dx, a.0 - r[0]), (dx, r[2] - a.0), (-dy, a.1 - r[1]), (dy, r[3] - a.1)] {
        if p.abs() < 1e-12 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
            if t0 > t1 {
                return None;
            }
        }
    }
    let at = |t: f64| (a.0 + dx * t, a.1 + dy * t);
    Some((if t0 <= 0.0 { a } else { at(t0) }, if t1 >= 1.0 { b } else { at(t1) }))
}

fn lerp(a: P, b: P, t: f64) -> P {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}

fn split(c: [P; 4], t: f64) -> ([P; 4], [P; 4]) {
    let (ab, bc, cd) = (lerp(c[0], c[1], t), lerp(c[1], c[2], t), lerp(c[2], c[3], t));
    let (abc, bcd) = (lerp(ab, bc, t), lerp(bc, cd, t));
    let m = lerp(abc, bcd, t);
    ([c[0], ab, abc, m], [m, bcd, cd, c[3]])
}

fn at(c: [P; 4], t: f64) -> P {
    split(c, t).0[3]
}

/// The piece of the curve between parameters `t0` and `t1`.
fn part(c: [P; 4], t0: f64, t1: f64) -> [P; 4] {
    let right = if t0 <= 0.0 { c } else { split(c, t0).1 };
    if t1 >= 1.0 {
        right
    } else {
        split(right, (t1 - t0) / (1.0 - t0)).0
    }
}

/// Parameters in 0..=1 where the curve crosses an edge of `r`, with 0 and 1, sorted. A curve that only touches an edge is not seen.
fn crossings(c: [P; 4], r: R) -> Vec<f64> {
    let mut ts = vec![0.0, 1.0];
    for (axis, edge) in [(0, r[0]), (0, r[2]), (1, r[1]), (1, r[3])] {
        let f = |t: f64| {
            let p = at(c, t);
            (if axis == 0 { p.0 } else { p.1 }) - edge
        };
        let (mut ta, mut fa) = (0.0, f(0.0));
        for k in 1..=SCAN {
            let tb = k as f64 / SCAN as f64;
            let fb = f(tb);
            if (fa < 0.0) != (fb < 0.0) {
                let (mut lo, mut hi, mut flo) = (ta, tb, fa);
                for _ in 0..60 {
                    let mid = (lo + hi) / 2.0;
                    let fm = f(mid);
                    if (fm < 0.0) == (flo < 0.0) {
                        lo = mid;
                        flo = fm;
                    } else {
                        hi = mid;
                    }
                }
                ts.push((lo + hi) / 2.0);
            }
            (ta, fa) = (tb, fb);
        }
    }
    ts.sort_by(|a, b| a.total_cmp(b));
    ts.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    ts
}

/// The pieces of the curve inside `r`.
fn curve_pieces(c: [P; 4], r: R) -> Vec<[P; 4]> {
    let ts = crossings(c, r);
    let mut out = Vec::new();
    for w in ts.windows(2) {
        let piece = part(c, w[0], w[1]);
        if inside(at(piece, 0.5), r) {
            out.push(piece);
        }
    }
    out
}

/// Runs of connected segments of the stroke that lie inside `r`.
fn runs(s: &Sub, r: R) -> Vec<Vec<Seg>> {
    let mut out: Vec<Vec<Seg>> = Vec::new();
    let mut end: Option<P> = None;
    let mut put = |g: Seg, from: P, to: P, out: &mut Vec<Vec<Seg>>| {
        let joined = end.is_some_and(|e| (e.0 - from.0).abs() < 1e-6 && (e.1 - from.1).abs() < 1e-6);
        match out.last_mut() {
            Some(run) if joined => run.push(g),
            _ => out.push(vec![g]),
        }
        end = Some(to);
    };
    for g in &s.segs {
        match g {
            Seg::Line(a, b) => {
                if let Some((p, q)) = clip_line(*a, *b, r) {
                    if (p.0 - q.0).abs() + (p.1 - q.1).abs() > 1e-9 {
                        put(Seg::Line(p, q), p, q, &mut out);
                    }
                }
            }
            Seg::Curve(c) => {
                for piece in curve_pieces(*c, r) {
                    put(Seg::Curve(piece), piece[0], piece[3], &mut out);
                }
            }
        }
    }
    out
}

fn n(v: f64) -> String {
    format!("{v}")
}

fn pt(m: &dyn Fn(P) -> P, p: P) -> String {
    let q = m(p);
    format!("{} {}", n(q.0), n(q.1))
}

/// Path operators for the segments of one run (`map` = device to user space).
fn run_text(start: P, segs: &[Seg], map: &dyn Fn(P) -> P, close: bool) -> String {
    let mut s = format!("{} m ", pt(map, start));
    for g in segs {
        match g {
            Seg::Line(_, b) => s.push_str(&format!("{} l ", pt(map, *b))),
            Seg::Curve(c) => s.push_str(&format!("{} {} {} c ", pt(map, c[1]), pt(map, c[2]), pt(map, c[3]))),
        }
    }
    if close {
        s.push_str("h ");
    }
    s
}

fn seg_start(g: &Seg) -> P {
    match g {
        Seg::Line(a, _) => *a,
        Seg::Curve(c) => c[0],
    }
}

/// The path operators of a stroked path cut to `keep`. `subs` and `keep` in device space, `map` = device to user space. Empty =
/// nothing of the path is inside.
pub fn crop_stroke(subs: &[Sub], keep: R, map: &dyn Fn(P) -> P) -> String {
    let mut out = String::new();
    for s in subs {
        if points(s).into_iter().all(|p| inside(p, keep)) {
            out.push_str(&run_text(s.start, &s.segs, map, s.closed));
            continue;
        }
        for run in runs(s, keep) {
            out.push_str(&run_text(seg_start(&run[0]), &run, map, false));
        }
    }
    out
}

/// Sutherland-Hodgman against the rectangle: the polygon's part inside `r`.
pub fn clip_poly(pts: &[P], r: R) -> Vec<P> {
    let mut cur = pts.to_vec();
    for edge in 0..4 {
        if cur.is_empty() {
            break;
        }
        let keep = |p: P| match edge {
            0 => p.0 >= r[0],
            1 => p.0 <= r[2],
            2 => p.1 >= r[1],
            _ => p.1 <= r[3],
        };
        let cross = |a: P, b: P| -> P {
            match edge {
                0 | 1 => {
                    let x = if edge == 0 { r[0] } else { r[2] };
                    (x, a.1 + (b.1 - a.1) * (x - a.0) / (b.0 - a.0))
                }
                _ => {
                    let y = if edge == 2 { r[1] } else { r[3] };
                    (a.0 + (b.0 - a.0) * (y - a.1) / (b.1 - a.1), y)
                }
            }
        };
        let mut next = Vec::new();
        for i in 0..cur.len() {
            let (a, b) = (cur[i], cur[(i + 1) % cur.len()]);
            match (keep(a), keep(b)) {
                (true, true) => next.push(b),
                (true, false) => next.push(cross(a, b)),
                (false, true) => {
                    next.push(cross(a, b));
                    next.push(b);
                }
                _ => {}
            }
        }
        cur = next;
    }
    cur.dedup_by(|a, b| (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9);
    cur
}

/// The path operators of a filled path cut to `keep` (same spaces as `crop_stroke`). `Err` = a curve crosses the edge.
pub fn crop_fill(subs: &[Sub], keep: R, map: &dyn Fn(P) -> P) -> Result<String, String> {
    let mut out = String::new();
    for s in subs {
        let pts = points(s);
        if pts.iter().all(|p| inside(*p, keep)) {
            out.push_str(&run_text(s.start, &s.segs, map, true));
            continue;
        }
        if s.segs.iter().any(|g| matches!(g, Seg::Curve(_))) {
            let bb = pts.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]);
            if bb[0] <= keep[2] && bb[2] >= keep[0] && bb[1] <= keep[3] && bb[3] >= keep[1] {
                return Err(CURVE_FILL.to_owned());
            }
            continue;
        }
        let mut poly = vec![s.start];
        poly.extend(s.segs.iter().map(|g| match g {
            Seg::Line(_, b) => *b,
            Seg::Curve(c) => c[3],
        }));
        // a closing line ends on the start: the polygon closes by itself
        if poly.len() > 1 && poly.last() == poly.first() {
            poly.pop();
        }
        let clipped = clip_poly(&poly, keep);
        if clipped.len() >= 3 {
            out.push_str(&format!("{} m ", pt(map, clipped[0])));
            for p in &clipped[1..] {
                out.push_str(&format!("{} l ", pt(map, *p)));
            }
            out.push_str("h ");
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEEP: R = [10.0, 10.0, 90.0, 90.0];
    fn id(p: P) -> P {
        p
    }
    fn line(a: P, b: P) -> Sub {
        Sub { start: a, segs: vec![Seg::Line(a, b)], closed: false }
    }

    #[test]
    fn line_cut_at_both_edges() {
        let t = crop_stroke(&[line((0.0, 50.0), (100.0, 50.0))], KEEP, &id);
        assert_eq!(t, "10 50 m 90 50 l ");
    }

    #[test]
    fn line_inside_untouched_outside_gone() {
        assert_eq!(crop_stroke(&[line((20.0, 20.0), (30.0, 40.0))], KEEP, &id), "20 20 m 30 40 l ");
        assert_eq!(crop_stroke(&[line((0.0, 0.0), (5.0, 100.0))], KEEP, &id), "");
    }

    #[test]
    fn frame_crossing_the_edge_loses_its_outside_sides() {
        // a rectangle 0..100 as a closed path: only the parts inside 10..90 stay (none of its sides: they lie outside)
        let a = (0.0, 0.0);
        let sub = Sub { start: a, segs: vec![Seg::Line(a, (100.0, 0.0)), Seg::Line((100.0, 0.0), (100.0, 100.0)), Seg::Line((100.0, 100.0), (0.0, 100.0)), Seg::Line((0.0, 100.0), a)], closed: true };
        assert_eq!(crop_stroke(&[sub], KEEP, &id), "");
    }

    #[test]
    fn curve_is_split_at_the_edge_and_stays_a_curve() {
        // a cubic from (0,50) to (100,50) bulging up: x runs 0..100, so it crosses x = 10 and x = 90
        let c = [(0.0, 50.0), (33.0, 150.0), (67.0, 150.0), (100.0, 50.0)];
        let t = crop_stroke(&[Sub { start: c[0], segs: vec![Seg::Curve(c)], closed: false }], KEEP, &id);
        assert!(t.contains(" c "), "{t}");
        let nums: Vec<f64> = t.split_whitespace().filter_map(|w| w.parse().ok()).collect();
        // start and end of the piece lie on x = 10 and x = 90
        assert!((nums[0] - 10.0).abs() < 1e-6 && (nums[nums.len() - 2] - 90.0).abs() < 1e-6, "{t}");
        // y is cut at 90 too (the bulge goes to 125): the middle is outside, so there are two pieces
        assert_eq!(t.matches(" m ").count(), 2, "{t}");
    }

    #[test]
    fn curve_inside_is_kept_as_it_is() {
        let c = [(20.0, 20.0), (30.0, 60.0), (60.0, 60.0), (80.0, 20.0)];
        let t = crop_stroke(&[Sub { start: c[0], segs: vec![Seg::Curve(c)], closed: false }], KEEP, &id);
        assert_eq!(t, "20 20 m 30 60 60 60 80 20 c ");
    }

    #[test]
    fn polygon_clipped_to_the_rectangle() {
        let sq = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        let out = clip_poly(&sq, KEEP);
        assert_eq!(out.len(), 4);
        for p in out {
            assert!(p.0 >= 10.0 && p.0 <= 90.0 && p.1 >= 10.0 && p.1 <= 90.0);
        }
        // fully outside: nothing
        assert!(clip_poly(&[(0.0, 0.0), (5.0, 0.0), (5.0, 5.0)], KEEP).is_empty());
    }

    #[test]
    fn fill_of_a_curve_across_the_edge_is_refused() {
        let c = [(0.0, 50.0), (33.0, 150.0), (67.0, 150.0), (100.0, 50.0)];
        let sub = Sub { start: c[0], segs: vec![Seg::Curve(c), Seg::Line(c[3], c[0])], closed: true };
        assert!(crop_fill(&[sub.clone()], KEEP, &id).is_err());
        // far away: nothing, no error
        let far = moved(&[sub], &[1.0, 0.0, 0.0, 1.0, 1000.0, 1000.0]);
        assert_eq!(crop_fill(&far, KEEP, &id).unwrap(), "");
    }

    #[test]
    fn fill_polygon_across_the_edge_is_clipped() {
        let a = (0.0, 0.0);
        let sub = Sub { start: a, segs: vec![Seg::Line(a, (50.0, 0.0)), Seg::Line((50.0, 0.0), (50.0, 50.0)), Seg::Line((50.0, 50.0), a)], closed: true };
        let t = crop_fill(&[sub], KEEP, &id).unwrap();
        assert!(t.ends_with("h "), "{t}");
        assert_eq!(t.matches(" l ").count(), 2, "{t}");
        assert!(t.contains("10 10 "), "{t}");
    }
}
