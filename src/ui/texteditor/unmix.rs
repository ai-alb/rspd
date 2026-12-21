//! The pixels of one box, taken from two pictures of the page: with the box (`a`) and without it (`b`). Pure code.

/// Channel difference from which a pixel belongs to the box.
const MIN: i32 = 3;
/// Largest picture compared, in pixels.
const MAX_PIXELS: usize = 24_000_000;

/// The box as straight (not premultiplied) RGBA, and its place in the pictures: left, top, width, height.
pub struct Layer {
    pub at: [usize; 4],
    pub rgba: Vec<u8>,
}

fn diff(a: &[u8], i: usize, b: &[u8], k: usize) -> i32 {
    (0..3).map(|c| (i32::from(a[i + c]) - i32::from(b[k + c])).abs()).max().unwrap_or(0)
}

/// Only pixels inside `clip` (left, top, right, bottom) are looked at. `None` when the sizes are wrong or nothing differs. A pixel with all eight neighbours in the box is kept as it is. An
/// edge pixel is a mix of the strongest colour next to it and the background: that colour is kept, the share of it becomes
/// the alpha, so no rim of the old background moves with the box.
pub fn unmix(a: &[u8], b: &[u8], w: usize, h: usize, clip: [usize; 4]) -> Option<Layer> {
    let n = w.checked_mul(h).filter(|n| (1..=MAX_PIXELS).contains(n))?;
    if a.len() != n * 4 || b.len() != n * 4 {
        return None;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    let mut mask = vec![false; n];
    for y in clip[1]..clip[3].min(h) {
        for x in clip[0]..clip[2].min(w) {
            let k = (y * w + x) * 4;
            if diff(a, k, b, k) >= MIN {
                mask[y * w + x] = true;
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut rgba = vec![0_u8; cw * ch * 4];
    for y in y0..y1 {
        for x in x0..x1 {
            if !mask[y * w + x] {
                continue;
            }
            let k = (y * w + x) * 4;
            let (mut inner, mut best, mut top) = (x > 0 && y > 0 && x + 1 < w && y + 1 < h, k, 0);
            for yy in y.saturating_sub(1)..(y + 2).min(h) {
                for xx in x.saturating_sub(1)..(x + 2).min(w) {
                    let j = (yy * w + xx) * 4;
                    inner &= mask[yy * w + xx];
                    let d = diff(a, j, b, k);
                    if d > top {
                        (top, best) = (d, j);
                    }
                }
            }
            let out = ((y - y0) * cw + (x - x0)) * 4;
            let (mut from, mut alpha) = (k, 255);
            if !inner {
                let (mut along, mut full) = (0_i64, 0_i64);
                for c in 0..3 {
                    let (own, core) = (i64::from(a[k + c]) - i64::from(b[k + c]), i64::from(a[best + c]) - i64::from(b[k + c]));
                    along += own * core;
                    full += core * core;
                }
                if full > 0 {
                    (from, alpha) = (best, (along * 255 / full).clamp(0, 255));
                }
            }
            rgba[out..out + 3].copy_from_slice(&a[from..from + 3]);
            rgba[out + 3] = alpha as u8;
        }
    }
    Some(Layer { at: [x0, y0, cw, ch], rgba })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(v: &[u8]) -> Vec<u8> {
        v.iter().flat_map(|&g| [g, g, g, 255]).collect()
    }

    #[test]
    fn soft_edge_loses_the_old_background() {
        let (a, b) = (row(&[255, 128, 0, 0, 255]), row(&[255; 5]));
        let l = unmix(&a, &b, 5, 1, [0, 0, 5, 1]).unwrap();
        assert_eq!(l.at, [1, 0, 3, 1]);
        assert_eq!(&l.rgba[0..4], &[0, 0, 0, 127]);
        assert_eq!(&l.rgba[4..8], &[0, 0, 0, 255]);
    }

    #[test]
    fn grey_text_stays_opaque_and_same_pictures_give_nothing() {
        let l = unmix(&row(&[255, 128, 128, 255]), &row(&[255; 4]), 4, 1, [0, 0, 4, 1]).unwrap();
        assert_eq!(&l.rgba[0..4], &[128, 128, 128, 255]);
        assert!(unmix(&row(&[9; 4]), &row(&[9; 4]), 4, 1, [0, 0, 4, 1]).is_none());
        assert!(unmix(&row(&[9; 4]), &row(&[9, 9, 9, 0]), 4, 1, [0, 0, 3, 1]).is_none());
    }
}
