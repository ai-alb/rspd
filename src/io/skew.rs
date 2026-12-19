//! Skew of a scanned picture: find it, and turn the picture by it. Pure pixel code, no app types.
//!
//! Find = Leptonica's score: shear the ink map by a trial angle, count ink per row, the score is the sum of squared
//! differences of neighbouring row counts. Straight text lines give tall, thin row peaks, so the score is highest at the
//! right angle. A coarse sweep, then halving steps down to 0.01 degree. Angles are clockwise degrees: the angle that
//! straightens the picture is the angle to turn it by.

use image::{DynamicImage, RgbImage, RgbaImage};

/// Largest skew the finder looks for, degrees.
pub const MAX_AUTO: f32 = 5.0;
/// Largest angle a person can set, degrees.
pub const MAX_MANUAL: f32 = 15.0;
/// A found skew below this is called straight and not turned.
pub const MIN_TURN: f32 = 0.1;
/// Best score over worst score of the sweep must reach this, else the finder is not sure.
const MIN_CONFIDENCE: f64 = 3.0;
/// Pictures with a shorter side than this are not examined.
const MIN_SIDE: usize = 200;

/// What the finder says about a picture.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Skew {
    /// Turn the picture clockwise by this many degrees to straighten it.
    Turn(f32),
    /// Text lines are straight already (skew below `MIN_TURN`).
    Straight,
    /// No clear lines: blank, a photo, too small, too much skew, or no peak. Leave the picture alone.
    Unsure,
}

/// Looks for the skew of the text lines in `img`.
pub fn detect(img: &DynamicImage) -> Skew {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w.min(h) < MIN_SIDE {
        return Skew::Unsure;
    }
    let gray = img.to_luma8();
    let long = w.max(h);
    let k_sweep = ((long + 220) / 440).max(1);
    let k_fine = (k_sweep / 2).max(1);
    let Some(coarse) = Ink::new(gray.as_raw(), w, h, k_sweep) else {
        return Skew::Unsure;
    };
    // a page with almost no ink has no lines to find
    if coarse.count < coarse.w * coarse.h / 500 {
        return Skew::Unsure;
    }
    let steps: Vec<f32> = (-(MAX_AUTO as i32)..=(MAX_AUTO as i32)).map(|a| a as f32).collect();
    let scores: Vec<f64> = steps.iter().map(|&a| coarse.score(a)).collect();
    let (mut best, mut max) = (0, f64::MIN);
    let mut min = f64::MAX;
    for (i, &s) in scores.iter().enumerate() {
        if s > max {
            max = s;
            best = i;
        }
        min = min.min(s);
    }
    // the peak at the end of the sweep: the real skew is probably outside it
    if best == 0 || best + 1 == scores.len() || max <= 0.0 || max / min.max(1e-9) < MIN_CONFIDENCE {
        return Skew::Unsure;
    }
    let fine_own;
    let fine = if k_fine == k_sweep {
        &coarse
    } else {
        match Ink::new(gray.as_raw(), w, h, k_fine) {
            Some(ink) => {
                fine_own = ink;
                &fine_own
            }
            None => return Skew::Unsure,
        }
    };
    let (mut cur, mut cur_score) = (steps[best], fine.score(steps[best]));
    let mut delta = 0.5_f32;
    while delta >= 0.01 {
        for trial in [cur - delta, cur + delta] {
            let s = fine.score(trial);
            if s > cur_score {
                (cur, cur_score) = (trial, s);
            }
        }
        delta /= 2.0;
    }
    if cur.abs() < MIN_TURN {
        Skew::Straight
    } else {
        Skew::Turn(cur)
    }
}

/// The ink of a picture on a coarse grid: 1 where a block of `k` x `k` pixels is dark.
struct Ink {
    bits: Vec<u8>,
    w: usize,
    h: usize,
    count: usize,
}

