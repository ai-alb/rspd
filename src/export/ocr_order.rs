//! Reading order for text lines: rows top to bottom, text columns left to right.
//! Pure geometry, no dependencies. Tuned on real PP-v6 boxes of test pages p4 (invoice table) and p5 (two columns).
//! 1. Gutters: x-runs inside the text area where at most 15 % of the lines reach (title lines may cross).
//! 2. A line that covers half of a gutter is a spanning line (title, heading): it splits the page into bands.
//! 3. Short cells beside a wide cell with the same row tops (table) are rows, not columns.
//! 3b. Gutters count only if every column has >= 3 lines and median line width / height >= 8 (text, not table cells).
//! 4. A blank band across the whole page taller than 1.2 median lines also splits bands (a heading the detector missed).
//! 5. Band with columns: column by column, top to bottom. Else: rows (lines sharing a y-range) top to bottom, left to right.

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

const GUTTER_MIN: f32 = 0.01; // gutter width, share of page width
const TOLERANCE_MAX: usize = 3; // lines allowed to cross a gutter (also at most 15 % of all lines)
const TOLERANCE_PCT: usize = 15;
const SPAN_SHARE: f32 = 0.9; // share of a gutter a line must cover to be spanning
const MIN_COL_LINES: usize = 3;
const MIN_ASPECT: f32 = 7.0; // median width / height of a text column line
const HGAP: f32 = 1.2; // blank band across the whole page, in median line heights, splits bands
const ALIGN_NARROW: f32 = 0.5; // short-cell column: median line width below this share of its neighbour's
const ALIGN_TOP: f32 = 0.3; // line tops this close (share of line height) = same row
const ROW_OVERLAP: f32 = 0.5; // share of the smaller height two lines share to be one row

/// Indices of `lines` in reading order. `page_w` = page width in the same unit as the boxes.
pub fn reading_order(lines: &[Line], page_w: f32) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..lines.len()).collect();
    idx.sort_by(|&a, &b| lines[a].cy().total_cmp(&lines[b].cy()));
    let gutters = text_gutters(lines, &idx, page_w);
    let mut out = Vec::with_capacity(lines.len());
    let mut band: Vec<usize> = Vec::new();
    let mut hs: Vec<f32> = lines.iter().map(|l| l.h()).collect();
    hs.sort_by(|a, b| a.total_cmp(b));
    let gap = HGAP * hs.get(hs.len() / 2).copied().unwrap_or(0.0);
    let mut bottom = f32::MIN; // lowest edge so far
    for &i in &idx {
        if !band.is_empty() && lines[i].y0 - bottom > gap {
            flush_band(lines, &mut band, &gutters, &mut out);
        }
        bottom = bottom.max(lines[i].y1);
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
    // narrow columns side by side are one block (table, sidebar cells): drop the gutters between them
    let st = column_stats(lines, by_y, &g);
    let kept: Vec<(f32, f32)> = g
        .iter()
        .enumerate()
        .filter(|&(k, _)| !(st[k].1 < MIN_ASPECT && st[k + 1].1 < MIN_ASPECT))
        .map(|(_, &x)| x)
        .collect();
    // short cells beside a wide cell, same row tops (row numbers, amounts of a table): rows, not columns
    let kept = drop_row_aligned(lines, by_y, kept);
    if kept.is_empty() {
        return kept;
    }
    let st = column_stats(lines, by_y, &kept);
    if st.iter().any(|&(n, _)| n < MIN_COL_LINES) || st.iter().all(|&(_, a)| a < MIN_ASPECT) {
        return Vec::new();
    }
    kept
}

/// Drops a gutter when the column on one side holds much shorter lines (median width < `ALIGN_NARROW` of the other side)
/// and every one of its lines starts at the top of a line of the other column: table cells, not text columns.
fn drop_row_aligned(lines: &[Line], by_y: &[usize], g: Vec<(f32, f32)>) -> Vec<(f32, f32)> {
    if g.is_empty() {
        return g;
    }
    let mut cols: Vec<Vec<usize>> = vec![Vec::new(); g.len() + 1];
    for &i in by_y {
        if !is_spanning(&lines[i], &g) {
            cols[column_of(&lines[i], &g)].push(i);
        }
    }
    let med_w = |c: &[usize]| -> f32 {
        let mut w: Vec<f32> = c.iter().map(|&i| lines[i].x1 - lines[i].x0).collect();
        w.sort_by(|a, b| a.total_cmp(b));
        w.get(w.len() / 2).copied().unwrap_or(0.0)
    };
    let aligned = |small: &[usize], big: &[usize]| -> bool {
        !small.is_empty()
            && small.iter().all(|&s| big.iter().any(|&b| (lines[s].y0 - lines[b].y0).abs() <= ALIGN_TOP * lines[s].h()))
    };
    g.iter()
        .enumerate()
        .filter(|&(k, _)| {
            let (a, b) = (&cols[k], &cols[k + 1]);
            let (wa, wb) = (med_w(a), med_w(b));
            let table = if wa < wb {
                wa < ALIGN_NARROW * wb && aligned(a, b)
            } else {
                wb < ALIGN_NARROW * wa && aligned(b, a)
            };
            !table
        })
        .map(|(_, &x)| x)
        .collect()
}

/// Per column: number of lines (spanning lines excluded) and median width / height.
fn column_stats(lines: &[Line], by_y: &[usize], g: &[(f32, f32)]) -> Vec<(usize, f32)> {
    let mut cols: Vec<Vec<f32>> = vec![Vec::new(); g.len() + 1];
    for &i in by_y {
        if !is_spanning(&lines[i], g) {
            cols[column_of(&lines[i], g)].push((lines[i].x1 - lines[i].x0) / lines[i].h());
        }
    }
    cols.into_iter()
        .map(|mut a| {
            a.sort_by(|x, y| x.total_cmp(y));
            (a.len(), a.get(a.len() / 2).copied().unwrap_or(0.0))
        })
        .collect()
}

/// x-runs inside the text area where few lines reach and that have lines on both sides.
fn find_gutters(lines: &[Line], page_w: f32) -> Vec<(f32, f32)> {
    let mut xs: Vec<f32> = lines.iter().flat_map(|l| [l.x0, l.x1]).collect();
    xs.sort_by(|a, b| a.total_cmp(b));
    xs.dedup();
    let allowed = (lines.len() * TOLERANCE_PCT / 100).clamp(1, TOLERANCE_MAX);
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
#[path = "ocr_order_tests.rs"]
mod tests;
