//! Paper round a box (E6c, design.md "E6c plan"): the old pixels of a scanned line are replaced by a smooth fill made from
//! the paper just outside the box, so a shaded scan shows no flat patch. Pure, unit tests.

use super::apply::{Mat, Redact};
use super::redimg::for_cells_under;

/// Width in pixels of the strip sampled on each side of a box.
pub const RING: usize = 3;

/// The paper colour on the four sides of a box (left, right, top, bottom; `None` = that strip lies off the picture) and
/// the box in pixels (`x1`, `y1` exclusive).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Paper {
    side: [Option<[u8; 3]>; 4],
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

const LEFT: usize = 0;
const RIGHT: usize = 1;
const TOP: usize = 2;
const BOTTOM: usize = 3;

/// Per channel median of the pixels `(x, y)` of the rectangle `xs` x `ys` (empty = `None`).
fn median(rgb: &[u8], w: usize, xs: std::ops::Range<usize>, ys: std::ops::Range<usize>) -> Option<[u8; 3]> {
    let mut ch: [Vec<u8>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for y in ys {
        for x in xs.clone() {
            let i = (y * w + x) * 3;
            for (c, v) in ch.iter_mut().enumerate() {
                v.push(rgb[i + c]);
            }
        }
    }
    if ch[0].is_empty() {
        return None;
    }
    let mut out = [0u8; 3];
    for (o, v) in out.iter_mut().zip(ch.iter_mut()) {
        v.sort_unstable();
        *o = v[v.len() / 2];
    }
    Some(out)
}

impl Paper {
    /// Samples the paper round the pixel box `x0..x1` x `y0..y1` of `rgb` (`w` x `h`, 3 bytes a pixel). Each strip is `ring`
    /// px wide and lies just outside one side of the box, clipped to the picture. `None` = no strip has a pixel, the box is
    /// empty, or the buffer is too short.
    pub fn sample(rgb: &[u8], w: usize, h: usize, (x0, y0, x1, y1): (usize, usize, usize, usize), ring: usize) -> Option<Paper> {
        if w == 0 || h == 0 || ring == 0 || x0 >= x1 || y0 >= y1 || x1 > w || y1 > h || rgb.len() < w.checked_mul(h)?.checked_mul(3)? {
            return None;
        }
        let mut side = [None; 4];
        side[LEFT] = median(rgb, w, x0.saturating_sub(ring)..x0, y0..y1);
        side[RIGHT] = median(rgb, w, x1..(x1 + ring).min(w), y0..y1);
        side[TOP] = median(rgb, w, x0..x1, y0.saturating_sub(ring)..y0);
        side[BOTTOM] = median(rgb, w, x0..x1, y1..(y1 + ring).min(h));
        side.iter().any(Option::is_some).then_some(Paper { side, x0, y0, x1, y1 })
    }

    /// The fill for pixel `(x, y)` (inside the box): the mean of the left to right blend and the top to bottom blend, each
    /// from the sides that exist (one side = flat).
    pub fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let fx = ((x.saturating_sub(self.x0)) as f64 + 0.5) / (self.x1 - self.x0) as f64;
        let fy = ((y.saturating_sub(self.y0)) as f64 + 0.5) / (self.y1 - self.y0) as f64;
        let (fx, fy) = (fx.clamp(0.0, 1.0), fy.clamp(0.0, 1.0));
        let blend = |a: Option<[u8; 3]>, b: Option<[u8; 3]>, t: f64| -> Option<[f64; 3]> {
            match (a, b) {
                (Some(a), Some(b)) => Some([0, 1, 2].map(|c| f64::from(a[c]) * (1.0 - t) + f64::from(b[c]) * t)),
                (Some(a), None) | (None, Some(a)) => Some(a.map(f64::from)),
                (None, None) => None,
            }
        };
        let parts = [blend(self.side[LEFT], self.side[RIGHT], fx), blend(self.side[TOP], self.side[BOTTOM], fy)];
        let got: Vec<[f64; 3]> = parts.into_iter().flatten().collect();
        let n = got.len().max(1) as f64;
        [0, 1, 2].map(|c| (got.iter().map(|g| g[c]).sum::<f64>() / n).round().clamp(0.0, 255.0) as u8)
    }
}

