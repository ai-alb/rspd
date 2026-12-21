//! Text marks on a PDF page (v9.79, design.md "v9.79"): highlight, underline, strikeout. A mark is one box per line of
//! the selected text, as fractions of the page as stored (left, top, right, bottom; 0 to 1, from the top left, before the
//! own turn of the card), so it does not depend on the zoom or on a crop. The export writes each mark as a PDF annotation.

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
}

impl MarkKind {
    pub const ALL: [MarkKind; 3] = [MarkKind::Highlight, MarkKind::Underline, MarkKind::StrikeOut];

    pub fn label(self) -> &'static str {
        match self {
            MarkKind::Highlight => "Highlight",
            MarkKind::Underline => "Underline",
            MarkKind::StrikeOut => "Strikeout",
        }
    }

    pub fn tip(self) -> &'static str {
        match self {
            MarkKind::Highlight => "Highlight the selected text in yellow",
            MarkKind::Underline => "Underline the selected text in green",
            MarkKind::StrikeOut => "Strike out the selected text in red",
        }
    }

    /// The annotation subtype in the PDF.
    pub fn subtype(self) -> &'static [u8] {
        match self {
            MarkKind::Highlight => b"Highlight",
            MarkKind::Underline => b"Underline",
            MarkKind::StrikeOut => b"StrikeOut",
        }
    }

    /// The fixed colour (red, green, blue) of the kind.
    pub fn rgb(self) -> [f32; 3] {
        match self {
            MarkKind::Highlight => [1.0, 0.92, 0.0],
            MarkKind::Underline => [0.0, 0.65, 0.15],
            MarkKind::StrikeOut => [0.9, 0.1, 0.1],
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Mark {
    pub kind: MarkKind,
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
    list.push(Mark { kind: mark.kind, boxes });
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
        Mark { kind, boxes: vec![[0.5, 0.2, 0.1, 0.1]] }
    }

    #[test]
    fn add_orders_and_clamps_the_box() {
        let list = added(&None, one(MarkKind::Highlight)).and_then(|l| l).unwrap();
        assert_eq!(list[0].boxes[0], [0.1, 0.1, 0.5, 0.2]);
    }

    #[test]
    fn add_refuses_an_empty_box() {
        let flat = Mark { kind: MarkKind::Underline, boxes: vec![[0.2, 0.2, 0.2, 0.4], [f32::NAN, 0.0, 1.0, 1.0]] };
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
