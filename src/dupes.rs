//! The duplicate page finder, pure part (`design.md` I15, spike `research.md` s96): a small ink picture of a page, and a
//! test whether two pages look the same. A re-scan of one sheet is shifted a little, so the test looks for the best
//! shift first and lets ink match within one pixel. No rendering and no threads here (`dupescan.rs`).

/// Size of the picture: a page is fitted inside this box and padded with white.
pub const W: usize = 192;
pub const H: usize = 256;
/// Largest shift tried, in pixels of the picture (about 2 % of a page).
const SEARCH: i32 = 4;
/// Two pages are the same when less than this share of the ink of the less matching page is uncovered.
const SAME: f32 = 0.04;
/// Ink above this counts as a mark (0.3 of 255).
const ON: u8 = 77;
/// A page with a smaller share of marks is empty and is not compared (the blank page finder is for those).
const EMPTY: f32 = 0.0012;
/// Pages whose total ink differs by more than this factor are not the same.
const INK_RATIO: f32 = 1.25;
/// Row and column ink profiles must be this close (share of all ink) at the best shift.
const PROFILE_MAX: f32 = 0.35;
/// Pages whose sides differ by more than this share are not the same.
const ASPECT: f32 = 0.03;

/// The ink picture of one page.
pub struct Print {
    aspect: f32,
    ink: Vec<u8>,
    /// `ink` with every mark grown by one pixel (3 x 3 maximum).
    dil: Vec<u8>,
    /// Number of marks (`ink` above `ON`).
    on: u32,
    sum: u64,
    rows: Vec<u32>,
    cols: Vec<u32>,
}

impl Print {
    /// From grey pixels `W x H` (page fitted, white padding) of a page `aspect` = width / height. `None` for wrong data,
    /// a bad aspect and an empty page.
    pub fn from_grey(grey: &[u8], aspect: f32) -> Option<Print> {
        if grey.len() != W * H || !(aspect.is_finite() && aspect > 0.0) {
            return None;
        }
        let ink: Vec<u8> = grey.iter().map(|&g| (u32::from(235_u8.saturating_sub(g)).min(120) * 255 / 120) as u8).collect();
        let on = ink.iter().filter(|&&v| v > ON).count() as u32;
        if (on as f32) < EMPTY * (W * H) as f32 {
            return None;
        }
        let mut rows = vec![0_u32; H];
        let mut cols = vec![0_u32; W];
        let mut sum = 0_u64;
        for y in 0..H {
            for x in 0..W {
                let v = u32::from(ink[y * W + x]);
                rows[y] += v;
                cols[x] += v;
                sum += u64::from(v);
            }
        }
        Some(Print { aspect, dil: dilate(&ink), ink, on, sum, rows, cols })
    }

    /// The pages look the same.
    pub fn same(&self, other: &Print) -> bool {
        if (self.aspect - other.aspect).abs() > ASPECT * self.aspect {
            return false;
        }
        let (a, b) = (self.sum as f32, other.sum as f32);
        if a > INK_RATIO * b || b > INK_RATIO * a {
            return false;
        }
        let (dx, dy, profile) = best_shift(self, other);
        if profile > PROFILE_MAX {
            return false;
        }
        fits(self, other, dx, dy)
    }
}

fn dilate(ink: &[u8]) -> Vec<u8> {
    let mut wide = vec![0_u8; W * H];
    for y in 0..H {
        for x in 0..W {
            let lo = x.saturating_sub(1);
            let hi = (x + 1).min(W - 1);
            wide[y * W + x] = ink[y * W + lo..=y * W + hi].iter().copied().max().unwrap_or(0);
        }
    }
    let mut out = vec![0_u8; W * H];
    for y in 0..H {
        let (lo, hi) = (y.saturating_sub(1), (y + 1).min(H - 1));
        for x in 0..W {
            out[y * W + x] = (lo..=hi).map(|yy| wide[yy * W + x]).max().unwrap_or(0);
        }
    }
    out
}

/// Sum of absolute differences of `a[i]` and `b[i - d]` where both exist.
fn sad(a: &[u32], b: &[u32], d: i32) -> u64 {
    let mut s = 0_u64;
    for (i, &av) in a.iter().enumerate() {
        let j = i as i32 - d;
        if j >= 0 && (j as usize) < b.len() {
            s += u64::from(av.abs_diff(b[j as usize]));
        } else {
            s += u64::from(av);
        }
    }
    s
}

/// The shift `(dx, dy)` of `b` (b moved right / down) that fits `a` best by the row and column ink profiles, and how far the
/// profiles still are apart there (share of all ink, 0 = equal).
fn best_shift(a: &Print, b: &Print) -> (i32, i32, f32) {
    let pick = |pa: &[u32], pb: &[u32]| (-SEARCH..=SEARCH).map(|d| (sad(pa, pb, d), d)).min().unwrap_or((0, 0));
    let (sc, dx) = pick(&a.cols, &b.cols);
    let (sr, dy) = pick(&a.rows, &b.rows);
    let all = ((a.sum + b.sum) as f32 * 2.0).max(1.0);
    (dx, dy, (sc + sr) as f32 / all)
}

