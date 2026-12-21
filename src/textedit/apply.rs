//! Edits of text boxes applied to a page's content stream (E2b): matches the finder's glyph run calls to the walk's
//! operators, hides the operators of every edited box and draws a moved copy where the box was put. Pure, unit tests.

use super::typeset::Align;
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
    /// New text boxes (E5): drawn on the page, nothing of the page's own text is touched.
    pub added: Vec<NewBox>,
    /// Black boxes (redaction R1): drawn over everything else. Cover only, nothing under them is removed yet.
    pub redact: Vec<Redact>,
    /// Pictures and drawing objects (`Do`) moved, scaled, turned or deleted (picture tool P2, `pics.rs`).
    pub pics: Vec<super::pics::PicEdit>,
    /// A content stream to write as it is (the proof of a redaction re-reads its own result, `export/redpass.rs`). Never
    /// set on a page of the model.
    pub raw: Option<Raw>,
}

/// A finished content stream and the fonts it uses.
#[derive(Clone, Debug)]
pub struct Raw {
    pub content: std::sync::Arc<Vec<u8>>,
    pub fonts: std::sync::Arc<Vec<super::fontembed::EditFont>>,
    /// Forms the content draws as `/RdFm<k> Do`, written again with their glyphs cut (R6c-3c).
    pub forms: std::sync::Arc<Vec<super::formwalk::FormCut>>,
}

impl PartialEq for Raw {
    fn eq(&self, o: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.content, &o.content)
    }
}

/// A redaction box on the page (R1), black or white (v9.71): top left and size in device space (points from the top left of the page as turned).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Redact {
    pub at: (f64, f64),
    pub w: f64,
    pub h: f64,
    /// Whiteout: the box and the picture pixels under it are white, not black.
    pub white: bool,
}

impl Redact {
    pub fn level(&self) -> u8 {
        if self.white { 255 } else { 0 }
    }
}

/// A text box the person added to the page (E5).
#[derive(Clone, Debug, PartialEq)]
pub struct NewBox {
    pub text: String,
    /// Top left of the box in device space (points from the top left of the page as turned).
    pub at: (f64, f64),
    pub size: f64,
    /// Width in points: the text wraps there.
    pub width: f64,
    /// The width was set by hand (the right handle). Otherwise it fits the words again when they are retyped.
    pub fixed: bool,
    /// Lines the words field showed, wrapped ones too (v9.40). For the outline on the screen only.
    pub rows: usize,
    /// Radians about `at`, clockwise on the screen (v9.37).
    pub turn: f64,
    pub align: Align,
    /// `None` = black.
    pub rgb: Option<[u8; 3]>,
    pub bold: bool,
    pub italic: bool,
    pub family: u16,
    /// A rectangle of this colour is drawn under the text (E6a). `None` = none.
    pub cover: Option<[u8; 3]>,
    /// The old picture of a scanned line (E6c): the pixels of the page picture under this box (device space) are replaced
    /// by the paper round it at export. `None` = none.
    pub erase: Option<Redact>,
}

impl TextEdits {
    /// The boxes whose old picture is filled with paper (E6c), from the added boxes.
    pub fn erase_rects(&self) -> Vec<Redact> {
        self.added.iter().filter_map(|n| n.erase).collect()
    }
}

/// First baseline of an added box below its top, in sizes: where the words field puts it (Arial in a 1.2 line), so the
/// letters sit in the middle of the outline and do not jump when the typing ends.
const ADDED_BASELINE: f64 = 0.93;

/// The job of an added box. `init` = the page's initial transform (from the finder).
pub fn new_job(n: &NewBox, init: &Mat) -> Result<Job, &'static str> {
    let init_inv = inv(init).ok_or("The page has no usable size.")?;
    let turned = super::xform::matrix(n.at, &super::xform::Pose { dx: 0.0, dy: 0.0, scale: 1.0, turn: n.turn });
    Ok(Job {
        text: n.text.clone(),
        size: n.size,
        colour: n.rgb.map(rg).unwrap_or_default(),
        tints: Vec::new(),
        m: mul(&init_inv, &turned),
        at: n.at,
        drop: (ADDED_BASELINE - super::typeset::BASELINE) * n.size,
        width: n.width,
        align: n.align,
        style: edit_key(n.family, n.bold, n.italic),
        // the old picture is filled with paper at export (E6c): no flat rectangle over it
        cover: if n.erase.is_some() { None } else { n.cover },
    })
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
    /// New words (E3): the original runs are hidden and this text is drawn at `t`. `None` = the original runs stay.
    pub text: Option<String>,
    /// Top left of the box in device space (points), where the first line of `text` starts. Used with `text`.
    pub at: (f64, f64),
    /// Font size of `text` in points, before the scale of `t`. Used with `text`.
    pub size: f64,
    /// Width of the box in points: the new text wraps there (0 = no wrap). Used with `text`.
    pub width: f64,
    /// How the lines sit in `width`. Used with `text`.
    pub align: Align,
    /// Own colour (sRGB) of the new text; `None` = the colour of the box's first run. Used with `text`.
    pub rgb: Option<[u8; 3]>,
    /// Bold and italic of the new text (E4c). Used with `text`.
    pub bold: bool,
    pub italic: bool,
    /// Font family (`catalog`): 0 = as the PDF has it, else an installed family. Used with `text`.
    pub family: u16,
    /// Where the words of `text` lie: `(left from at.0, width, height)` in points (v9.61, for the outline).
    pub ext: Option<(f64, f64, f64)>,
}

