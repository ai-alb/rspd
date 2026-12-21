//! Text boxes from glyph runs (E1): runs on one baseline become lines, lines that follow each other with the same
//! size and alignment become boxes (one paragraph, like the boxes of Acrobat's Edit PDF). Pure geometry in one unit
//! (the caller uses fractions of the page), no dependencies. Thresholds are first guesses: tune on user screenshots.

use super::typeset::Align;

/// A piece of text with its box. A glyph run, a line or a box, by where it is used.
#[derive(Clone, Debug)]
pub struct Run {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    /// Font size in the same unit as the box (the caller uses page fractions of the height).
    pub size: f32,
    pub text: String,
    /// Why this text cannot be edited, `None` = it can.
    pub lock: Option<&'static str>,
    /// Numbers of the interpreter's glyph run calls this text came from (E2b: they tell which operators draw it).
    pub calls: Vec<usize>,
}

/// One paragraph.
#[derive(Clone, Debug)]
pub struct TextBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub size: f32,
    pub lines: usize,
    /// Lines joined by `\n`.
    pub text: String,
    pub lock: Option<&'static str>,
    pub calls: Vec<usize>,
    /// The PDF's name of the font (no subset tag), empty = not told. Set by the finder.
    pub font: String,
    /// The copy of that font in the file (`embedded`), 0 = none.
    pub emb: u16,
    /// The colour of the text on screen, set by the finder.
    pub rgb: Option<[u8; 3]>,
    /// The letters (no white space) with an index into `colours`; both empty unless the box has several colours.
    pub tints: Vec<(char, usize)>,
    pub colours: Vec<[u8; 3]>,
    /// How the lines sit in the box (v9.73): the edge they agree on. One line: left (a lone line cannot tell).
    pub align: Align,
}

/// Runs shown one after the other on the same baseline: closest gap, in sizes.
const NEAR_AFTER: f32 = 2.0;
const NEAR_BEFORE: f32 = -0.5;
/// Share of the size two runs may differ in height of centre and still be one line.
const SAME_LINE: f32 = 0.4;
/// A gap wider than this share of the size is shown as a space when two runs join.
const SPACE_GAP: f32 = 0.2;
/// Largest gap between two lines of one box, in sizes (a normal line gap is about 0.2 to 0.3).
const LINE_GAP: f32 = 0.6;
/// Smallest gap: lines may overlap a little (tight leading).
const LINE_OVERLAP: f32 = -0.5;
/// Sizes of two lines of one box differ at most by this factor.
const SIZE_RATIO: f32 = 1.25;
/// Left edge, centre or right edge of two lines of one box agree within this many sizes.
const ALIGN: f32 = 2.5;
/// Lines of one box agree on an edge within this many sizes to give the box that alignment.
const ALIGN_TOL: f32 = 0.4;
/// Runs looked at back when a run looks for its line.
const LOOK_BACK: usize = 48;

fn cy(r: &Run) -> f32 {
    (r.y0 + r.y1) * 0.5
}

fn union(a: &mut Run, b: &Run) {
    a.x0 = a.x0.min(b.x0);
    a.y0 = a.y0.min(b.y0);
    a.x1 = a.x1.max(b.x1);
    a.y1 = a.y1.max(b.y1);
    a.size = a.size.max(b.size);
    a.lock = a.lock.or(b.lock);
    a.calls.extend_from_slice(&b.calls);
}

/// Joins the runs that sit on one baseline into lines.
pub fn lines(mut runs: Vec<Run>) -> Vec<Run> {
    runs.sort_by(|a, b| cy(a).total_cmp(&cy(b)).then(a.x0.total_cmp(&b.x0)));
    let mut out: Vec<Run> = Vec::new();
    for r in runs {
        let mut hit: Option<(usize, bool)> = None;
        for (i, l) in out.iter().enumerate().rev().take(LOOK_BACK) {
            let s = l.size.min(r.size);
            if (cy(l) - cy(&r)).abs() > SAME_LINE * s {
                continue;
            }
            let after = r.x0 - l.x1;
            let before = l.x0 - r.x1;
            if after >= NEAR_BEFORE * s && after <= NEAR_AFTER * s {
                hit = Some((i, true));
                break;
            }
            if before >= NEAR_BEFORE * s && before <= NEAR_AFTER * s {
                hit = Some((i, false));
                break;
            }
        }
        match hit {
            None => out.push(r),
            Some((i, true)) => {
                let l = &mut out[i];
                let gap = r.x0 - l.x1;
                if gap > SPACE_GAP * l.size.min(r.size) && !l.text.ends_with(' ') && !r.text.starts_with(' ') {
                    l.text.push(' ');
                }
                l.text.push_str(&r.text);
                union(l, &r);
            }
            Some((i, false)) => {
                let l = &mut out[i];
                let gap = l.x0 - r.x1;
                let mut t = r.text.clone();
                if gap > SPACE_GAP * l.size.min(r.size) && !t.ends_with(' ') && !l.text.starts_with(' ') {
                    t.push(' ');
                }
                t.push_str(&l.text);
                l.text = t;
                union(l, &r);
            }
        }
    }
    out
}

