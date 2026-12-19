//! Auto trim and auto fold (crop and split helpers): finds the part of a scanned page that holds ink, or the fold of a
//! two-page scan, so the tools can start on it.
//! Pure: a picture in, the box out as fractions of its sides. Dark scanner edges (rows or columns that are mostly dark)
//! are not content.

use image::DynamicImage;

/// A row or column with more ink than this share is a scanner edge or a fold shadow, not text.
const EDGE_SHARE: f32 = 0.9;
/// A row or column needs this share of ink to count as content (a few specks do not).
const CONTENT_SHARE: f32 = 0.003;
/// Margin kept around the content, share of the picture's long side.
const MARGIN: f32 = 0.015;
/// Pictures with a shorter side than this are not examined.
const MIN_SIDE: usize = 32;

/// The box around the content as `[x0, y0, x1, y1]`, fractions of the width and height (0 to 1, with a margin).
/// `None` for a blank or too dark picture (a photo), or one that is too small.
pub fn content_box(img: &DynamicImage) -> Option<[f32; 4]> {
    let gray = img.to_luma8();
    let (w, h) = (gray.width() as usize, gray.height() as usize);
    if w < MIN_SIDE || h < MIN_SIDE {
        return None;
    }
    let px = gray.as_raw();
    let limit = ink_limit(px)?;
    let mut rows = vec![0u32; h];
    let mut cols = vec![0u32; w];
    for (y, line) in px.chunks_exact(w).enumerate() {
        for (x, &v) in line.iter().enumerate() {
            if v < limit {
                rows[y] += 1;
                cols[x] += 1;
            }
        }
    }
    let edge_row: Vec<bool> = rows.iter().map(|&n| n as f32 > EDGE_SHARE * w as f32).collect();
    let edge_col: Vec<bool> = cols.iter().map(|&n| n as f32 > EDGE_SHARE * h as f32).collect();
    // count again without the edge rows and columns
    let mut rows = vec![0u32; h];
    let mut cols = vec![0u32; w];
    for (y, line) in px.chunks_exact(w).enumerate() {
        if edge_row[y] {
            continue;
        }
        for (x, &v) in line.iter().enumerate() {
            if v < limit && !edge_col[x] {
                rows[y] += 1;
                cols[x] += 1;
            }
        }
    }
    let (top, bottom) = span(&rows, CONTENT_SHARE * w as f32)?;
    let (left, right) = span(&cols, CONTENT_SHARE * h as f32)?;
    let m = MARGIN * w.max(h) as f32;
    let x0 = ((left as f32 - m) / w as f32).clamp(0.0, 1.0);
    let x1 = (((right + 1) as f32 + m) / w as f32).clamp(0.0, 1.0);
    let y0 = ((top as f32 - m) / h as f32).clamp(0.0, 1.0);
    let y1 = (((bottom + 1) as f32 + m) / h as f32).clamp(0.0, 1.0);
    Some([x0, y0, x1, y1])
}

/// Grays darker than this are ink: 3/4 of the paper level (the 95th percentile). `None` when the picture is too dark
/// (a photo, not paper).
fn ink_limit(px: &[u8]) -> Option<u8> {
    let mut hist = [0usize; 256];
    for &v in px {
        hist[usize::from(v)] += 1;
    }
    let target = px.len() * 95 / 100;
    let (mut seen, mut paper) = (0, 255usize);
    for (v, &n) in hist.iter().enumerate() {
        seen += n;
        if seen >= target {
            paper = v;
            break;
        }
    }
    (paper >= 100).then_some((paper * 3 / 4) as u8)
}

