//! Pictures and drawing objects in the text tool (picture tool P3, design.md "v7.6"). Each `Do` of the page becomes a
//! box in the tool's list, after the text boxes, with the calls `[BASE + n]`: pick, drag, scale, turn, delete, undo and
//! the live picture then work as they do for text. `result` splits the edits again into text edits and `PicEdit`s.

use crate::textedit::{self, BoxEdit, Found, PicEdit, TextBox};

/// Calls of a picture box start here (no page has so many glyph runs).
pub(super) const BASE: usize = 1 << 40;
/// A picture covering more of the page than this is the page's own scan or background: not offered (a click or drag
/// on the page would move it).
const MAX_SHARE: f64 = 0.85;

pub(super) fn is_pic(b: &TextBox) -> bool {
    b.calls.first().is_some_and(|c| *c >= BASE)
}

/// `found` with a box per picture / drawing object. `w`, `h` = the page size in points.
pub(super) fn with_pics(mut found: Found, w: f32, h: f32) -> Found {
    let (w, h) = (f64::from(w.max(1.0)), f64::from(h.max(1.0)));
    let mut add = Vec::new();
    for p in &found.pics {
        let c = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|u| textedit::map(&p.dev, u));
        let (x0, x1) = c.iter().fold((f64::MAX, f64::MIN), |a, q| (a.0.min(q.0), a.1.max(q.0)));
        let (y0, y1) = c.iter().fold((f64::MAX, f64::MIN), |a, q| (a.0.min(q.1), a.1.max(q.1)));
        let (x0, x1, y0, y1) = (x0.max(0.0), x1.min(w), y0.max(0.0), y1.min(h));
        if !(x1 - x0 > 1.0 && y1 - y0 > 1.0) || (x1 - x0) * (y1 - y0) > MAX_SHARE * w * h {
            continue;
        }
        add.push(TextBox { x0: (x0 / w) as f32, y0: (y0 / h) as f32, x1: (x1 / w) as f32, y1: (y1 / h) as f32, size: 0.0, lines: 1, text: String::new(), lock: None, calls: vec![BASE + p.n] });
    }
    found.boxes.extend(add);
    found
}

/// The page's picture edits as box edits of the tool.
pub(super) fn join(pics: &[PicEdit]) -> Vec<BoxEdit> {
    use crate::textedit::Align;
    pics.iter().map(|p| BoxEdit { calls: vec![BASE + p.n], t: p.t, keep: p.keep, text: None, at: (0.0, 0.0), size: 0.0, width: 0.0, align: Align::Left, rgb: None, bold: false, italic: false, family: 0 }).collect()
}

/// The edits of the tool split into text edits and picture edits (only those that change something).
pub(super) fn split(edits: &[BoxEdit]) -> (Vec<BoxEdit>, Vec<PicEdit>) {
    let (pic, text): (Vec<&BoxEdit>, Vec<&BoxEdit>) = edits.iter().partition(|e| e.calls.first().is_some_and(|c| *c >= BASE));
    let mut pics: Vec<PicEdit> = pic.iter().filter(|e| !e.keep || !textedit::is_identity(&e.t)).map(|e| PicEdit { n: e.calls[0] - BASE, t: e.t, keep: e.keep }).collect();
    pics.sort_by_key(|p| p.n);
    (text.into_iter().cloned().collect(), pics)
}
