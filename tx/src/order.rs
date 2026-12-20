//! Reading order for text lines: rows top to bottom, text columns left to right.
//! Pure geometry, no dependencies. Tuned on real PP-OCRv6 boxes of test pages p4 (invoice table) and p5 (two columns).
//! 1. Gutters: x-runs inside the text area where at most 15 % of the lines reach (title lines may cross).
//! 2. A line that covers half of a gutter is a spanning line (title, heading): it splits the page into bands.
//! 3. Gutters count only if every column has >= 3 lines and median line width / height >= 8 (text, not table cells).
//! 4. Band with columns: column by column, top to bottom. Else: rows (lines sharing a y-range) top to bottom, left to right.

#[derive(Clone, Copy, Debug)]
pub struct Line {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Line {
    fn cx(&self) -> f32 {
        (self.x0 + self.x1) * 0.5
    }
    fn cy(&self) -> f32 {
        (self.y0 + self.y1) * 0.5
    }
    fn h(&self) -> f32 {
        (self.y1 - self.y0).max(1.0)
    }
}

const GUTTER_MIN: f32 = 0.025; // gutter width, share of page width
const TOLERANCE_PCT: usize = 15; // lines allowed to cross a gutter, share of all lines
const SPAN_SHARE: f32 = 0.5; // share of a gutter a line must cover to be spanning
const MIN_COL_LINES: usize = 3;
const MIN_ASPECT: f32 = 8.0; // median width / height of a text column line
const ROW_OVERLAP: f32 = 0.5; // share of the smaller height two lines share to be one row

/// Indices of `lines` in reading order. `page_w` = page width in the same unit as the boxes.
pub fn reading_order(lines: &[Line], page_w: f32) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..lines.len()).collect();
    idx.sort_by(|&a, &b| lines[a].cy().total_cmp(&lines[b].cy()));
    let gutters = text_gutters(lines, &idx, page_w);
    let mut out = Vec::with_capacity(lines.len());
    let mut band: Vec<usize> = Vec::new();
    for &i in &idx {
        if is_spanning(&lines[i], &gutters) {
            flush_band(lines, &mut band, &gutters, &mut out);
            out.push(i);
        } else {
            band.push(i);
        }
    }
    flush_band(lines, &mut band, &gutters, &mut out);
    out
}

fn is_spanning(l: &Line, gutters: &[(f32, f32)]) -> bool {
    gutters.iter().any(|&(a, b)| (l.x1.min(b) - l.x0.max(a)) >= SPAN_SHARE * (b - a))
}

/// Column index of a line: number of gutters whose middle lies left of its centre.
fn column_of(l: &Line, gutters: &[(f32, f32)]) -> usize {
    gutters.iter().filter(|&&(a, b)| l.cx() > (a + b) * 0.5).count()
}

/// `band` is sorted by y already.
fn flush_band(lines: &[Line], band: &mut Vec<usize>, gutters: &[(f32, f32)], out: &mut Vec<usize>) {
    if band.is_empty() {
        return;
    }
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); gutters.len() + 1];
    for &i in band.iter() {
        buckets[column_of(&lines[i], gutters)].push(i);
    }
    band.clear();
    for b in buckets {
        out.extend(rows(lines, b));
    }
}

/// Lines sorted by y are grouped into rows (shared y-range); each row left to right.
fn rows(lines: &[Line], sorted: Vec<usize>) -> Vec<usize> {
    let mut out = Vec::with_capacity(sorted.len());
    let mut row: Vec<usize> = Vec::new();
    let (mut ry0, mut ry1) = (0.0f32, 0.0f32);
    for i in sorted {
        let l = &lines[i];
        if !row.is_empty() {
            let n = row.len() as f32;
            let (a0, a1) = (ry0 / n, ry1 / n);
            let shared = a1.min(l.y1) - a0.max(l.y0);
            if shared >= ROW_OVERLAP * (a1 - a0).min(l.h()).max(1.0) {
                row.push(i);
                ry0 += l.y0;
                ry1 += l.y1;
                continue;
            }
            row.sort_by(|&a, &b| lines[a].x0.total_cmp(&lines[b].x0));
            out.append(&mut row);
        }
        row.push(i);
        ry0 = l.y0;
        ry1 = l.y1;
    }
    row.sort_by(|&a, &b| lines[a].x0.total_cmp(&lines[b].x0));
    out.extend(row);
    out
}

/// Gutters of the page (x-ranges), empty unless they split real text columns.
fn text_gutters(lines: &[Line], by_y: &[usize], page_w: f32) -> Vec<(f32, f32)> {
    let g = find_gutters(lines, page_w);
    if g.is_empty() {
        return g;
    }
    let mut cols: Vec<Vec<usize>> = vec![Vec::new(); g.len() + 1];
    for &i in by_y {
        if !is_spanning(&lines[i], &g) {
            cols[column_of(&lines[i], &g)].push(i);
        }
    }
    for c in &cols {
        if c.len() < MIN_COL_LINES {
            return Vec::new();
        }
        let mut asp: Vec<f32> = c.iter().map(|&i| (lines[i].x1 - lines[i].x0) / lines[i].h()).collect();
        asp.sort_by(|a, b| a.total_cmp(b));
        if asp[asp.len() / 2] < MIN_ASPECT {
            return Vec::new();
        }
    }
    g
}

/// x-runs inside the text area where few lines reach and that have lines on both sides.
fn find_gutters(lines: &[Line], page_w: f32) -> Vec<(f32, f32)> {
    let mut xs: Vec<f32> = lines.iter().flat_map(|l| [l.x0, l.x1]).collect();
    xs.sort_by(|a, b| a.total_cmp(b));
    xs.dedup();
    let allowed = (lines.len() * TOLERANCE_PCT / 100).max(1);
    let mut out = Vec::new();
    let mut run: Option<(f32, f32)> = None;
    let mut seen_text = false; // a busy segment lies left of the run
    for w in xs.windows(2) {
        let (a, b) = (w[0], w[1]);
        let cov = lines.iter().filter(|l| l.x0 <= a && l.x1 >= b).count();
        if cov <= allowed {
            run = Some(match run {
                Some((s, _)) => (s, b),
                None => (a, b),
            });
        } else {
            if let Some((s, e)) = run.take() {
                if seen_text && e - s >= GUTTER_MIN * page_w {
                    out.push((s, e));
                }
            }
            seen_text = true;
        }
    }
    out
}

#[cfg(test)]
#[path = "order_tests.rs"]
mod tests;