/// The font key of a family in a style.
pub fn edit_key(family: u16, bold: bool, italic: bool) -> u32 {
    u32::from(family) * 4 + u32::from(bold) + 2 * u32::from(italic)
}

/// `r g b rg` of an sRGB colour, as the fill colour operators of a job.
fn rg(c: [u8; 3]) -> Vec<u8> {
    let f = |v: u8| {
        let t = format!("{:.4}", f64::from(v) / 255.0);
        t.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    format!("{} {} {} rg\n", f(c[0]), f(c[1]), f(c[2])).into_bytes()
}

/// New text of a box, ready to be typeset (E3b).
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub text: String,
    pub size: f64,
    /// Raw fill colour operators of the box's first run (empty = black).
    pub colour: Vec<u8>,
    /// Fill colour operators per letter that is not white space, when the old box had more than one colour; empty =
    /// `colour` for all (v9.57).
    pub tints: Vec<Vec<u8>>,
    /// Initial transform inverse x box transform: device space to the page's user space.
    pub m: Mat,
    pub at: (f64, f64),
    /// The first baseline lies this much lower than usual, points (added boxes).
    pub drop: f64,
    pub width: f64,
    pub align: Align,
    /// Font key: family x 4 + style (0 regular, 1 bold, 2 italic, 3 bold italic).
    pub style: u32,
    /// Colour of the rectangle under the text, `None` = none (E6a).
    pub cover: Option<[u8; 3]>,
}

/// `apply` result: the rewritten content, and the new texts still to be typeset and appended.
#[derive(Debug)]
pub struct Applied {
    pub content: Vec<u8>,
    pub jobs: Vec<Job>,
}

/// The raw fill colour operators in force at a show operator (empty = black), `None` = out of range.
pub(super) fn fill_of(content: &[u8], s: &walk::Show) -> Option<Vec<u8>> {
    let mut colour = Vec::new();
    for (a, b) in [s.cs, s.val].into_iter().flatten() {
        colour.extend_from_slice(content.get(a..b)?);
        colour.push(b'\n');
    }
    Some(colour)
}

/// `content` with the edits applied. `frames` and `init` come from the finder of the same page.
pub fn apply(content: &[u8], frames: &[Mat], init: &Mat, edits: &[BoxEdit]) -> Result<Applied, &'static str> {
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
    let (mut hide, mut copies, mut jobs): (Vec<usize>, Vec<Copy>, Vec<Job>) = (Vec::new(), Vec::new(), Vec::new());
    for e in edits {
        let mut first_show: Option<usize> = None;
        for (k, s) in w.shows.iter().enumerate() {
            let range = first[k]..first[k] + s.runs;
            if !e.calls.iter().any(|c| range.contains(c)) {
                continue;
            }
            hide.push(k);
            first_show.get_or_insert(k);
            if e.keep && e.text.is_none() {
                let frame = frames.get(first[k]).ok_or("Text run missing.")?;
                copies.push(Copy { show: k, ctm: mul(&mul(&init_inv, &e.t), frame) });
            }
        }
        if let (true, Some(text)) = (e.keep, &e.text) {
            let k = first_show.ok_or("A text box of the edit was not found on the page.")?;
            let s = &w.shows[k];
            let mut colour = fill_of(content, s).ok_or("Colour of the text is out of range.")?;
            if let Some(c) = e.rgb {
                colour = rg(c);
            }
            jobs.push(Job { text: text.clone(), size: e.size, colour, tints: Vec::new(), m: mul(&init_inv, &e.t), at: e.at, drop: 0.0, width: e.width, align: e.align, style: edit_key(e.family, e.bold, e.italic), cover: None });
        }
    }
    let content = walk::rewrite(content, &w, &hide, &copies).ok_or("The page content could not be rewritten.")?;
    Ok(Applied { content, jobs })
}

#[cfg(test)]
mod tests {
    use super::*;

    const INIT: Mat = [1.0, 0.0, 0.0, -1.0, 0.0, 792.0];

