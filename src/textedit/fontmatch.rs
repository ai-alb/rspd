//! Pure part of the local font match (v9.56): black and white masks of a word, how alike two are.

/// Height at which two masks are compared.
const ROWS: usize = 48;
/// Widest comparison (a very long line).
const COLS: usize = 2400;

/// Ink (true) on paper, cut to the ink: every side touches an inked pixel.
pub struct Mask {
    w: usize,
    h: usize,
    ink: Vec<bool>,
}

impl Mask {
    fn cut(w: usize, h: usize, ink: &[bool]) -> Option<Self> {
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        for (i, _) in ink.iter().enumerate().filter(|p| *p.1) {
            let (x, y) = (i % w, i / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        }
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let out = (y0..y1).flat_map(|y| ink[y * w + x0..y * w + x1].iter().copied()).collect();
        Some(Self { w: x1 - x0, h: y1 - y0, ink: out })
    }

    /// From grey pixels. The threshold is Otsu's; the rarer side is the ink, so light text on dark works too.
    pub fn from_gray(w: usize, h: usize, luma: &[u8]) -> Option<Self> {
        if w == 0 || h == 0 || luma.len() != w * h {
            return None;
        }
        let mut hist = [0u32; 256];
        for &v in luma {
            hist[usize::from(v)] += 1;
        }
        let total = luma.len() as f64;
        let sum: f64 = hist.iter().enumerate().map(|(v, &n)| v as f64 * f64::from(n)).sum();
        let (mut below, mut below_sum, mut best, mut at) = (0.0, 0.0, 0.0, None);
        for (v, &n) in hist.iter().enumerate() {
            below += f64::from(n);
            below_sum += v as f64 * f64::from(n);
            if below <= 0.0 || below >= total {
                continue;
            }
            let gap = below_sum / below - (sum - below_sum) / (total - below);
            let spread = below * (total - below) * gap * gap;
            if spread > best {
                (best, at) = (spread, Some(v));
            }
        }
        // one flat colour: no words
        let at = at?;
        let dark = luma.iter().filter(|&&v| usize::from(v) <= at).count();
        let ink_is_dark = dark * 2 <= luma.len();
        let ink: Vec<bool> = luma.iter().map(|&v| (usize::from(v) <= at) == ink_is_dark).collect();
        Self::cut(w, h, &ink)
    }

    /// Fills closed polygons (nonzero winding, as TrueType and CFF outlines), y down.
    pub fn fill(contours: &[Vec<(f32, f32)>]) -> Option<Self> {
        let points = || contours.iter().flatten();
        let x0 = points().map(|p| p.0).fold(f32::INFINITY, f32::min);
        let y0 = points().map(|p| p.1).fold(f32::INFINITY, f32::min);
        let x1 = points().map(|p| p.0).fold(f32::NEG_INFINITY, f32::max);
        let y1 = points().map(|p| p.1).fold(f32::NEG_INFINITY, f32::max);
        let (fw, fh) = ((x1 - x0).ceil(), (y1 - y0).ceil());
        if !(fw >= 1.0 && fh >= 1.0 && fw <= 30_000.0 && fh <= 1_000.0) {
            return None;
        }
        let (w, h) = (fw as usize, fh as usize);
        let mut ink = vec![false; w * h];
        let mut cross: Vec<(f32, i32)> = Vec::new();
        for row in 0..h {
            let y = y0 + row as f32 + 0.5;
            cross.clear();
            for c in contours {
                for (i, &a) in c.iter().enumerate() {
                    let b = c[(i + 1) % c.len()];
                    if (a.1 <= y) != (b.1 <= y) {
                        let x = a.0 + (y - a.1) / (b.1 - a.1) * (b.0 - a.0);
                        cross.push((x - x0, if b.1 > a.1 { 1 } else { -1 }));
                    }
                }
            }
            cross.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut wind = 0;
            for pair in cross.windows(2) {
                wind += pair[0].1;
                if wind != 0 {
                    let from = (pair[0].0 - 0.5).ceil().max(0.0) as usize;
                    let to = ((pair[1].0 - 0.5).ceil().max(0.0) as usize).min(w);
                    for x in from..to {
                        ink[row * w + x] = true;
                    }
                }
            }
        }
        Self::cut(w, h, &ink)
    }

    /// Ink share (0 to 1) of each cell of a `cols` x `ROWS` grid laid over the mask.
    fn grid(&self, cols: usize) -> Vec<f32> {
        // 4 x 4 samples per cell
        let at = |i: usize, n: usize, len: usize| ((i * 2 + 1) * len / (n * 8)).min(len - 1);
        let mut out = Vec::with_capacity(cols * ROWS);
        for r in 0..ROWS {
            for c in 0..cols {
                let mut n = 0u8;
                for sy in 0..4 {
                    let y = at(r * 4 + sy, ROWS, self.h);
                    for sx in 0..4 {
                        n += u8::from(self.ink[y * self.w + at(c * 4 + sx, cols, self.w)]);
                    }
                }
                out.push(f32::from(n) / 16.0);
            }
        }
        out
    }
}

/// The word looked for, ready to be compared with many fonts.
pub struct Target {
    cols: usize,
    aspect: f32,
    grid: Vec<f32>,
}

impl Target {
    pub fn new(m: &Mask) -> Self {
        let aspect = m.w as f32 / m.h as f32;
        let cols = ((aspect * ROWS as f32).round() as usize).clamp(1, COLS);
        Self { cols, aspect, grid: m.grid(cols) }
    }

    /// 1 = the same picture. Overlap of the two, both stretched to one size, times how close their shapes of box are.
    pub fn score(&self, m: &Mask) -> f32 {
        let other = m.grid(self.cols);
        let (both, any) = self.grid.iter().zip(&other).fold((0.0, 0.0), |s, (a, b)| (s.0 + a.min(*b), s.1 + a.max(*b)));
        if any <= 0.0 {
            return 0.0;
        }
        let aspect = m.w as f32 / m.h as f32;
        both / any * aspect.min(self.aspect) / aspect.max(self.aspect)
    }
}

#[cfg(test)]
mod tests {
    use super::{Mask, Target};

    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<(f32, f32)> {
        vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
    }

    #[test]
    fn hole_stays_open_and_cut_is_tight() {
        let mut hole = rect(30.0, 30.0, 70.0, 70.0);
        hole.reverse();
        let m = Mask::fill(&[rect(10.0, 10.0, 90.0, 90.0), hole]).unwrap();
        assert_eq!((m.w, m.h), (80, 80));
        assert!(!m.ink[40 * 80 + 40]);
        assert!(m.ink[5 * 80 + 5]);
    }

    #[test]
    fn same_shape_scores_higher_than_other() {
        let ell = |t: f32| Mask::fill(&[rect(0.0, 0.0, t, 100.0), rect(t, 100.0 - t, 60.0, 100.0)]).unwrap();
        let target = Target::new(&ell(12.0));
        assert!(target.score(&ell(12.0)) > 0.99);
        assert!(target.score(&ell(12.0)) > target.score(&ell(28.0)));
    }

    #[test]
    fn light_on_dark_is_the_same_word() {
        let dark: Vec<u8> = (0..100).map(|i| if i % 10 == 3 { 0 } else { 255 }).collect();
        let light: Vec<u8> = dark.iter().map(|v| 255 - v).collect();
        let (a, b) = (Mask::from_gray(10, 10, &dark).unwrap(), Mask::from_gray(10, 10, &light).unwrap());
        assert_eq!((a.w, a.h, a.ink), (b.w, b.h, b.ink));
        assert!(Mask::from_gray(10, 10, &[200; 100]).is_none());
    }
}
