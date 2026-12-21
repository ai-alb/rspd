//! Marks of a page as PDF annotations (v9.79, design.md "v9.79"): `Highlight`, `Underline`, `StrikeOut` with `QuadPoints` and
//! an appearance stream (a highlight is drawn with the Multiply blend, so the text shows through, as Acrobat does it).
//! A box of a mark is a fraction of the page as stored (device space of the finder, `textedit::device_matrix`); it goes back to
//! the user space of the source page and then through the page's `Place` (resize, straighten, crop), so the mark moves with
//! the page. Kept in black box exports too: a mark holds geometry only, no words.

use hayro_syntax::page::Page as SrcPage;
use pdf_writer::{Name, Ref};

use super::copier::Alloc;
use super::place::Place;
use super::sink::Sink;
use crate::model::mark::{Mark, MarkKind};

type P = (f64, f64);

/// Length of the strokes of an arrow head, in points.
const HEAD: f64 = 10.0;

/// The four corners of one box on the output page: top left, top right, bottom left, bottom right (the order Acrobat writes).
type Quad = [P; 4];

/// Writes the marks of `page_id` and returns the object numbers of the annotations. Must run BEFORE the page is written.
pub fn write(out: &mut Sink<'_>, alloc: &mut Alloc, src: &SrcPage<'_>, page_id: Ref, place: Option<&Place>, marks: &[Mark]) -> Vec<Ref> {
    if marks.is_empty() {
        return Vec::new();
    }
    let Some(back) = crate::textedit::inverse(&crate::textedit::device_matrix(src)) else { return Vec::new() };
    let (dw, dh) = src.render_dimensions();
    let (dw, dh) = (f64::from(dw), f64::from(dh));
    let at = |u: f32, v: f32| -> P {
        let (x, y) = (f64::from(u) * dw, f64::from(v) * dh);
        let (ux, uy) = (back[0] * x + back[2] * y + back[4], back[1] * x + back[3] * y + back[5]);
        place.map_or((ux, uy), |pl| pl.point(ux, uy))
    };
    let mut ids = Vec::new();
    for m in marks {
        let quads: Vec<Quad> = m.boxes.iter().map(|b| [at(b[0], b[1]), at(b[2], b[1]), at(b[0], b[3]), at(b[2], b[3])]).collect();
        let Some(mut rect) = bounds(&quads) else { continue };
        // the outline of a shape lies half outside its box
        if m.kind.is_shape() {
            // an arrow head reaches further than the line width
            let by = if m.kind == MarkKind::Arrow { HEAD as f32 } else { 1.0 };
            rect = [rect[0] - by, rect[1] - by, rect[2] + by, rect[3] + by];
        }
        // a mark wholly outside the part of the page that is shown would land in the margin: left out
        if place.is_some_and(|pl| rect[2] <= 0.0 || rect[3] <= 0.0 || rect[0] >= pl.w || rect[1] >= pl.h) {
            continue;
        }
        let looks = content(m.kind, m.rgb(), &quads);
        let (ap, id) = (alloc.next(), alloc.next());
        {
            let mut s = out.stream(ap, looks.as_bytes());
            s.pair(Name(b"Type"), Name(b"XObject"));
            s.pair(Name(b"Subtype"), Name(b"Form"));
            s.insert(Name(b"BBox")).array().items(rect);
            if m.kind == MarkKind::Highlight {
                let mut res = s.insert(Name(b"Resources")).dict();
                let mut states = res.insert(Name(b"ExtGState")).dict();
                states.insert(Name(b"G")).dict().pair(Name(b"BM"), Name(b"Multiply"));
            }
        }
        let points: Vec<f32> = quads.iter().flatten().flat_map(|p| [p.0 as f32, p.1 as f32]).collect();
        let mut a = out.indirect(id).dict();
        a.pair(Name(b"Type"), Name(b"Annot"));
        a.pair(Name(b"Subtype"), Name(m.kind.subtype()));
        a.insert(Name(b"Rect")).array().items(rect);
        if !m.kind.is_shape() {
            a.insert(Name(b"QuadPoints")).array().items(points);
        }
        a.insert(Name(b"C")).array().items(m.rgb());
        if m.kind.is_line() {
            if let Some(q) = quads.first() {
                let ends = [q[0].0 as f32, q[0].1 as f32, q[3].0 as f32, q[3].1 as f32];
                a.insert(Name(b"L")).array().items(ends);
            }
        }
        if m.kind == MarkKind::Draw {
            let mut ink = a.insert(Name(b"InkList")).array();
            for run in runs(&quads) {
                ink.push().array().items(run.iter().flat_map(|p| [p.0 as f32, p.1 as f32]));
            }
        }
        if m.kind == MarkKind::Arrow {
            a.insert(Name(b"LE")).array().items([Name(b"None"), Name(b"OpenArrow")]);
        }
        if m.kind == MarkKind::Whiteout {
            a.insert(Name(b"IC")).array().items(m.rgb());
        }
        if m.kind.is_shape() {
            let width: f32 = if m.kind == MarkKind::Whiteout { 0.0 } else { 1.5 };
            a.insert(Name(b"BS")).dict().pair(Name(b"W"), width);
        }
        // 4 = Print
        a.pair(Name(b"F"), 4);
        a.pair(Name(b"P"), page_id);
        a.insert(Name(b"AP")).dict().pair(Name(b"N"), ap);
        drop(a);
        ids.push(id);
    }
    ids
}