    fn edit(t: Mat, keep: bool) -> BoxEdit {
        BoxEdit { calls: vec![0], t, keep, text: None, at: (0.0, 0.0), size: 0.0, width: 0.0, align: Align::Left, rgb: None, bold: false, italic: false, family: 0, ext: None }
    }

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
        let out = apply(page, &[frame], &INIT, &[edit([1.0, 0.0, 0.0, 1.0, 50.0, 0.0], true)]).unwrap();
        let t = String::from_utf8(out.content).unwrap();
        assert!(t.contains("3 Tr (Hi) Tj 0 Tr"), "{t}");
        assert!(t.contains("q 12 0 0 12 150 700 cm"), "{t}");
    }

    #[test]
    fn delete_hides_without_copy() {
        let page = b"BT /F1 12 Tf 100 700 Td (Hi) Tj ET";
        let frame = mul(&INIT, &[12.0, 0.0, 0.0, 12.0, 100.0, 700.0]);
        let out = apply(page, &[frame], &INIT, &[edit([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], false)]).unwrap();
        let t = String::from_utf8(out.content).unwrap();
        assert!(t.contains("3 Tr (Hi) Tj 0 Tr") && !t.contains(" cm"), "{t}");
    }

    #[test]
    fn new_text_hides_the_original_and_makes_a_job() {
        let page = b"BT /F1 12 Tf 1 0 0 rg 100 700 Td (Hi) Tj ET";
        let frame = mul(&INIT, &[12.0, 0.0, 0.0, 12.0, 100.0, 700.0]);
        let mut e = edit([1.0, 0.0, 0.0, 1.0, 5.0, 0.0], true);
        e.text = Some("Yo".to_owned());
        e.at = (100.0, 80.0);
        e.size = 12.0;
        let out = apply(page, &[frame], &INIT, &[e]).unwrap();
        let t = String::from_utf8(out.content).unwrap();
        assert!(t.contains("3 Tr (Hi) Tj 0 Tr") && !t.contains(" cm"), "{t}");
        assert_eq!(out.jobs.len(), 1);
        let j = &out.jobs[0];
        assert_eq!((j.text.as_str(), j.size, j.at), ("Yo", 12.0, (100.0, 80.0)));
        assert_eq!(j.colour, b"1 0 0 rg\n");
        assert_eq!(j.m, mul(&inv(&INIT).unwrap(), &[1.0, 0.0, 0.0, 1.0, 5.0, 0.0]));
    }

    #[test]
    fn own_colour_replaces_the_original() {
        let page = b"BT /F1 12 Tf 1 0 0 rg 100 700 Td (Hi) Tj ET";
        let frame = mul(&INIT, &[12.0, 0.0, 0.0, 12.0, 100.0, 700.0]);
        let mut e = edit([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], true);
        e.text = Some("Yo".to_owned());
        e.rgb = Some([255, 0, 51]);
        let out = apply(page, &[frame], &INIT, &[e]).unwrap();
        assert_eq!(out.jobs[0].colour, b"1 0 0.2 rg\n");
        assert_eq!(rg([0, 128, 255]), b"0 0.502 1 rg\n");
    }

    #[test]
    fn deleted_box_makes_no_job() {
        let page = b"BT /F1 12 Tf 100 700 Td (Hi) Tj ET";
        let frame = mul(&INIT, &[12.0, 0.0, 0.0, 12.0, 100.0, 700.0]);
        let mut e = edit([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], false);
        e.text = Some("Yo".to_owned());
        assert!(apply(page, &[frame], &INIT, &[e]).unwrap().jobs.is_empty());
    }

    #[test]
    fn count_mismatch_is_refused() {
        let page = b"BT /F1 12 Tf (Hi) Tj ET";
        assert!(apply(page, &[], &INIT, &[]).is_err());
    }

    #[test]
    fn bold_italic_make_style_3() {
        let page = b"BT /F1 12 Tf 100 700 Td (Hi) Tj ET";
        let frame = mul(&INIT, &[12.0, 0.0, 0.0, 12.0, 100.0, 700.0]);
        let mut e = edit([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], true);
        e.text = Some("Yo".to_owned());
        e.size = 12.0;
        e.bold = true;
        assert_eq!(apply(page, &[frame], &INIT, &[e.clone()]).unwrap().jobs[0].style, 1);
        e.italic = true;
        assert_eq!(apply(page, &[frame], &INIT, &[e]).unwrap().jobs[0].style, 3);
    }

    #[test]
    fn added_box_job() {
        let n = NewBox { text: "Hi".to_owned(), at: (10.0, 20.0), size: 12.0, width: 100.0, fixed: false, rows: 1, turn: 0.0, align: Align::Left, rgb: Some([255, 0, 0]), bold: true, italic: false, family: 4, cover: None, erase: None };
        let j = new_job(&n, &INIT).unwrap();
        assert_eq!(j.style, 17);
        assert_eq!(j.colour, b"1 0 0 rg\n");
        assert_eq!(j.at, (10.0, 20.0));
        assert_eq!(new_job(&NewBox { rgb: None, ..n }, &INIT).unwrap().colour, Vec::<u8>::new());
    }
}
