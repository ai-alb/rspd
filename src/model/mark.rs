//! Text marks on a PDF page (v9.79, design.md "v9.79"): highlight, underline, strikeout. A mark is one box per line of
//! the selected text, as fractions of the page as stored (left, top, right, bottom; 0 to 1, from the top left, before the
//! own turn of the card), so it does not depend on the zoom or on a crop. The export writes each mark as a PDF annotation.

use std::sync::atomic::{AtomicU8, Ordering};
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
}

impl Mark {
    pub fn rgb(&self) -> [f32; 3] {
        if self.kind == MarkKind::Whiteout {
            return [1.0, 1.0, 1.0];
        }
        COLOURS.get(usize::from(self.colour)).unwrap_or(&COLOURS[0]).1
    }
}

impl MarkKind {
    /// The kinds made from selected text.
    pub const TEXT: [MarkKind; 4] = [MarkKind::Highlight, MarkKind::Underline, MarkKind::StrikeOut, MarkKind::Squiggly];
    pub const ALL: [MarkKind; 9] = [MarkKind::Highlight, MarkKind::Underline, MarkKind::StrikeOut, MarkKind::Squiggly, MarkKind::Rectangle, MarkKind::Oval, MarkKind::Line, MarkKind::Arrow, MarkKind::Whiteout];
    /// The kinds drawn by dragging, in the order of the tool buttons.
    pub const SHAPES: [MarkKind; 5] = [MarkKind::Rectangle, MarkKind::Oval, MarkKind::Line, MarkKind::Arrow, MarkKind::Whiteout];

    /// Drawn by dragging on the page (not made from text).
    pub fn is_shape(self) -> bool {
        matches!(self, MarkKind::Rectangle | MarkKind::Oval | MarkKind::Line | MarkKind::Arrow | MarkKind::Whiteout)
    }

    /// A line from a start to an end: its box keeps the two points in that order.
    pub fn is_line(self) -> bool {
        matches!(self, MarkKind::Line | MarkKind::Arrow)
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
            MarkKind::Whiteout => "Whiteout box",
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
        }
    }

}

/// The colours a mark can have (names for the tips, then red, green, blue).
pub const COLOURS: [(&str, [f32; 3]); 6] = [
    ("Yellow", [1.0, 0.92, 0.0]),
    ("Green", [0.0, 0.65, 0.15]),
    ("Blue", [0.15, 0.45, 0.95]),
    ("Pink", [1.0, 0.35, 0.7]),
    ("Red", [0.9, 0.1, 0.1]),
    ("Orange", [1.0, 0.55, 0.0]),
];

/// The colour chosen for each kind, in the order of `MarkKind::ALL`. Kept until the program closes.
static CHOSEN: [AtomicU8; 9] = [AtomicU8::new(0), AtomicU8::new(1), AtomicU8::new(4), AtomicU8::new(1), AtomicU8::new(4), AtomicU8::new(4), AtomicU8::new(4), AtomicU8::new(4), AtomicU8::new(0)];

pub fn chosen(kind: MarkKind) -> u8 {
    CHOSEN[kind as usize].load(Ordering::Relaxed)
}

pub fn choose(kind: MarkKind, colour: u8) {
    CHOSEN[kind as usize].store(colour, Ordering::Relaxed);
}

/// The list with mark `k` in another colour; `None` when there is no such mark or it has that colour already.
pub fn recoloured(old: &Option<Marks>, k: usize, colour: u8) -> Option<Option<Marks>> {
    let mut list: Vec<Mark> = (**old.as_ref()?).clone();
    let mark = list.get_mut(k).filter(|m| m.colour != colour)?;
    mark.colour = colour;
    Some(Some(Arc::new(list)))
}

#[derive(Clone, PartialEq, Debug)]
pub struct Mark {
    pub kind: MarkKind,
    /// Place in `COLOURS`.
    pub colour: u8,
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
            if mark.kind.is_line() { c } else { [c[0].min(c[2]), c[1].min(c[3]), c[0].max(c[2]), c[1].max(c[3])] }
        })
        // a level or upright line has no height or no width
        .filter(|b| {
            let (w, h) = ((b[2] - b[0]).abs(), (b[3] - b[1]).abs());
            if mark.kind.is_line() { w > 1e-5 || h > 1e-5 } else { w > 1e-5 && h > 1e-5 }
        })
        .collect();
    let mut list: Vec<Mark> = old.as_ref().map(|m| (**m).clone()).unwrap_or_default();
    if boxes.is_empty() || list.len() >= MAX_MARKS {
        return None;
    }
    list.push(Mark { kind: mark.kind, colour: mark.colour, boxes });
    Some(Some(Arc::new(list)))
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
        Mark { kind, colour: 0, boxes: vec![[0.5, 0.2, 0.1, 0.1]] }
    }

    #[test]
    fn add_orders_and_clamps_the_box() {
        let list = added(&None, one(MarkKind::Highlight)).and_then(|l| l).unwrap();
        assert_eq!(list[0].boxes[0], [0.1, 0.1, 0.5, 0.2]);
    }

    #[test]
    fn add_refuses_an_empty_box() {
        let flat = Mark { kind: MarkKind::Underline, colour: 0, boxes: vec![[0.2, 0.2, 0.2, 0.4], [f32::NAN, 0.0, 1.0, 1.0]] };
        assert!(added(&None, flat).is_none());
    }

    #[test]
    fn a_level_line_keeps_its_direction() {
        let line = Mark { kind: MarkKind::Arrow, colour: 0, boxes: vec![[0.5, 0.2, 0.1, 0.2]] };
        let list = added(&None, line).and_then(|l| l).unwrap();
        assert_eq!(list[0].boxes[0], [0.5, 0.2, 0.1, 0.2]);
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
        let mark = |kind, b| Mark { kind, colour: 0, boxes: vec![b] };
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
