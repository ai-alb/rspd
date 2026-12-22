//! Turn a picture by a small angle about its centre (v10.1: the skew finder is gone). Pure pixel code, no app types.
//! Angles are clockwise degrees.

use image::{DynamicImage, RgbImage, RgbaImage};

/// Largest angle a person can set, degrees.
pub const MAX_MANUAL: f32 = 15.0;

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
