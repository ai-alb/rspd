//! Text marks on a PDF page (v9.79, design.md "v9.79"): highlight, underline, strikeout. A mark is one box per line of
//! the selected text, as fractions of the page as stored (left, top, right, bottom; 0 to 1, from the top left, before the
//! own turn of the card), so it does not depend on the zoom or on a crop. The export writes each mark as a PDF annotation.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

/// Marks of one page at most (a page is not a canvas).
pub const MAX_MARKS: usize = 5_000;
/// Boxes of one mark at most (lines of one selection).
pub const MAX_BOXES: usize = 2_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MarkKind {
    Highlight,
    Underline,
    StrikeOut,
    Squiggly,
    Rectangle,
    Oval,
    Line,
    Arrow,
    Whiteout,
    Draw,
}

impl Mark {
    pub fn rgb(&self) -> [f32; 3] {
        if self.kind == MarkKind::Whiteout {
            return [1.0, 1.0, 1.0];
        }
        self.colour.map(|v| f32::from(v) / 255.0)
    }
}

impl MarkKind {
    /// The kinds made from selected text.
    pub const TEXT: [MarkKind; 4] = [MarkKind::Highlight, MarkKind::Underline, MarkKind::StrikeOut, MarkKind::Squiggly];
    /// The kinds drawn by dragging, in the order of the tool buttons.
    pub const SHAPES: [MarkKind; 6] = [MarkKind::Rectangle, MarkKind::Oval, MarkKind::Line, MarkKind::Arrow, MarkKind::Whiteout, MarkKind::Draw];

    /// Drawn by dragging on the page (not made from text).
    pub fn is_shape(self) -> bool {
        matches!(self, MarkKind::Rectangle | MarkKind::Oval | MarkKind::Line | MarkKind::Arrow | MarkKind::Whiteout | MarkKind::Draw)
    }

    /// A line from a start to an end: its box keeps the two points in that order.
    pub fn is_line(self) -> bool {
        matches!(self, MarkKind::Line | MarkKind::Arrow)
    }

    /// Its boxes are segments from a start to an end, so the two points keep their order.
    pub fn keeps_order(self) -> bool {
        self.is_line() || self == MarkKind::Draw
    }

    pub fn label(self) -> &'static str {
        match self {
            MarkKind::Highlight => "Highlight",
            MarkKind::Underline => "Underline",
            MarkKind::StrikeOut => "Strikeout",
            MarkKind::Squiggly => "Squiggly",
            MarkKind::Rectangle => "Rectangle",
            MarkKind::Oval => "Oval",
            MarkKind::Line => "Line",
            MarkKind::Arrow => "Arrow",
            MarkKind::Whiteout => "Whiteout",
            MarkKind::Draw => "Draw",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            MarkKind::Highlight => "Highlight the selected text",
            MarkKind::Underline => "Underline the selected text",
            MarkKind::StrikeOut => "Strike out the selected text",
            MarkKind::Squiggly => "Put a wavy line under the selected text",
            MarkKind::Rectangle => "Drag on the page to draw a rectangle",
            MarkKind::Oval => "Drag on the page to draw an oval",
            MarkKind::Line => "Drag on the page to draw a line",
            MarkKind::Arrow => "Drag on the page to draw an arrow; the head is where you let go",
            MarkKind::Whiteout => "Drag to cover an area with white. The text under it stays in the file: use Redact to remove it",
            MarkKind::Draw => "Drag on the page to draw freehand",
        }
    }

    /// The annotation subtype in the PDF.
    pub fn subtype(self) -> &'static [u8] {
        match self {
            MarkKind::Highlight => b"Highlight",
            MarkKind::Underline => b"Underline",
            MarkKind::StrikeOut => b"StrikeOut",
            MarkKind::Squiggly => b"Squiggly",
            MarkKind::Rectangle => b"Square",
            MarkKind::Oval => b"Circle",
            MarkKind::Line | MarkKind::Arrow => b"Line",
            MarkKind::Whiteout => b"Square",
            MarkKind::Draw => b"Ink",
        }
    }

}

/// The ready colours of a mark (names for the tips, then red, green, blue). Any other one comes from the picker.
pub const COLOURS: [(&str, [u8; 3]); 6] = [
    ("Yellow", [255, 235, 0]),
    ("Green", [0, 166, 38]),
    ("Blue", [38, 115, 242]),
    ("Pink", [255, 89, 179]),
    ("Red", [230, 26, 26]),
    ("Orange", [255, 140, 0]),
];