impl Ink {
    /// `None` when the picture is too dark overall (a photo, not paper) or the grid would be under 16 pixels a side.
    fn new(gray: &[u8], full_w: usize, full_h: usize, k: usize) -> Option<Self> {
        let (w, h) = (full_w / k, full_h / k);
        if w < 16 || h < 16 {
            return None;
        }
        let area = (k * k) as u32;
        let mut mean = vec![0u8; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut sum = 0u32;
                for row in y * k..y * k + k {
                    let start = row * full_w + x * k;
                    sum += gray[start..start + k].iter().map(|&v| u32::from(v)).sum::<u32>();
                }
                mean[y * w + x] = (sum / area) as u8;
            }
        }
        // paper level = the 95th percentile of the block means; ink = a block darker than 3/4 of it
        let mut hist = [0usize; 256];
        for &v in &mean {
            hist[usize::from(v)] += 1;
        }
        let target = mean.len() * 95 / 100;
        let (mut seen, mut paper) = (0, 255usize);
        for (v, &n) in hist.iter().enumerate() {
            seen += n;
            if seen >= target {
                paper = v;
                break;
            }
        }
        if paper < 100 {
            return None;
        }
        let limit = (paper * 3 / 4) as u8;
        let bits: Vec<u8> = mean.iter().map(|&v| u8::from(v < limit)).collect();
        let count = bits.iter().filter(|&&b| b != 0).count();
        Some(Self { bits, w, h, count })
    }

    /// Sum of squared differences of neighbouring row counts after shearing by `angle` degrees.
    fn score(&self, angle: f32) -> f64 {
        let t = f64::from(angle).to_radians().tan();
        let shift: Vec<isize> = (0..self.w).map(|x| (x as f64 * t).round() as isize).collect();
        let lo = shift.iter().copied().min().unwrap_or(0);
        let hi = shift.iter().copied().max().unwrap_or(0);
        let rows = (self.h as isize + hi - lo) as usize;
        let mut count = vec![0u32; rows];
        for y in 0..self.h {
            let line = &self.bits[y * self.w..(y + 1) * self.w];
            for (x, &b) in line.iter().enumerate() {
                if b != 0 {
                    count[(y as isize + shift[x] - lo) as usize] += 1;
                }
            }
        }
        let skip = ((self.h / 10).min(self.w / 20) / 2).max(1);
        if rows <= 2 * skip + 2 {
            return 0.0;
        }
        count[skip..rows - skip]
            .windows(2)
            .map(|pair| {
                let d = f64::from(pair[1]) - f64::from(pair[0]);
                d * d
            })
            .sum()
    }
}

/// `img` turned clockwise by `angle` degrees about its centre, on a canvas of the same size. Cubic (Catmull-Rom)
/// resampling of the full pixels; the corners that the turn uncovers get the median colour of the picture's border.
/// An angle under 0.005 degree or not finite returns the picture as it is.
pub fn rotate(img: DynamicImage, angle: f32) -> DynamicImage {
    if !angle.is_finite() || angle.abs() < 0.005 {
        return img;
    }
    let angle = angle.clamp(-MAX_MANUAL, MAX_MANUAL);
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 {
        return img;
    }
    if img.color().has_alpha() {
        let src = img.into_rgba8();
        let out = turn::<4>(src.as_raw(), w, h, angle);
        RgbaImage::from_raw(w as u32, h as u32, out).map_or_else(|| DynamicImage::new_rgba8(0, 0), DynamicImage::ImageRgba8)
    } else {
        let src = img.into_rgb8();
        let out = turn::<3>(src.as_raw(), w, h, angle);
        RgbImage::from_raw(w as u32, h as u32, out).map_or_else(|| DynamicImage::new_rgb8(0, 0), DynamicImage::ImageRgb8)
    }
}

/// The median of each channel over the outer strips of the picture.
fn border_fill<const N: usize>(src: &[u8], w: usize, h: usize) -> [u8; N] {
    let band = (w.min(h) / 50).max(1);
    let mut hist = vec![[0u32; 256]; N];
    let mut add = |x: usize, y: usize| {
        let at = (y * w + x) * N;
        for (c, bins) in hist.iter_mut().enumerate() {
            bins[usize::from(src[at + c])] += 1;
        }
    };
    let step_x = (w / 512).max(1);
    let step_y = (h / 512).max(1);
    for y in (0..band.min(h)).chain(h.saturating_sub(band)..h) {
        for x in (0..w).step_by(step_x) {
            add(x, y);
        }
    }
    for x in (0..band.min(w)).chain(w.saturating_sub(band)..w) {
        for y in (0..h).step_by(step_y) {
            add(x, y);
        }
    }
    let mut fill = [0u8; N];
    for (c, bins) in hist.iter().enumerate() {
        let total: u32 = bins.iter().sum();
        let mut seen = 0;
        for (v, &n) in bins.iter().enumerate() {
            seen += n;
            if seen * 2 >= total {
                fill[c] = v as u8;
                break;
            }
        }
    }
    fill
}

/// Catmull-Rom weights of the 4 taps around a sample at fraction `t`.
fn weights(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        -0.5 * t3 + t2 - 0.5 * t,
        1.5 * t3 - 2.5 * t2 + 1.0,
        -1.5 * t3 + 2.0 * t2 + 0.5 * t,
        0.5 * t3 - 0.5 * t2,
    ]
}

