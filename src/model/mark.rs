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
}

impl Mark {
    pub fn rgb(&self) -> [f32; 3] {
        COLOURS.get(usize::from(self.colour)).unwrap_or(&COLOURS[0]).1
    }
}

impl MarkKind {
    /// The kinds made from selected text.
    pub const TEXT: [MarkKind; 4] = [MarkKind::Highlight, MarkKind::Underline, MarkKind::StrikeOut, MarkKind::Squiggly];
    pub const ALL: [MarkKind; 6] = [MarkKind::Highlight, MarkKind::Underline, MarkKind::StrikeOut, MarkKind::Squiggly, MarkKind::Rectangle, MarkKind::Oval];

    /// Drawn by dragging on the page (not made from text).
    pub fn is_shape(self) -> bool {
        matches!(self, MarkKind::Rectangle | MarkKind::Oval)
    }

    pub fn label(self) -> &'static str {
        match self {
            MarkKind::Highlight => "Highlight",
            MarkKind::Underline => "Underline",
            MarkKind::StrikeOut => "Strikeout",
            MarkKind::Squiggly => "Squiggly",
            MarkKind::Rectangle => "Rectangle",
            MarkKind::Oval => "Oval",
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
static CHOSEN: [AtomicU8; 6] = [AtomicU8::new(0), AtomicU8::new(1), AtomicU8::new(4), AtomicU8::new(1), AtomicU8::new(4), AtomicU8::new(4)];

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
        .map(|b| [b[0].min(b[2]).clamp(0.0, 1.0), b[1].min(b[3]).clamp(0.0, 1.0), b[0].max(b[2]).clamp(0.0, 1.0), b[1].max(b[3]).clamp(0.0, 1.0)])
        .filter(|b| b[2] - b[0] > 1e-5 && b[3] - b[1] > 1e-5)
        .collect();
    let mut list: Vec<Mark> = old.as_ref().map(|m| (**m).clone()).unwrap_or_default();
    if boxes.is_empty() || list.len() >= MAX_MARKS {
        return None;
    }
    list.push(Mark { kind: mark.kind, colour: mark.colour, boxes });
    Some(Some(Arc::new(list)))
}

/// The list without mark `k`; `None` (outer) when there is no such mark, `Some(None)` when it was the last one.
pub fn removed(old: &Option<Marks>, k: usize) -> Option<Option<Marks>> {
    let old = old.as_ref()?;
    if k >= old.len() {
        return None;
    }
    let mut list: Vec<Mark> = (**old).clone();
    list.remove(k);
    Some(if list.is_empty() { None } else { Some(Arc::new(list)) })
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
    fn remove_the_last_one_leaves_none() {
        let list = added(&None, one(MarkKind::StrikeOut)).unwrap();
        assert_eq!(removed(&list, 1), None);
        assert_eq!(removed(&list, 0), Some(None));
        let two = added(&list, one(MarkKind::Underline)).unwrap();
        let left = removed(&two, 0).unwrap().unwrap();
        assert_eq!(left[0].kind, MarkKind::Underline);
    }
}