const YELLOW: u32 = 0xff_eb_00;
const GREEN: u32 = 0x00_a6_26;
const RED: u32 = 0xe6_1a_1a;

/// The colour chosen for each kind (0xRRGGBB), in the order of the `MarkKind` variants. Kept until the program closes.
static CHOSEN: [AtomicU32; 10] = [AtomicU32::new(YELLOW), AtomicU32::new(GREEN), AtomicU32::new(RED), AtomicU32::new(GREEN), AtomicU32::new(RED), AtomicU32::new(RED), AtomicU32::new(RED), AtomicU32::new(RED), AtomicU32::new(YELLOW), AtomicU32::new(RED)];

pub fn chosen(kind: MarkKind) -> [u8; 3] {
    let [_, r, g, b] = CHOSEN[kind as usize].load(Ordering::Relaxed).to_be_bytes();
    [r, g, b]
}

pub fn choose(kind: MarkKind, [r, g, b]: [u8; 3]) {
    CHOSEN[kind as usize].store(u32::from_be_bytes([0, r, g, b]), Ordering::Relaxed);
}

/// The handle that moves the whole shape. A box has handles 0..9 (row * 3 + column, 4 unused), a line 0 = start, 1 = end.
pub const MOVE: u8 = 9;

/// The box round all of a mark: left, top, right, bottom.
pub fn bounds(m: &Mark) -> [f32; 4] {
    m.boxes.iter().fold([1.0, 1.0, 0.0, 0.0], |a: [f32; 4], b| {
        [a[0].min(b[0]).min(b[2]), a[1].min(b[1]).min(b[3]), a[2].max(b[0]).max(b[2]), a[3].max(b[1]).max(b[3])]
    })
}

/// The mark after its handle `handle` was dragged by `d` (page fractions). It stays on the page.
pub fn reshaped(m: &Mark, handle: u8, d: (f32, f32)) -> Mark {
    let mut out = m.clone();
    let unit = |v: f32| v.clamp(0.0, 1.0);
    if m.kind.is_line() && handle != MOVE {
        if let Some(b) = out.boxes.first_mut() {
            let k = usize::from(handle.min(1)) * 2;
            b[k] = unit(b[k] + d.0);
            b[k + 1] = unit(b[k + 1] + d.1);
        }
        return out;
    }
    let old = bounds(m);
    let mut new = old;
    if handle == MOVE {
        let dx = d.0.clamp(-old[0], (1.0 - old[2]).max(-old[0]));
        let dy = d.1.clamp(-old[1], (1.0 - old[3]).max(-old[1]));
        new = [old[0] + dx, old[1] + dy, old[2] + dx, old[3] + dy];
    } else {
        match handle % 3 {
            0 => new[0] = unit(old[0] + d.0),
            2 => new[2] = unit(old[2] + d.0),
            _ => {}
        }
        match handle / 3 {
            0 => new[1] = unit(old[1] + d.1),
            2 => new[3] = unit(old[3] + d.1),
            _ => {}
        }
    }
    let map = |v: f32, o0: f32, o1: f32, n0: f32, n1: f32| if o1 - o0 > 1e-6 { n0 + (v - o0) / (o1 - o0) * (n1 - n0) } else { v + n0 - o0 };
    for b in &mut out.boxes {
        for (i, v) in b.iter_mut().enumerate() {
            let a = i % 2;
            *v = unit(map(*v, old[a], old[a + 2], new[a], new[a + 2]));
        }
        // a box dragged past its other side is turned the right way again
        if !m.kind.keeps_order() {
            *b = [b[0].min(b[2]), b[1].min(b[3]), b[0].max(b[2]), b[1].max(b[3])];
        }
    }
    out
}

/// The list with mark `k` in another colour; `None` when there is no such mark or it has that colour already.
pub fn recoloured(old: &Option<Marks>, k: usize, colour: [u8; 3]) -> Option<Option<Marks>> {
    let mut list: Vec<Mark> = (**old.as_ref()?).clone();
    let mark = list.get_mut(k).filter(|m| m.colour != colour)?;
    mark.colour = colour;
    Some(Some(Arc::new(list)))
}

#[derive(Clone, PartialEq, Debug)]
pub struct Mark {
    pub kind: MarkKind,
    /// Red, green, blue.
    pub colour: [u8; 3],
    /// One box per line: left, top, right, bottom, fractions of the page as stored.
    pub boxes: Vec<[f32; 4]>,
}