/// The pixels of `src` (`N` bytes a pixel) turned clockwise by `angle` degrees, rows done on several threads.
fn turn<const N: usize>(src: &[u8], w: usize, h: usize, angle: f32) -> Vec<u8> {
    let fill = border_fill::<N>(src, w, h);
    let mut out = vec![0u8; w * h * N];
    let (sin, cos) = f64::from(angle).to_radians().sin_cos();
    let (sin, cos) = (sin as f32, cos as f32);
    let (cx, cy) = ((w as f32 - 1.0) / 2.0, (h as f32 - 1.0) / 2.0);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).clamp(1, 8);
    let rows_each = h.div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for (part, chunk) in out.chunks_mut(rows_each * w * N).enumerate() {
            scope.spawn(move || {
                let first = part * rows_each;
                for (r, line) in chunk.chunks_mut(w * N).enumerate() {
                    let dy = (first + r) as f32 - cy;
                    for x in 0..w {
                        let dx = x as f32 - cx;
                        let sx = cx + dx * cos + dy * sin;
                        let sy = cy - dx * sin + dy * cos;
                        let pixel = &mut line[x * N..x * N + N];
                        if sx <= -0.5 || sy <= -0.5 || sx >= w as f32 - 0.5 || sy >= h as f32 - 0.5 {
                            pixel.copy_from_slice(&fill);
                            continue;
                        }
                        let (fx, fy) = (sx.floor(), sy.floor());
                        let (wx, wy) = (weights(sx - fx), weights(sy - fy));
                        let (ix, iy) = (fx as isize, fy as isize);
                        let xs: [usize; 4] = std::array::from_fn(|i| (ix - 1 + i as isize).clamp(0, w as isize - 1) as usize);
                        let ys: [usize; 4] = std::array::from_fn(|j| (iy - 1 + j as isize).clamp(0, h as isize - 1) as usize);
                        for (c, value) in pixel.iter_mut().enumerate() {
                            let mut acc = 0.0_f32;
                            for (j, &yy) in ys.iter().enumerate() {
                                let mut row = 0.0_f32;
                                for (i, &xx) in xs.iter().enumerate() {
                                    row += wx[i] * f32::from(src[(yy * w + xx) * N + c]);
                                }
                                acc += wy[j] * row;
                            }
                            *value = acc.round().clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            });
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// A white page with lines of dark "words" (deterministic).
    fn page(w: u32, h: u32) -> DynamicImage {
        let mut img = RgbImage::from_pixel(w, h, Rgb([255, 255, 255]));
        let mut seed = 12345u32;
        let mut next = move |n: u32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) % n
        };
        let mut y = h / 12;
        while y + 40 < h - h / 12 {
            let mut x = w / 10;
            while x + 150 < w - w / 10 {
                let len = 40 + next(70);
                for yy in y..y + 14 {
                    for xx in x..x + len {
                        img.put_pixel(xx, yy, Rgb([20, 20, 20]));
                    }
                }
                x += len + 14;
            }
            y += 36;
        }
        DynamicImage::ImageRgb8(img)
    }

    #[test]
    fn finds_the_turn_back() {
        let straight = page(1240, 1754);
        for t in [-3.0_f32, -0.7, 0.4, 2.5, 4.2] {
            let skewed = rotate(straight.clone(), t);
            match detect(&skewed) {
                Skew::Turn(a) => assert!((a + t).abs() < 0.15, "turned {t}, found {a}"),
                other => panic!("turned {t}, got {other:?}"),
            }
        }
    }

    #[test]
    fn straight_page_is_straight() {
        assert_eq!(detect(&page(1240, 1754)), Skew::Straight);
    }

    #[test]
    fn corrected_page_is_straight() {
        let skewed = rotate(page(1240, 1754), 1.9);
        let Skew::Turn(a) = detect(&skewed) else { panic!("no turn found") };
        let fixed = rotate(skewed, a);
        assert!(matches!(detect(&fixed), Skew::Straight | Skew::Turn(_)));
        if let Skew::Turn(rest) = detect(&fixed) {
            assert!(rest.abs() < 0.15, "rest {rest}");
        }
    }

    #[test]
    fn blank_small_and_steep_are_unsure() {
        let blank = DynamicImage::ImageRgb8(RgbImage::from_pixel(800, 1000, Rgb([250, 250, 250])));
        assert_eq!(detect(&blank), Skew::Unsure);
        assert_eq!(detect(&page(150, 150)), Skew::Unsure);
        assert_eq!(detect(&rotate(page(1240, 1754), 9.0)), Skew::Unsure);
    }

    #[test]
    fn rotate_keeps_size_and_fills_corners() {
        let img = page(400, 300);
        let out = rotate(img.clone(), 10.0);
        assert_eq!((out.width(), out.height()), (400, 300));
        assert_eq!(out.to_rgb8().get_pixel(0, 0).0, [255, 255, 255]);
        assert_eq!(rotate(img.clone(), 0.0).to_rgb8().as_raw(), img.to_rgb8().as_raw());
        assert_eq!(rotate(img.clone(), f32::NAN).to_rgb8().as_raw(), img.to_rgb8().as_raw());
    }

    #[test]
    fn alpha_stays() {
        let img = DynamicImage::ImageRgba8(RgbaImage::from_pixel(120, 90, image::Rgba([10, 20, 30, 255])));
        let out = rotate(img, 3.0);
        assert!(out.color().has_alpha());
        assert_eq!(out.to_rgba8().get_pixel(60, 45).0, [10, 20, 30, 255]);
    }
}
