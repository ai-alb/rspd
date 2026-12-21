//! Remove mode of the PDF page crop (I12, design.md "I12 PDF-page crop / split plan"): the part of the page outside the kept
//! rectangle is cut away like the black boxes of the redaction tool. Four bands round the rectangle go through the same engine
//! (text glyphs cut, pictures painted out, drawing objects cut), then the page box shows only the kept part.
//! Limit: only the page as shown is covered, what lies beyond the page box stays in the file.

use std::borrow::Cow;

use crate::model::keep::Keep;
use crate::model::page::Page;
use crate::textedit::{Redact, TextEdits};

/// Smallest band side in points: a thinner band has nothing to cut.
const MIN: f64 = 0.01;

/// The bands of the page outside `k` (top, bottom, left, right), in device space: points from the top left of the page as shown.
pub fn bands(k: &Keep) -> Vec<Redact> {
    let (fw, fh) = (f64::from(k.fw), f64::from(k.fh));
    let (x0, y0) = (f64::from(k.x), f64::from(k.y));
    let (x1, y1) = (f64::from(k.x + k.w), f64::from(k.y + k.h));
    let all = [
        Redact { at: (0.0, 0.0), w: fw, h: y0, white: false },
        Redact { at: (0.0, y1), w: fw, h: fh - y1, white: false },
        Redact { at: (0.0, y0), w: x0, h: y1 - y0, white: false },
        Redact { at: (x1, y0), w: fw - x1, h: y1 - y0, white: false },
    ];
    all.into_iter().filter(|r| r.w > MIN && r.h > MIN).collect()
}

/// The edits the export applies to `page`: its own text edits, or in remove mode the bands outside the part it keeps (a page
/// has never both, `Page::with_edits`). `None` = nothing to apply.
pub fn edits_of(page: &Page) -> Option<Cow<'_, TextEdits>> {
    if let Some(e) = &page.edits {
        return Some(Cow::Borrowed(&**e));
    }
    let k = page.keep.as_ref().filter(|k| k.remove)?;
    let redact = bands(k);
    if redact.is_empty() {
        return None;
    }
    Some(Cow::Owned(TextEdits { redact, ..TextEdits::default() }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_bands_round_the_part() {
        let k = Keep::new(100.0, 50.0, 300.0, 350.0, 600.0, 800.0).unwrap();
        let b = bands(&k);
        assert_eq!(b.len(), 4);
        assert_eq!((b[0].at, b[0].w, b[0].h), ((0.0, 0.0), 600.0, 50.0));
        assert_eq!((b[1].at, b[1].w, b[1].h), ((0.0, 350.0), 600.0, 450.0));
        assert_eq!((b[2].at, b[2].w, b[2].h), ((0.0, 50.0), 100.0, 300.0));
        assert_eq!((b[3].at, b[3].w, b[3].h), ((300.0, 50.0), 300.0, 300.0));
    }

    #[test]
    fn no_band_where_the_part_touches_the_edge() {
        let k = Keep::new(0.0, 0.0, 300.0, 800.0, 600.0, 800.0).unwrap();
        let b = bands(&k);
        assert_eq!(b.len(), 1);
        assert_eq!((b[0].at, b[0].w, b[0].h), ((300.0, 0.0), 300.0, 800.0));
    }
}