/// Where a two-page scan folds: the emptiest band of the middle (35 % to 65 %) of the picture, as a fraction of its width
/// (`vertical` line) or height. A band darker than 90 % (the shadow of the fold) counts as empty. `None` when the page has no
/// clear text, or no band is clearly emptier than the text around it.
pub fn gutter(img: &DynamicImage, vertical: bool) -> Option<f32> {
    let gray = img.to_luma8();
    let (w, h) = (gray.width() as usize, gray.height() as usize);
    if w < MIN_SIDE || h < MIN_SIDE {
        return None;
    }
    let px = gray.as_raw();
    let limit = ink_limit(px)?;
    let (n, across) = if vertical { (w, h) } else { (h, w) };
    let mut ink = vec![0u32; n];
    for (y, line) in px.chunks_exact(w).enumerate() {
        for (x, &v) in line.iter().enumerate() {
            if v < limit {
                ink[if vertical { x } else { y }] += 1;
            }
        }
    }
    for c in &mut ink {
        if *c as f32 > EDGE_SHARE * across as f32 {
            *c = 0;
        }
    }
    // mean ink of the columns that have some (text), and a smoothed profile (window = 2 % of the length)
    let busy: Vec<u32> = ink.iter().copied().filter(|&c| c > 0).collect();
    if busy.len() < n / 4 {
        return None;
    }
    let mean = busy.iter().map(|&c| c as f32).sum::<f32>() / busy.len() as f32;
    let win = (n / 50).max(1);
    let (lo, hi) = (n * 35 / 100, n * 65 / 100);
    let mut best: Option<(f32, usize)> = None;
    for start in lo..hi.saturating_sub(win) {
        let sum: u32 = ink[start..start + win].iter().sum();
        let avg = sum as f32 / win as f32;
        if best.is_none_or(|(b, _)| avg < b) {
            best = Some((avg, start));
        }
    }
    let (avg, start) = best?;
    // clearly emptier than the text around it
    (avg < mean * 0.25).then(|| (start as f32 + win as f32 / 2.0) / n as f32)
}

/// First and last index that start a run of two lines with at least `need` ink; `None` when there is none.
fn span(counts: &[u32], need: f32) -> Option<(usize, usize)> {
    let on = |i: usize| counts[i] as f32 >= need.max(1.0);
    let first = (0..counts.len().saturating_sub(1)).find(|&i| on(i) && on(i + 1))?;
    let last = (1..counts.len()).rev().find(|&i| on(i) && on(i - 1))?;
    (first <= last).then_some((first, last))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GrayImage, Luma};

    fn page(w: u32, h: u32, frame: u32) -> GrayImage {
        let mut img = GrayImage::from_pixel(w, h, Luma([240]));
        if frame > 0 {
            for y in 0..h {
                for x in 0..w {
                    if x < frame || y < frame || x >= w - frame || y >= h - frame {
                        img.put_pixel(x, y, Luma([20]));
                    }
                }
            }
        }
        // text-like block
        for y in 100..180 {
            for x in 120..300 {
                if (y / 4) % 2 == 0 {
                    img.put_pixel(x, y, Luma([10]));
                }
            }
        }
        img
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.03
    }

    #[test]
    fn finds_the_text_block() {
        let b = content_box(&DynamicImage::ImageLuma8(page(400, 300, 0))).expect("box");
        assert!(near(b[0], 120.0 / 400.0 - 0.015) && near(b[2], 300.0 / 400.0 + 0.015), "{b:?}");
        assert!(near(b[1], 100.0 / 300.0 - 0.02) && near(b[3], 180.0 / 300.0 + 0.02), "{b:?}");
    }

    #[test]
    fn dark_scanner_edge_is_not_content() {
        let b = content_box(&DynamicImage::ImageLuma8(page(400, 300, 12))).expect("box");
        assert!(b[0] > 0.2 && b[2] < 0.85 && b[1] > 0.2 && b[3] < 0.8, "{b:?}");
    }

    #[test]
    fn finds_the_fold_of_two_pages() {
        let mut img = GrayImage::from_pixel(400, 300, Luma([240]));
        // text on both halves, a gap at x 195..205
        for y in 40..260 {
            for x in 30..370 {
                if !(195..205).contains(&x) && (y / 4) % 2 == 0 && (x / 3) % 2 == 0 {
                    img.put_pixel(x, y, Luma([10]));
                }
            }
        }
        let g = gutter(&DynamicImage::ImageLuma8(img.clone()), true).expect("fold");
        assert!((g - 0.5).abs() < 0.03, "{g}");
        // no gap across the lines: no clear fold for a horizontal line either
        assert!(gutter(&DynamicImage::ImageLuma8(img), false).is_none());
    }

    #[test]
    fn blank_page_has_no_box() {
        assert!(content_box(&DynamicImage::ImageLuma8(GrayImage::from_pixel(200, 200, Luma([250])))).is_none());
    }
}
