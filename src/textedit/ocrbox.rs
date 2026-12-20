//! OCR lines as editable boxes (E6b): pixel box to page points, and the page colour round a box (pure).

/// A line box in pixels of the page picture (y down), as the OCR reader gives it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PxBox {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

/// A line box in page points, top left origin, y down (the frame of the text tool).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PtBox {
    /// Top left corner.
    pub at: (f64, f64),
    pub width: f64,
    pub height: f64,
}

/// `b` in points. `px` = size of the picture, `pt` = size of the page, both as shown. `None` = a size or box that is
/// not a positive finite number.
pub fn to_points(b: PxBox, px: (f32, f32), pt: (f64, f64)) -> Option<PtBox> {
    let ok = [b.x0, b.y0, b.x1, b.y1, px.0, px.1].iter().all(|v| v.is_finite()) && px.0 > 0.0 && px.1 > 0.0 && pt.0 > 0.0 && pt.1 > 0.0;
    if !ok || b.x1 <= b.x0 || b.y1 <= b.y0 {
        return None;
    }
    let (sx, sy) = (pt.0 / f64::from(px.0), pt.1 / f64::from(px.1));
    Some(PtBox { at: (f64::from(b.x0) * sx, f64::from(b.y0) * sy), width: f64::from(b.x1 - b.x0) * sx, height: f64::from(b.y1 - b.y0) * sy })
}

/// Font size (pt) for a line of height `height` pt: the box holds ascender to descender, about 1.2 x the size.
pub fn size_for(height: f64) -> f64 {
    (height / 1.2).clamp(4.0, 200.0)
}

/// The colour of the paper round the box `b`: per channel median of the pixels in a ring `ring` px wide just outside
/// it. `rgb` = packed RGB, `w` x `h` px. `None` = no pixel in the ring (box fills the picture) or short buffer.
pub fn paper_colour(rgb: &[u8], w: usize, h: usize, b: PxBox, ring: usize) -> Option<[u8; 3]> {
    if w == 0 || h == 0 || rgb.len() < w.checked_mul(h)?.checked_mul(3)? || !b.x0.is_finite() || !b.y0.is_finite() || !b.x1.is_finite() || !b.y1.is_finite() {
        return None;
    }
    let clamp = |v: f32, max: usize| (v.max(0.0).min(max as f32)) as usize;
    let (x0, x1, y0, y1) = (clamp(b.x0.floor(), w), clamp(b.x1.ceil(), w), clamp(b.y0.floor(), h), clamp(b.y1.ceil(), h));
    let (ox0, ox1, oy0, oy1) = (x0.saturating_sub(ring), (x1 + ring).min(w), y0.saturating_sub(ring), (y1 + ring).min(h));
    let mut ch: [Vec<u8>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for y in oy0..oy1 {
        for x in ox0..ox1 {
            if x >= x0 && x < x1 && y >= y0 && y < y1 {
                continue;
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_scale() {
        let b = PxBox { x0: 100.0, y0: 50.0, x1: 300.0, y1: 90.0 };
        let p = to_points(b, (1000.0, 2000.0), (500.0, 1000.0)).unwrap();
        assert_eq!(p, PtBox { at: (50.0, 25.0), width: 100.0, height: 20.0 });
    }

    #[test]
    fn points_refuse_bad_input() {
        let ok = PxBox { x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0 };
        assert!(to_points(PxBox { x1: 0.0, ..ok }, (10.0, 10.0), (1.0, 1.0)).is_none());
        assert!(to_points(PxBox { x1: f32::NAN, ..ok }, (10.0, 10.0), (1.0, 1.0)).is_none());
        assert!(to_points(ok, (0.0, 10.0), (1.0, 1.0)).is_none());
        assert!(to_points(ok, (10.0, 10.0), (1.0, 0.0)).is_none());
    }

    #[test]
    fn size_is_clamped() {
        assert!((size_for(12.0) - 10.0).abs() < 1e-9);
        assert_eq!(size_for(0.0), 4.0);
        assert_eq!(size_for(1e6), 200.0);
    }

    fn page(w: usize, h: usize, paper: [u8; 3]) -> Vec<u8> {
        (0..w * h).flat_map(|_| paper).collect()
    }

    #[test]
    fn paper_ignores_ink_inside_the_box() {
        let (w, h) = (40, 20);
        let mut img = page(w, h, [250, 240, 230]);
        for y in 8..12 {
            for x in 10..30 {
                let i = (y * w + x) * 3;
                img[i..i + 3].copy_from_slice(&[0, 0, 0]);
            }
        }
        let b = PxBox { x0: 10.0, y0: 8.0, x1: 30.0, y1: 12.0 };
        assert_eq!(paper_colour(&img, w, h, b, 3), Some([250, 240, 230]));
    }

    #[test]
    fn paper_median_beats_a_few_specks() {
        let (w, h) = (40, 20);
        let mut img = page(w, h, [200, 200, 200]);
        for x in 5..8 {
            let i = (6 * w + x) * 3;
            img[i..i + 3].copy_from_slice(&[0, 0, 0]);
        }
        let b = PxBox { x0: 10.0, y0: 8.0, x1: 30.0, y1: 12.0 };
        assert_eq!(paper_colour(&img, w, h, b, 4), Some([200, 200, 200]));
    }

    #[test]
    fn paper_none_when_box_fills_picture_or_buffer_short() {
        let img = page(10, 10, [1, 2, 3]);
        let all = PxBox { x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0 };
        assert_eq!(paper_colour(&img, 10, 10, all, 3), None);
        assert_eq!(paper_colour(&img[..10], 10, 10, all, 3), None);
        assert_eq!(paper_colour(&img, 0, 10, all, 3), None);
    }

    #[test]
    fn paper_box_at_edge_and_outside_is_safe() {
        let img = page(10, 10, [9, 9, 9]);
        let edge = PxBox { x0: -5.0, y0: -5.0, x1: 4.0, y1: 4.0 };
        assert_eq!(paper_colour(&img, 10, 10, edge, 2), Some([9, 9, 9]));
        let out = PxBox { x0: 50.0, y0: 50.0, x1: 60.0, y1: 60.0 };
        assert_eq!(paper_colour(&img, 10, 10, out, 2), Some([9, 9, 9]));
    }
}