/// The mean colour of the paper (for the live view of the tool).
impl Paper {
    #[allow(dead_code)] // the tool's live fill, E6c-3
    pub fn mean(&self) -> [u8; 3] {
        self.at((self.x0 + self.x1) / 2, (self.y0 + self.y1) / 2)
    }
}

/// Replaces every pixel of `rgb` (`w` x `h`, first row = top) whose square meets an `erase` box by the paper round that
/// box, sampled from the pixels as they were. `dev` = unit square of the picture to device space. Returns the number of
/// pixels replaced. `Err` = a box on the picture has no paper round it.
pub fn paint_paper(rgb: &mut [u8], w: usize, h: usize, dev: &Mat, erase: &[Redact]) -> Result<usize, String> {
    if w == 0 || h == 0 || rgb.len() != w.checked_mul(h).and_then(|n| n.checked_mul(3)).ok_or("The picture is too big.")? {
        return Err("The picture has a size that does not match its data.".to_owned());
    }
    if !dev.iter().all(|v| v.is_finite()) {
        return Err("The picture has no usable place on the page.".to_owned());
    }
    // 1: the paper of every box, from the untouched pixels
    let mut papers: Vec<(Redact, Paper)> = Vec::new();
    for r in erase {
        let mut b = (usize::MAX, usize::MAX, 0usize, 0usize);
        let mut any = false;
        for_cells_under(w, h, dev, std::slice::from_ref(r), |k| {
            let (x, y) = (k % w, k / w);
            b = (b.0.min(x), b.1.min(y), b.2.max(x + 1), b.3.max(y + 1));
            any = true;
        });
        if !any {
            continue;
        }
        let paper = Paper::sample(rgb, w, h, b, RING).ok_or("There is no paper round a line on the picture to fill it from.")?;
        papers.push((*r, paper));
    }
    // 2: the fill
    let mut n = 0;
    for (r, paper) in &papers {
        for_cells_under(w, h, dev, std::slice::from_ref(r), |k| {
            let c = paper.at(k % w, k / w);
            rgb[k * 3..k * 3 + 3].copy_from_slice(&c);
            n += 1;
        });
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Picture drawn at device (0, 0) with one pixel = one point, y down.
    fn dev(w: usize, h: usize) -> Mat {
        [w as f64, 0.0, 0.0, -(h as f64), 0.0, h as f64]
    }

    fn img(w: usize, h: usize, f: impl Fn(usize, usize) -> [u8; 3]) -> Vec<u8> {
        (0..w * h).flat_map(|k| f(k % w, k / w)).collect()
    }

    fn px(rgb: &[u8], w: usize, x: usize, y: usize) -> [u8; 3] {
        let i = (y * w + x) * 3;
        [rgb[i], rgb[i + 1], rgb[i + 2]]
    }

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Redact {
        Redact { at: (x, y), w, h }
    }

    #[test]
    fn flat_paper_is_kept_flat_and_ink_goes() {
        let (w, h) = (40, 20);
        let mut a = img(w, h, |x, y| if (10..30).contains(&x) && (8..12).contains(&y) { [0, 0, 0] } else { [240, 230, 220] });
        let n = paint_paper(&mut a, w, h, &dev(w, h), &[rect(10.0, 8.0, 20.0, 4.0)]).unwrap();
        assert_eq!(n, 80);
        assert_eq!(px(&a, w, 20, 10), [240, 230, 220]);
        assert!(a.chunks(3).all(|p| p == [240, 230, 220]));
    }

    #[test]
    fn horizontal_shade_runs_left_to_right() {
        let (w, h) = (100, 20);
        let shade = |x: usize| (200 - x) as u8; // 200 at the left edge, 101 at the right
        let mut a = img(w, h, |x, y| if (20..80).contains(&x) && (8..12).contains(&y) { [0, 0, 0] } else { [shade(x); 3] });
        paint_paper(&mut a, w, h, &dev(w, h), &[rect(20.0, 8.0, 60.0, 4.0)]).unwrap();
        // left strip median 200 - 18 = 182, right strip median 200 - 81 = 119, top / bottom strips flat per column average
        let left = px(&a, w, 20, 10)[0];
        let right = px(&a, w, 79, 10)[0];
        assert!(left > right, "{left} {right}");
        assert!(left > 150 && right < 170, "{left} {right}");
        assert!(a.chunks(3).all(|p| p[0] > 60));
    }

    #[test]
    fn vertical_shade_runs_top_to_bottom() {
        let (w, h) = (40, 100);
        let mut a = img(w, h, |x, y| if (10..30).contains(&x) && (40..60).contains(&y) { [0, 0, 0] } else { [(250 - y) as u8; 3] });
        paint_paper(&mut a, w, h, &dev(w, h), &[rect(10.0, 40.0, 20.0, 20.0)]).unwrap();
        assert!(px(&a, w, 20, 41)[0] > px(&a, w, 20, 58)[0]);
    }

    #[test]
    fn pixels_outside_the_box_stay() {
        let (w, h) = (30, 30);
        let src = img(w, h, |x, y| [(x * 8) as u8, (y * 8) as u8, 77]);
        let mut a = src.clone();
        paint_paper(&mut a, w, h, &dev(w, h), &[rect(10.0, 10.0, 10.0, 5.0)]).unwrap();
        for y in 0..h {
            for x in 0..w {
                if !(10..20).contains(&x) || !(10..15).contains(&y) {
                    assert_eq!(px(&a, w, x, y), px(&src, w, x, y), "{x} {y}");
                }
            }
        }
    }

    #[test]
    fn box_at_the_top_edge_uses_the_sides_it_has() {
        let (w, h) = (40, 20);
        let mut a = img(w, h, |x, y| if (10..30).contains(&x) && y < 4 { [0, 0, 0] } else { [100, 110, 120] });
        paint_paper(&mut a, w, h, &dev(w, h), &[rect(10.0, 0.0, 20.0, 4.0)]).unwrap();
        assert_eq!(px(&a, w, 20, 1), [100, 110, 120]);
    }

    #[test]
    fn box_that_fills_the_picture_is_refused() {
        let (w, h) = (10, 10);
        let mut a = img(w, h, |_, _| [5, 5, 5]);
        assert!(paint_paper(&mut a, w, h, &dev(w, h), &[rect(0.0, 0.0, 10.0, 10.0)]).is_err());
    }

    #[test]
    fn box_off_the_picture_paints_nothing() {
        let (w, h) = (10, 10);
        let mut a = img(w, h, |_, _| [5, 5, 5]);
        assert_eq!(paint_paper(&mut a, w, h, &dev(w, h), &[rect(50.0, 50.0, 5.0, 5.0)]), Ok(0));
    }

    #[test]
    fn bad_input_is_refused() {
        let mut a = vec![0u8; 11];
        assert!(paint_paper(&mut a, 2, 2, &dev(2, 2), &[]).is_err());
        let mut b = vec![0u8; 12];
        assert!(paint_paper(&mut b, 2, 2, &[f64::NAN; 6], &[]).is_err());
        assert!(Paper::sample(&[], 0, 0, (0, 0, 1, 1), 3).is_none());
    }

    #[test]
    fn speck_in_the_strip_does_not_win() {
        let (w, h) = (40, 20);
        let mut a = img(w, h, |_, _| [200, 200, 200]);
        for y in 8..12 {
            a[(y * w + 9) * 3..(y * w + 9) * 3 + 3].copy_from_slice(&[0, 0, 0]);
        }
        let p = Paper::sample(&a, w, h, (10, 8, 30, 12), 3).unwrap();
        assert_eq!(p.at(15, 9), [200, 200, 200]);
        assert_eq!(p.mean(), [200, 200, 200]);
    }
}
