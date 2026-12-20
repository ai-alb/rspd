//! Reading order for text lines: columns left to right, each column top to bottom.
//! Pure geometry, no dependencies. Lean method (hypothesis until tuned on real boxes):
//! 1. A line wider than 60 % of the page is full width: it splits the page into bands.
//! 2. In a band, x-intervals of the other lines are merged; a gap between merged intervals is a column gutter.
//! 3. Fewer than 3 lines in a column: not a column, band stays one column (plain top to bottom).
//! 4. Output per band: column 0 top to bottom, column 1 top to bottom, ...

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
    fn w(&self) -> f32 {
        self.x1 - self.x0
    }
}

const WIDE: f32 = 0.60;
const MIN_COL_LINES: usize = 3;

/// Indices of `lines` in reading order. `page_w` = page width in the same unit as the boxes.
pub fn reading_order(lines: &[Line], page_w: f32) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..lines.len()).collect();
    idx.sort_by(|&a, &b| lines[a].cy().total_cmp(&lines[b].cy()));
    let mut out = Vec::with_capacity(lines.len());
    let mut band: Vec<usize> = Vec::new();
    for &i in &idx {
        if lines[i].w() > WIDE * page_w {
            flush_band(lines, &mut band, &mut out);
            out.push(i);
        } else {
            band.push(i);
        }
    }
    flush_band(lines, &mut band, &mut out);
    out
}

/// `band` is sorted by y already.
fn flush_band(lines: &[Line], band: &mut Vec<usize>, out: &mut Vec<usize>) {
    if band.is_empty() {
        return;
    }
    let cols = columns(lines, band);
    if cols.len() < 2 {
        out.append(band);
        return;
    }
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); cols.len()];
    for &i in band.iter() {
        let cx = lines[i].cx();
        let mut best = 0usize;
        let mut best_d = f32::MAX;
        for (k, &(a, b)) in cols.iter().enumerate() {
            let d = if cx < a { a - cx } else if cx > b { cx - b } else { 0.0 };
            if d < best_d {
                best_d = d;
                best = k;
            }
        }
        buckets[best].push(i);
    }
    for b in buckets {
        out.extend(b);
    }
    band.clear();
}

/// Column x-ranges of a band (merged x-intervals), only if every column has enough lines.
fn columns(lines: &[Line], band: &[usize]) -> Vec<(f32, f32)> {
    let mut iv: Vec<(f32, f32)> = band.iter().map(|&i| (lines[i].x0, lines[i].x1)).collect();
    iv.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f32, f32)> = Vec::new();
    for (a, b) in iv {
        match merged.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => merged.push((a, b)),
        }
    }
    if merged.len() < 2 {
        return merged;
    }
    for &(a, b) in &merged {
        let n = band
            .iter()
            .filter(|&&i| lines[i].cx() >= a && lines[i].cx() <= b)
            .count();
        if n < MIN_COL_LINES {
            return vec![(merged[0].0, merged[merged.len() - 1].1)];
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn l(x0: f32, y0: f32, x1: f32, y1: f32) -> Line {
        Line { x0, y0, x1, y1 }
    }

    #[test]
    fn single_column_is_top_to_bottom() {
        let v = vec![l(10., 50., 90., 60.), l(10., 10., 90., 20.), l(10., 30., 85., 40.)];
        assert_eq!(reading_order(&v, 100.), vec![1, 2, 0]);
    }

    #[test]
    fn two_columns_left_first() {
        // left col x 5..45, right col x 55..95, rows interleave by y like Paddle p5
        let v = vec![
            l(5., 10., 45., 20.),  // 0 L1
            l(55., 12., 95., 22.), // 1 R1
            l(5., 30., 45., 40.),  // 2 L2
            l(55., 32., 95., 42.), // 3 R2
            l(5., 50., 45., 60.),  // 4 L3
            l(55., 52., 95., 62.), // 5 R3
        ];
        assert_eq!(reading_order(&v, 100.), vec![0, 2, 4, 1, 3, 5]);
    }

    #[test]
    fn wide_title_then_columns() {
        let mut v = vec![l(5., 0., 80., 8.)]; // 0 wide title
        for k in 0..3 {
            v.push(l(5., 20. + 20. * k as f32, 45., 30. + 20. * k as f32)); // 1,3,5 left
            v.push(l(55., 21. + 20. * k as f32, 95., 31. + 20. * k as f32)); // 2,4,6 right
        }
        assert_eq!(reading_order(&v, 100.), vec![0, 1, 3, 5, 2, 4, 6]);
    }

    #[test]
    fn two_short_lines_are_not_columns() {
        let v = vec![l(5., 10., 40., 20.), l(55., 12., 90., 22.), l(5., 30., 40., 40.), l(55., 32., 90., 42.)];
        // only 2 lines per side: stays plain top to bottom
        assert_eq!(reading_order(&v, 100.), vec![0, 1, 2, 3]);
    }

    #[test]
    fn empty() {
        assert!(reading_order(&[], 100.).is_empty());
    }
}
