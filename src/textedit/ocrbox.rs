//! OCR line boxes: pixel box to page points (pure).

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
}