/// True when line `l` continues box `b` (whose last line is `last`).
fn continues(b: &TextBox, last: &Run, l: &Run) -> Option<f32> {
    let s = last.size.min(l.size);
    let gap = l.y0 - last.y1;
    if gap < LINE_OVERLAP * s || gap > LINE_GAP * s || l.y0 <= last.y0 {
        return None;
    }
    let ratio = last.size.max(l.size) / last.size.min(l.size).max(f32::EPSILON);
    if ratio > SIZE_RATIO {
        return None;
    }
    let left = (l.x0 - last.x0).abs() <= ALIGN * s;
    let centre = ((l.x0 + l.x1) - (last.x0 + last.x1)).abs() * 0.5 <= ALIGN * 0.6 * s;
    let right = (l.x1 - last.x1).abs() <= ALIGN * 0.6 * s;
    if !(left || centre || right) {
        return None;
    }
    // some overlap in x: a line far to the side (next column) is no continuation
    let overlap = l.x1.min(b.x1) - l.x0.max(b.x0);
    if overlap <= 0.0 {
        return None;
    }
    Some(gap)
}

/// The alignment of the lines of one box, from each line's left and right edge: the edge (left, centre or right) with the
/// smallest spread, if within `ALIGN_TOL` sizes. Left wins ties and justified text; one line or no clear edge = left.
fn align_of(edges: &[(f32, f32)], size: f32) -> Align {
    if edges.len() < 2 {
        return Align::Left;
    }
    let spread = |at: fn(&(f32, f32)) -> f32| {
        let (lo, hi) = edges.iter().map(at).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
        hi - lo
    };
    let (left, centre, right) = (spread(|e| e.0), spread(|e| (e.0 + e.1) * 0.5), spread(|e| e.1));
    let tol = ALIGN_TOL * size;
    if left <= tol {
        Align::Left
    } else if centre <= tol && centre <= right {
        Align::Centre
    } else if right <= tol {
        Align::Right
    } else {
        Align::Left
    }
}

/// Groups lines (from `lines`) into boxes, in reading order top to bottom, left to right within a row.
pub fn boxes(mut ls: Vec<Run>) -> Vec<TextBox> {
    ls.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
    // a box and its last line
    let mut out: Vec<(TextBox, Run, Vec<(f32, f32)>)> = Vec::new();
    for l in ls {
        let mut best: Option<(usize, f32)> = None;
        for (i, (b, last, _)) in out.iter().enumerate() {
            if let Some(gap) = continues(b, last, &l) {
                if best.is_none_or(|(_, g)| gap < g) {
                    best = Some((i, gap));
                }
            }
        }
        match best {
            Some((i, _)) => {
                let (b, last, edges) = &mut out[i];
                edges.push((l.x0, l.x1));
                b.x0 = b.x0.min(l.x0);
                b.y0 = b.y0.min(l.y0);
                b.x1 = b.x1.max(l.x1);
                b.y1 = b.y1.max(l.y1);
                b.size = b.size.max(l.size);
                b.lines += 1;
                b.text.push('\n');
                b.text.push_str(&l.text);
                b.lock = b.lock.or(l.lock);
                b.calls.extend_from_slice(&l.calls);
                *last = l;
            }
            None => {
                let b = TextBox { x0: l.x0, y0: l.y0, x1: l.x1, y1: l.y1, size: l.size, lines: 1, text: l.text.clone(), lock: l.lock, calls: l.calls.clone(), font: String::new(), emb: 0, rgb: None, tints: Vec::new(), colours: Vec::new(), align: Align::Left };
                let edges = vec![(l.x0, l.x1)];
                out.push((b, l, edges));
            }
        }
    }
    let mut boxes: Vec<TextBox> = out
        .into_iter()
        .map(|(mut b, _, edges)| {
            b.align = align_of(&edges, b.size);
            b
        })
        .collect();
    boxes.sort_by(|a, b| a.y0.total_cmp(&b.y0).then(a.x0.total_cmp(&b.x0)));
    boxes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(x0: f32, y0: f32, x1: f32, text: &str) -> Run {
        Run { x0, y0, x1, y1: y0 + 0.012, size: 0.012, text: text.to_owned(), lock: None, calls: vec![] }
    }

    #[test]
    fn two_runs_on_a_baseline_make_one_line() {
        let l = lines(vec![run(0.1, 0.1, 0.2, "Hello"), run(0.21, 0.1, 0.3, "world")]);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].text, "Hello world");
    }

    #[test]
    fn centred_lines_make_a_centred_box_and_left_lines_a_left_box() {
        let mid = boxes(lines(vec![run(0.30, 0.10, 0.70, "long line"), run(0.40, 0.1165, 0.60, "short")]));
        assert_eq!((mid.len(), mid[0].align), (1, Align::Centre));
        let left = boxes(lines(vec![run(0.10, 0.10, 0.50, "long line"), run(0.10, 0.1165, 0.30, "short")]));
        assert_eq!(left[0].align, Align::Left);
        let right = boxes(lines(vec![run(0.30, 0.10, 0.70, "long line"), run(0.50, 0.1165, 0.70, "short")]));
        assert_eq!(right[0].align, Align::Right);
        let one = boxes(lines(vec![run(0.30, 0.10, 0.70, "alone")]));
        assert_eq!(one[0].align, Align::Left);
    }

    #[test]
    fn lines_close_together_make_one_box_and_far_ones_two() {
        let ls = lines(vec![run(0.1, 0.10, 0.5, "a"), run(0.1, 0.1165, 0.5, "b"), run(0.1, 0.30, 0.5, "c")]);
        let b = boxes(ls);
        assert_eq!(b.len(), 2);
        assert_eq!(b[0].lines, 2);
        assert_eq!(b[0].text, "a\nb");
    }
}