/// The marks of a page; `None` = none. Shared by the page and its copies.
pub type Marks = Arc<Vec<Mark>>;

/// The list with `mark` added; `None` when the mark has no usable box or the page has too many marks.
pub fn added(old: &Option<Marks>, mark: Mark) -> Option<Option<Marks>> {
    let boxes: Vec<[f32; 4]> = mark
        .boxes
        .iter()
        .take(MAX_BOXES)
        .filter(|b| b.iter().all(|v| v.is_finite()))
        .map(|b| {
            let c = b.map(|v| v.clamp(0.0, 1.0));
            if mark.kind.keeps_order() { c } else { [c[0].min(c[2]), c[1].min(c[3]), c[0].max(c[2]), c[1].max(c[3])] }
        })
        // a level or upright line has no height or no width
        .filter(|b| {
            let (w, h) = ((b[2] - b[0]).abs(), (b[3] - b[1]).abs());
            if mark.kind.keeps_order() { w > 1e-5 || h > 1e-5 } else { w > 1e-5 && h > 1e-5 }
        })
        .collect();
    let mut list: Vec<Mark> = old.as_ref().map(|m| (**m).clone()).unwrap_or_default();
    if boxes.is_empty() || list.len() >= MAX_MARKS {
        return None;
    }
    list.push(Mark { kind: mark.kind, colour: mark.colour, boxes });
    Some(Some(Arc::new(list)))
}

/// A freehand stroke through `points` as segments, none longer than 0.005 of the page (or 1/1000 of the stroke), so
/// the eraser can cut it finely.
pub fn stroke(points: &[(f32, f32)]) -> Vec<[f32; 4]> {
    let every = points.len().div_ceil(MAX_BOXES / 2).max(1);
    let mut kept: Vec<(f32, f32)> = points.iter().copied().step_by(every).collect();
    if let Some(&last) = points.last() {
        if kept.last() != Some(&last) {
            kept.push(last);
        }
    }
    let len = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0).hypot(b.1 - a.1);
    let total: f32 = kept.windows(2).map(|w| len(w[0], w[1])).sum();
    let step = (total / 1000.0).max(0.005);
    let mut out = Vec::new();
    for w in kept.windows(2) {
        let (a, b) = (w[0], w[1]);
        let parts = (len(a, b) / step).ceil().clamp(1.0, 1000.0) as u32;
        let at = |i: u32| {
            if i == parts {
                return b;
            }
            let t = i as f32 / parts as f32;
            (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
        };
        for i in 0..parts {
            let (p, q) = (at(i), at(i + 1));
            out.push([p.0, p.1, q.0, q.1]);
        }
    }
    out.truncate(MAX_BOXES);
    out
}

/// The list without the freehand segments for which `cut` is true; `None` when nothing was cut. A stroke with no
/// segment left goes away.
pub fn erased(old: &Option<Marks>, cut: impl Fn(&[f32; 4]) -> bool) -> Option<Option<Marks>> {
    let old = old.as_ref()?;
    let mut changed = false;
    let mut list = Vec::with_capacity(old.len());
    for mark in old.iter() {
        let mut m = mark.clone();
        if m.kind == MarkKind::Draw {
            m.boxes.retain(|b| !cut(b));
            changed |= m.boxes.len() != mark.boxes.len();
        }
        if !m.boxes.is_empty() {
            list.push(m);
        }
    }
    changed.then(|| (!list.is_empty()).then(|| Arc::new(list)))
}

/// The list without the marks at `gone`; `None` (outer) when none of them exists, `Some(None)` when no mark is left.
pub fn without(old: &Option<Marks>, gone: &[usize]) -> Option<Option<Marks>> {
    let old = old.as_ref()?;
    let list: Vec<Mark> = old.iter().enumerate().filter(|(k, _)| !gone.contains(k)).map(|(_, m)| m.clone()).collect();
    if list.len() == old.len() {
        return None;
    }
    Some(if list.is_empty() { None } else { Some(Arc::new(list)) })
}

