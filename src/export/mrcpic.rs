//! I14 follow-up (design.md, R70 / R71): helpers of `mrc::split`. Picture blocks: the parts of a text page that hold a photo
//! or figure, kept out of the text mask so the photo stays whole in the background. Mask growth for the background average.
//! Pure functions on pixel buffers, no other module.

/// Picture blocks of a grey page (`w` x `h`, `dpi` of the pixels). A block is 32 px at 300 dpi (scaled, 8..48). The share of
/// mid grey pixels (grey 40 up to paper - 45, paper = 75th percentile of the grey values) is smoothed over 5 x 5 blocks;
/// 0.5 or more = picture. The picture blocks are then grown by one block. Returns the block size, the grid size and the grid.
pub fn picture_blocks(gray: &[u8], w: usize, h: usize, dpi: f64) -> Option<(usize, usize, usize, Vec<bool>)> {
    if w == 0 || h == 0 || gray.len() != w * h {
        return None;
    }
    let bs = ((32.0 * dpi / 300.0).round() as usize).clamp(8, 48);
    let (gw, gh) = (w.div_ceil(bs), h.div_ceil(bs));
    let mut hist = [0_u64; 256];
    for &v in gray {
        hist[usize::from(v)] += 1;
    }
    let (mut acc, half) = (0_u64, (gray.len() as u64 * 3).div_ceil(4));
    let mut paper = 255_usize;
    for (v, &c) in hist.iter().enumerate() {
        acc += c;
        if acc >= half {
            paper = v;
            break;
        }
    }
    let hi = paper.saturating_sub(45);
    let mut mid = vec![0_u32; gw * gh];
    for y in 0..h {
        let row = (y / bs) * gw;
        for x in 0..w {
            let v = usize::from(gray[y * w + x]);
            if (40..hi).contains(&v) {
                mid[row + x / bs] += 1;
            }
        }
    }
    let share: Vec<f32> = (0..gw * gh)
        .map(|i| {
            let (bx, by) = (i % gw, i / gw);
            let area = ((w - bx * bs).min(bs) * (h - by * bs).min(bs)) as f32;
            mid[i] as f32 / area
        })
        .collect();
    let mut pic = vec![false; gw * gh];
    for by in 0..gh {
        for bx in 0..gw {
            let (x0, x1) = (bx.saturating_sub(2), (bx + 3).min(gw));
            let (y0, y1) = (by.saturating_sub(2), (by + 3).min(gh));
            let mut sum = 0.0_f32;
            for yy in y0..y1 {
                for xx in x0..x1 {
                    sum += share[yy * gw + xx];
                }
            }
            pic[by * gw + bx] = sum / ((x1 - x0) * (y1 - y0)) as f32 >= 0.5;
        }
    }
    // grown by one block
    let mut grown = pic.clone();
    for by in 0..gh {
        for bx in 0..gw {
            if pic[by * gw + bx] {
                for yy in by.saturating_sub(1)..(by + 2).min(gh) {
                    for xx in bx.saturating_sub(1)..(bx + 2).min(gw) {
                        grown[yy * gw + xx] = true;
                    }
                }
            }
        }
    }
    Some((bs, gw, gh, grown))
}

/// Takes the ink away inside the picture blocks (`grid` from `picture_blocks`). Returns the share of the page pixels that
/// lie in picture blocks.
pub fn clear_pictures(mask: &mut [bool], w: usize, h: usize, bs: usize, gw: usize, grid: &[bool]) -> f64 {
    let mut inside = 0_usize;
    for y in 0..h {
        for x in 0..w {
            if grid[(y / bs) * gw + x / bs] {
                mask[y * w + x] = false;
                inside += 1;
            }
        }
    }
    inside as f64 / (w * h).max(1) as f64
}

/// The mask grown by 1 pixel in every direction (3 x 3), for the background average only.
pub fn grow(mask: &[bool], w: usize, h: usize) -> Vec<bool> {
    let mut wide = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            wide[y * w + x] = mask[y * w + x] || (x > 0 && mask[y * w + x - 1]) || (x + 1 < w && mask[y * w + x + 1]);
        }
    }
    let mut out = wide.clone();
    for y in 0..h {
        for x in 0..w {
            out[y * w + x] = wide[y * w + x] || (y > 0 && wide[(y - 1) * w + x]) || (y + 1 < h && wide[(y + 1) * w + x]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{clear_pictures, grow, picture_blocks};

    /// 320 x 320 paper (230), black text lines, a mid grey photo of 128 x 128 at (160, 160).
    fn page() -> Vec<u8> {
        let mut g = vec![230_u8; 320 * 320];
        for y in (20..100).step_by(10) {
            for x in 20..200 {
                g[y * 320 + x] = 15;
            }
        }
        for y in 160..288 {
            for x in 160..288 {
                g[y * 320 + x] = 80 + ((x * 7 + y * 13) % 90) as u8;
            }
        }
        g
    }

    #[test]
    fn finds_the_photo_not_the_text() {
        let g = page();
        let (bs, gw, gh, grid) = picture_blocks(&g, 320, 320, 300.0).unwrap();
        assert_eq!((bs, gw, gh), (32, 10, 10));
        assert!(grid[6 * gw + 6]);
        assert!(!grid[0]);
        assert!(!grid[gw + 2]);
        let mut mask: Vec<bool> = g.iter().map(|&v| v < 100).collect();
        let share = clear_pictures(&mut mask, 320, 320, bs, gw, &grid);
        assert!(share > 0.15 && share < 0.4, "share {share}");
        assert!(!mask[200 * 320 + 200]);
        assert!(mask[20 * 320 + 30]);
    }

    #[test]
    fn text_page_has_no_picture() {
        let mut g = vec![230_u8; 320 * 320];
        for y in (20..300).step_by(10) {
            for x in 20..300 {
                g[y * 320 + x] = if (x / 3) % 2 == 0 { 15 } else { 150 };
            }
        }
        let (_, _, _, grid) = picture_blocks(&g, 320, 320, 300.0).unwrap();
        assert!(grid.iter().all(|&b| !b));
    }

    #[test]
    fn grows_one_pixel() {
        let mut m = vec![false; 25];
        m[12] = true;
        let g = grow(&m, 5, 5);
        assert_eq!(g.iter().filter(|&&b| b).count(), 9);
        assert!(g[6] && g[18] && !g[0]);
        assert!(picture_blocks(&[1, 2], 3, 3, 300.0).is_none());
    }
}
