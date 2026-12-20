//! Edits of text boxes applied to a page's content stream (E2b): matches the finder's glyph run calls to the walk's
//! operators, hides the operators of every edited box and draws a moved copy where the box was put. Pure, unit tests.

use super::walk::{self, Copy};

/// A 2D matrix `[a b c d e f]`: x' = a x + c y + e, y' = b x + d y + f.
pub type Mat = [f64; 6];

/// `a` after `b` (`b` is applied first, like kurbo's `a * b`).
pub fn mul(a: &Mat, b: &Mat) -> Mat {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

/// The inverse, `None` when the matrix has none.
pub fn inv(m: &Mat) -> Option<Mat> {
    let det = m[0] * m[3] - m[1] * m[2];
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}

/// What was done to the text boxes of one page. Part of a `Page` (an edit makes a new page, like a crop).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextEdits {
    pub boxes: Vec<BoxEdit>,
}

/// What was done to one text box.
#[derive(Clone, Debug, PartialEq)]
pub struct BoxEdit {
    /// The box's glyph run calls (`TextBox::calls`).
    pub calls: Vec<usize>,
    /// Where the box goes: a transform in device space (points from the top left of the page as turned).
    pub t: Mat,
    /// False = the box is deleted: its text is hidden and no copy is drawn.
    pub keep: bool,
}

/// `content` with the edits applied. `frames` and `init` come from the finder of the same page.
pub fn apply(content: &[u8], frames: &[Mat], init: &Mat, edits: &[BoxEdit]) -> Result<Vec<u8>, &'static str> {
    let w = walk::walk(content);
    let total: usize = w.shows.iter().map(|s| s.runs).sum();
    if total != frames.len() {
        return Err("The text operators of this page do not match the text the program sees (text in a form, or a missing font).");
    }
    let init_inv = inv(init).ok_or("The page has no usable size.")?;
    // first call of each operator
    let mut first = Vec::with_capacity(w.shows.len());
    let mut at = 0usize;
    for s in &w.shows {
        first.push(at);
        at += s.runs;
    }
    let (mut hide, mut copies): (Vec<usize>, Vec<Copy>) = (Vec::new(), Vec::new());
    for e in edits {
        for (k, s) in w.shows.iter().enumerate() {
            let range = first[k]..first[k] + s.runs;
            if !e.calls.iter().any(|c| range.contains(c)) {
                continue;
            }
            hide.push(k);
            if e.keep {
                let frame = frames.get(first[k]).ok_or("Text run missing.")?;
                copies.push(Copy { show: k, ctm: mul(&mul(&init_inv, &e.t), frame) });
            }
        }
    }
    walk::rewrite(content, &w, &hide, &copies).ok_or("The page content could not be rewritten.")
}

#[cfg(test)]
mod tests {
    use super::*;

    const INIT: Mat = [1.0, 0.0, 0.0, -1.0, 0.0, 792.0];

    #[test]
    fn inverse_undoes() {
        let m = [2.0, 0.5, -1.0, 3.0, 10.0, -4.0];
        let i = inv(&m).unwrap();
        let id = mul(&m, &i);
        for (a, b) in id.iter().zip([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]) {
            assert!((a - b).abs() < 1e-9);
        }
    }

    #[test]
    fn moved_copy_lands_50_points_right() {
        let page = b"BT /F1 12 Tf 100 700 Td (Hi) Tj ET";
        // what the interpreter reports: device frame of the first glyph = initial transform x text matrix with size
        let frame = mul(&INIT, &[12.0, 0.0, 0.0, 12.0, 100.0, 700.0]);
        let out = apply(page, &[frame], &INIT, &[BoxEdit { calls: vec![0], t: [1.0, 0.0, 0.0, 1.0, 50.0, 0.0], keep: true }]).unwrap();
        let t = String::from_utf8(out).unwrap();
        assert!(t.contains("3 Tr (Hi) Tj 0 Tr"), "{t}");
        assert!(t.contains("q 12 0 0 12 150 700 cm"), "{t}");
    }

    #[test]
    fn delete_hides_without_copy() {
        let page = b"BT /F1 12 Tf 100 700 Td (Hi) Tj ET";
        let frame = mul(&INIT, &[12.0, 0.0, 0.0, 12.0, 100.0, 700.0]);
        let out = apply(page, &[frame], &INIT, &[BoxEdit { calls: vec![0], t: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], keep: false }]).unwrap();
        let t = String::from_utf8(out).unwrap();
        assert!(t.contains("3 Tr (Hi) Tj 0 Tr") && !t.contains(" cm"), "{t}");
    }

    #[test]
    fn count_mismatch_is_refused() {
        let page = b"BT /F1 12 Tf (Hi) Tj ET";
        assert!(apply(page, &[], &INIT, &[]).is_err());
    }
}