/// The text marks (not shapes) under the selected lines `lines`. A mark is under a line when they overlap sideways and by
/// half the height of the lower one, so the marks of the neighbour lines do not count.
pub fn touching(marks: &[Mark], lines: &[[f32; 4]]) -> Vec<usize> {
    let under = |b: &[f32; 4], l: &[f32; 4]| {
        let w = b[2].min(l[2]) - b[0].max(l[0]);
        let h = b[3].min(l[3]) - b[1].max(l[1]);
        w > 0.0 && h > 0.0 && h >= 0.5 * (b[3] - b[1]).min(l[3] - l[1])
    };
    marks.iter().enumerate().filter(|(_, m)| !m.kind.is_shape() && m.boxes.iter().any(|b| lines.iter().any(|l| under(b, l)))).map(|(k, _)| k).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(kind: MarkKind) -> Mark {
        Mark { kind, colour: [0; 3], boxes: vec![[0.5, 0.2, 0.1, 0.1]] }
    }

    #[test]
    fn add_orders_and_clamps_the_box() {
        let list = added(&None, one(MarkKind::Highlight)).and_then(|l| l).unwrap();
        assert_eq!(list[0].boxes[0], [0.1, 0.1, 0.5, 0.2]);
    }

    #[test]
    fn a_shape_moves_and_resizes_on_the_page() {
        let m = Mark { kind: MarkKind::Rectangle, colour: [0; 3], boxes: vec![[0.25, 0.25, 0.5, 0.5]] };
        assert_eq!(reshaped(&m, MOVE, (1.0, 0.0)).boxes[0], [0.75, 0.25, 1.0, 0.5]);
        assert_eq!(reshaped(&m, 8, (0.25, 0.25)).boxes[0], [0.25, 0.25, 0.75, 0.75]);
    }

    #[test]
    fn add_refuses_an_empty_box() {
        let flat = Mark { kind: MarkKind::Underline, colour: [0; 3], boxes: vec![[0.2, 0.2, 0.2, 0.4], [f32::NAN, 0.0, 1.0, 1.0]] };
        assert!(added(&None, flat).is_none());
    }

    #[test]
    fn a_level_line_keeps_its_direction() {
        let line = Mark { kind: MarkKind::Arrow, colour: [0; 3], boxes: vec![[0.5, 0.2, 0.1, 0.2]] };
        let list = added(&None, line).and_then(|l| l).unwrap();
        assert_eq!(list[0].boxes[0], [0.5, 0.2, 0.1, 0.2]);
    }

    #[test]
    fn a_stroke_is_cut_into_short_joined_segments() {
        let s = stroke(&[(0.1, 0.1), (0.2, 0.1)]);
        assert!(s.len() >= 20);
        assert!(s.windows(2).all(|w| w[0][2] == w[1][0] && w[0][3] == w[1][1]));
        assert_eq!(s.last().map(|b| b[2]), Some(0.2));
        assert!(stroke(&[(0.5, 0.5)]).is_empty());
    }

    #[test]
    fn the_eraser_cuts_drawings_only() {
        let draw = Mark { kind: MarkKind::Draw, colour: [0; 3], boxes: stroke(&[(0.1, 0.1), (0.2, 0.1)]) };
        let list = added(&added(&None, one(MarkKind::Highlight)).unwrap(), draw).unwrap();
        assert!(erased(&list, |_| false).is_none());
        let left = erased(&list, |_| true).unwrap().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].kind, MarkKind::Highlight);
    }

    #[test]
    fn remove_the_last_one_leaves_none() {
        let list = added(&None, one(MarkKind::StrikeOut)).unwrap();
        assert_eq!(without(&list, &[1]), None);
        assert_eq!(without(&list, &[]), None);
        assert_eq!(without(&list, &[0]), Some(None));
        let two = added(&list, one(MarkKind::Underline)).unwrap();
        let left = without(&two, &[0]).unwrap().unwrap();
        assert_eq!(left[0].kind, MarkKind::Underline);
        assert_eq!(without(&two, &[0, 1]), Some(None));
    }

    #[test]
    fn touching_takes_the_marks_under_the_selected_lines_only() {
        let mark = |kind, b| Mark { kind, colour: [0; 3], boxes: vec![b] };
        let marks = [
            mark(MarkKind::Highlight, [0.1, 0.10, 0.5, 0.13]),
            // the next line, its box reaching a little into the first
            mark(MarkKind::Underline, [0.1, 0.128, 0.5, 0.158]),
            mark(MarkKind::Rectangle, [0.0, 0.0, 1.0, 1.0]),
        ];
        assert_eq!(touching(&marks, &[[0.2, 0.10, 0.3, 0.13]]), vec![0]);
        assert_eq!(touching(&marks, &[[0.0, 0.0, 1.0, 0.13], [0.0, 0.128, 1.0, 0.158]]), vec![0, 1]);
        assert!(touching(&marks, &[[0.6, 0.10, 0.9, 0.13]]).is_empty());
        assert!(touching(&marks, &[]).is_empty());
    }
}