/// `b` moved by `(dx, dy)` covers the marks of `a` and the other way round, tried at that shift and the 8 around it (the
/// profile gives only about the place): at one of the shifts both pages leave less than `SAME` of their marks uncovered.
fn fits(a: &Print, b: &Print, dx: i32, dy: i32) -> bool {
    for sy in dy - 1..=dy + 1 {
        for sx in dx - 1..=dx + 1 {
            if few(uncovered(&a.ink, &b.dil, sx, sy, cap(a.on)), a.on) && few(uncovered(&b.ink, &a.dil, -sx, -sy, cap(b.on)), b.on) {
                return true;
            }
        }
    }
    false
}

/// Count of uncovered marks above which a page of `on` marks is surely not covered (`few` is then false).
fn cap(on: u32) -> u32 {
    (SAME * on as f32).ceil() as u32
}

/// `n` uncovered marks of `on` are less than `SAME` of them.
fn few(n: u32, on: u32) -> bool {
    (n as f32 / on.max(1) as f32) < SAME
}

/// Marks of `a` that `other` (grown, moved by `(dx, dy)`) does not cover: `a(x, y)` against `other(x - dx, y - dy)`. Stops
/// counting at once when the count is above `cap` (the page is not covered, the exact number does not matter).
fn uncovered(a: &[u8], other: &[u8], dx: i32, dy: i32, cap: u32) -> u32 {
    let mut n = 0_u32;
    for y in 0..H as i32 {
        for x in 0..W as i32 {
            let av = a[y as usize * W + x as usize];
            if av <= ON {
                continue;
            }
            let (ox, oy) = (x - dx, y - dy);
            let ov = if ox >= 0 && oy >= 0 && (ox as usize) < W && (oy as usize) < H { other[oy as usize * W + ox as usize] } else { 0 };
            if av.saturating_sub(ov) > ON {
                n += 1;
                if n > cap {
                    return n;
                }
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of dark bars like text lines, from a seed; `sx`, `sy` move it.
    fn page(seed: u32, sx: i32, sy: i32) -> Vec<u8> {
        let mut g = vec![255_u8; W * H];
        let mut s = seed.wrapping_mul(2_654_435_761).wrapping_add(12345);
        let mut next = move || {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 8) as usize
        };
        let mut y = 20;
        while y < H - 20 {
            let mut x = 16;
            while x < W - 16 {
                let w = 4 + next() % 18;
                if next() % 4 != 0 {
                    for yy in y..y + 2 {
                        for xx in x..(x + w).min(W - 16) {
                            let (px, py) = (xx as i32 + sx, yy as i32 + sy);
                            if px >= 0 && py >= 0 && (px as usize) < W && (py as usize) < H {
                                g[py as usize * W + px as usize] = 30;
                            }
                        }
                    }
                }
                x += w + 3;
            }
            y += 6;
        }
        g
    }

    fn p(seed: u32, sx: i32, sy: i32) -> Print {
        Print::from_grey(&page(seed, sx, sy), 0.7).expect("print")
    }

    #[test]
    fn same_page_is_same() {
        assert!(p(1, 0, 0).same(&p(1, 0, 0)));
    }

    #[test]
    fn shifted_page_is_same() {
        for (sx, sy) in [(1, 0), (3, -2), (-4, 4), (0, 3)] {
            assert!(p(1, 0, 0).same(&p(1, sx, sy)), "shift {sx} {sy}");
            assert!(p(1, sx, sy).same(&p(1, 0, 0)), "back {sx} {sy}");
        }
    }

    #[test]
    fn other_page_is_not_same() {
        assert!(!p(1, 0, 0).same(&p(2, 0, 0)));
        assert!(!p(1, 0, 0).same(&p(3, 2, 1)));
    }

    #[test]
    fn far_shift_is_not_same() {
        assert!(!p(1, 0, 0).same(&p(1, 30, 30)));
    }

    #[test]
    fn other_shape_is_not_same() {
        let a = p(1, 0, 0);
        let b = Print::from_grey(&page(1, 0, 0), 1.2).expect("print");
        assert!(!a.same(&b));
    }

    #[test]
    fn empty_and_bad_data_give_none() {
        assert!(Print::from_grey(&vec![255; W * H], 0.7).is_none());
        assert!(Print::from_grey(&[1, 2, 3], 0.7).is_none());
        assert!(Print::from_grey(&page(1, 0, 0), f32::NAN).is_none());
        assert!(Print::from_grey(&page(1, 0, 0), 0.0).is_none());
    }
}