/// The unbroken lines of a freehand mark: a box holds one segment (first corner to last), and a segment that starts
/// where the one before ends goes on the same line. The eraser leaves gaps.
fn runs(quads: &[Quad]) -> Vec<Vec<P>> {
    let mut out: Vec<Vec<P>> = Vec::new();
    for q in quads {
        let (from, to) = (q[0], q[3]);
        match out.last_mut() {
            Some(run) if run.last() == Some(&from) => run.push(to),
            _ => out.push(vec![from, to]),
        }
    }
    out
}

/// The box round all corners (left, bottom, right, top); `None` for no quad or a number that is not finite.
fn bounds(quads: &[Quad]) -> Option<[f32; 4]> {
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for p in quads.iter().flatten() {
        if !(p.0.is_finite() && p.1.is_finite() && p.0.abs() < 1e7 && p.1.abs() < 1e7) {
            return None;
        }
        b = [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)];
    }
    (b[0] <= b[2] && b[1] <= b[3]).then(|| b.map(|v| v as f32))
}

fn n(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

/// The content stream of the appearance: the look of the mark on every box.
fn content(kind: MarkKind, rgb: [f32; 3], quads: &[Quad]) -> String {
    let [r, g, b] = rgb;
    let mut s = String::new();
    match kind {
        MarkKind::Highlight => s.push_str(&format!("/G gs {} {} {} rg\n", n(f64::from(r)), n(f64::from(g)), n(f64::from(b)))),
        MarkKind::Whiteout => s.push_str(&format!("{} {} {} rg\n", n(f64::from(r)), n(f64::from(g)), n(f64::from(b)))),
        _ => s.push_str(&format!("{} {} {} RG\n", n(f64::from(r)), n(f64::from(g)), n(f64::from(b)))),
    }
    if kind == MarkKind::Draw {
        // round caps and joins
        s.push_str("1 J 1 j 1.5 w\n");
        for run in runs(quads) {
            for (i, p) in run.iter().enumerate() {
                s.push_str(&format!("{} {} {} ", n(p.0), n(p.1), if i == 0 { "m" } else { "l" }));
            }
            s.push_str("S\n");
        }
        return s;
    }
    for q in quads {
        let [tl, tr, bl, br] = *q;
        match kind {
            MarkKind::Highlight | MarkKind::Whiteout => s.push_str(&format!("{} {} m {} {} l {} {} l {} {} l h f\n", n(tl.0), n(tl.1), n(tr.0), n(tr.1), n(br.0), n(br.1), n(bl.0), n(bl.1))),
            MarkKind::Rectangle => s.push_str(&format!("1.5 w {} {} m {} {} l {} {} l {} {} l h S\n", n(tl.0), n(tl.1), n(tr.0), n(tr.1), n(br.0), n(br.1), n(bl.0), n(bl.1))),
            MarkKind::Oval => {
                // four curves from the middle of one side to the next, pulled towards the corner between
                let mid = |a: (f64, f64), b: (f64, f64)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                let to = |a: (f64, f64), c: (f64, f64)| (a.0 + (c.0 - a.0) * 0.5523, a.1 + (c.1 - a.1) * 0.5523);
                let sides = [mid(tl, tr), mid(tr, br), mid(br, bl), mid(bl, tl)];
                let corners = [tr, br, bl, tl];
                s.push_str(&format!("1.5 w {} {} m", n(sides[0].0), n(sides[0].1)));
                for i in 0..4 {
                    let (from, end, corner) = (sides[i], sides[(i + 1) % 4], corners[i]);
                    let (c1, c2) = (to(from, corner), to(end, corner));
                    s.push_str(&format!(" {} {} {} {} {} {} c", n(c1.0), n(c1.1), n(c2.0), n(c2.1), n(end.0), n(end.1)));
                }
                s.push_str(" h S\n");
            }
            MarkKind::Line | MarkKind::Arrow => {
                // the box holds start (left, top) and end (right, bottom): first and last corner
                let (from, to) = (tl, br);
                s.push_str(&format!("1.5 w {} {} m {} {} l S\n", n(from.0), n(from.1), n(to.0), n(to.1)));
                let long = (to.0 - from.0).hypot(to.1 - from.1);
                if kind == MarkKind::Arrow && long > 0.0 {
                    let head = HEAD.min(long / 2.0);
                    let (dx, dy) = ((to.0 - from.0) / long * head, (to.1 - from.1) / long * head);
                    // two strokes 30 degrees to each side of the line
                    let (cos, sin) = (0.866, 0.5);
                    let a = (to.0 - dx * cos + dy * sin, to.1 - dy * cos - dx * sin);
                    let b = (to.0 - dx * cos - dy * sin, to.1 - dy * cos + dx * sin);
                    s.push_str(&format!("{} {} m {} {} l {} {} l S\n", n(a.0), n(a.1), n(to.0), n(to.1), n(b.0), n(b.1)));
                }
            }
            MarkKind::Squiggly => {
                // zigzag from bottom left to bottom right, rising towards the top left
                let height = (tl.0 - bl.0).hypot(tl.1 - bl.1);
                let up = ((tl.0 - bl.0) * 0.14, (tl.1 - bl.1) * 0.14);
                let long = (br.0 - bl.0).hypot(br.1 - bl.1);
                let steps = (long / (height * 0.2).max(0.5)).ceil().clamp(1.0, 2000.0) as u32;
                s.push_str(&format!("{} w {} {} m", n((height * 0.05).clamp(0.4, 1.5)), n(bl.0), n(bl.1)));
                for i in 1..=steps {
                    let (t, high) = (f64::from(i) / f64::from(steps), f64::from(i % 2));
                    s.push_str(&format!(" {} {} l", n(bl.0 + (br.0 - bl.0) * t + up.0 * high), n(bl.1 + (br.1 - bl.1) * t + up.1 * high)));
                }
                s.push_str(" S\n");
            }
            MarkKind::Draw => {}
            MarkKind::Underline | MarkKind::StrikeOut => {
                let height = (tl.0 - bl.0).hypot(tl.1 - bl.1);
                let (from, to) = if kind == MarkKind::Underline { (bl, br) } else { (((tl.0 + bl.0) / 2.0, (tl.1 + bl.1) / 2.0), ((tr.0 + br.0) / 2.0, (tr.1 + br.1) / 2.0)) };
                s.push_str(&format!("{} w {} {} m {} {} l S\n", n((height * 0.07).clamp(0.5, 2.0)), n(from.0), n(from.1), n(to.0), n(to.1)));
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const QUAD: Quad = [(10.0, 20.0), (50.0, 20.0), (10.0, 10.0), (50.0, 10.0)];

    #[test]
    fn bounds_cover_the_corners() {
        assert_eq!(bounds(&[QUAD]), Some([10.0, 10.0, 50.0, 20.0]));
        assert_eq!(bounds(&[]), None);
        assert_eq!(bounds(&[[(f64::NAN, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0)]]), None);
    }

    #[test]
    fn arrow_runs_from_the_first_corner_to_the_last() {
        let s = content(MarkKind::Arrow, [0.9, 0.1, 0.1], &[[(0.0, 0.0), (100.0, 0.0), (0.0, 0.0), (100.0, 0.0)]]);
        assert!(s.contains("1.5 w 0 0 m 100 0 l S"), "{s}");
        assert!(s.contains("91.34 5 m 100 0 l 91.34 -5 l S") || s.contains("91.34 -5 m 100 0 l 91.34 5 l S"), "{s}");
    }

    #[test]
    fn a_drawing_breaks_where_it_was_erased() {
        let seg = |a: f64, b: f64| -> Quad { [(a, 0.0), (b, 0.0), (a, 0.0), (b, 0.0)] };
        let s = content(MarkKind::Draw, [0.9, 0.1, 0.1], &[seg(0.0, 1.0), seg(1.0, 2.0), seg(5.0, 6.0)]);
        assert!(s.ends_with("1 J 1 j 1.5 w\n0 0 m 1 0 l 2 0 l S\n5 0 m 6 0 l S\n"), "{s}");
    }

    #[test]
    fn highlight_fills_the_box_with_multiply() {
        let s = content(MarkKind::Highlight, [1.0, 0.92, 0.0], &[QUAD]);
        assert!(s.starts_with("/G gs 1 0.92 0 rg\n"), "{s}");
        assert!(s.contains("10 20 m 50 20 l 50 10 l 10 10 l h f"), "{s}");
    }

    #[test]
    fn underline_runs_along_the_bottom_and_strikeout_through_the_middle() {
        assert!(content(MarkKind::Underline, [0.0, 0.65, 0.15], &[QUAD]).contains("0.7 w 10 10 m 50 10 l S"));
        assert!(content(MarkKind::StrikeOut, [0.0, 0.65, 0.15], &[QUAD]).contains("0.7 w 10 15 m 50 15 l S"));
    }
}
