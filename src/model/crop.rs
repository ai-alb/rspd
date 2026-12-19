//! A crop of a picture: a rectangle of whole pixels of the picture as shown (EXIF turn applied, own turn not).
//! The pixels outside are cut when the page is made; nothing is only hidden.

/// Left, top, width and height in pixels. Always inside the picture, at least 1 x 1.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Crop {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Crop {
    /// The rectangle from `x0, y0` to `x1, y1` (any order) cut to a picture of `full_w` x `full_h` pixels.
    /// `None` when nothing is left, or when it is the whole picture (no crop).
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32, full_w: u32, full_h: u32) -> Option<Self> {
        if full_w == 0 || full_h == 0 || !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
            return None;
        }
        let edge = |a: f32, b: f32, full: u32| {
            let lo = a.min(b).round().clamp(0.0, full as f32) as u32;
            let hi = a.max(b).round().clamp(0.0, full as f32) as u32;
            (lo, hi)
        };
        let (left, right) = edge(x0, x1, full_w);
        let (top, bottom) = edge(y0, y1, full_h);
        if right <= left || bottom <= top {
            return None;
        }
        let crop = Self { x: left, y: top, w: right - left, h: bottom - top };
        (crop.w < full_w || crop.h < full_h).then_some(crop)
    }

    /// This part cut in two by a line `at` pixels from its left (`vertical` line) or its top: the left / top piece first.
    /// `None` when the line is not strictly inside.
    pub fn halves(self, vertical: bool, at: u32) -> Option<(Self, Self)> {
        let len = if vertical { self.w } else { self.h };
        if at == 0 || at >= len {
            return None;
        }
        Some(if vertical {
            (Self { w: at, ..self }, Self { x: self.x + at, w: self.w - at, ..self })
        } else {
            (Self { h: at, ..self }, Self { y: self.y + at, h: self.h - at, ..self })
        })
    }

    /// The same part of a picture seen at another size: `from` and `to` are the pixel sizes of the whole picture
    /// (both sides at least 1). Stays inside `to`, at least 1 x 1.
    pub fn scaled(self, from: (u32, u32), to: (u32, u32)) -> Self {
        let (fx, fy) = (f64::from(to.0) / f64::from(from.0.max(1)), f64::from(to.1) / f64::from(from.1.max(1)));
        let side = |start: u32, len: u32, k: f64, full: u32| {
            let full = full.max(1);
            let a = ((f64::from(start) * k).round() as u32).min(full - 1);
            let n = ((f64::from(len) * k).round() as u32).max(1).min(full - a);
            (a, n)
        };
        let (x, w) = side(self.x, self.w, fx, to.0);
        let (y, h) = side(self.y, self.h, fy, to.1);
        Self { x, y, w, h }
    }
}

#[cfg(test)]
mod tests {
    use super::Crop;

    #[test]
    fn whole_picture_is_no_crop() {
        assert_eq!(Crop::new(0.0, 0.0, 100.0, 50.0, 100, 50), None);
        assert_eq!(Crop::new(-5.0, -5.0, 500.0, 500.0, 100, 50), None);
    }

    #[test]
    fn any_order_and_clamped() {
        assert_eq!(Crop::new(60.0, 40.0, 10.0, 5.0, 100, 50), Some(Crop { x: 10, y: 5, w: 50, h: 35 }));
        assert_eq!(Crop::new(-10.0, 0.0, 30.4, 50.0, 100, 50), Some(Crop { x: 0, y: 0, w: 30, h: 50 }));
    }

    #[test]
    fn scaled_stays_inside() {
        let c = Crop { x: 10, y: 5, w: 50, h: 35 };
        assert_eq!(c.scaled((100, 50), (50, 25)), Crop { x: 5, y: 3, w: 25, h: 18 });
        assert_eq!(c.scaled((100, 50), (100, 50)), c);
        let edge = Crop { x: 99, y: 49, w: 1, h: 1 }.scaled((100, 50), (10, 5));
        assert!(edge.x + edge.w <= 10 && edge.y + edge.h <= 5 && edge.w >= 1 && edge.h >= 1);
    }

    #[test]
    fn halves_cover_the_part() {
        let c = Crop { x: 10, y: 20, w: 100, h: 60 };
        assert_eq!(c.halves(true, 40), Some((Crop { x: 10, y: 20, w: 40, h: 60 }, Crop { x: 50, y: 20, w: 60, h: 60 })));
        assert_eq!(c.halves(false, 25), Some((Crop { x: 10, y: 20, w: 100, h: 25 }, Crop { x: 10, y: 45, w: 100, h: 35 })));
        assert_eq!(c.halves(true, 0), None);
        assert_eq!(c.halves(true, 100), None);
        assert_eq!(c.halves(false, 61), None);
    }

    #[test]
    fn empty_is_none() {
        assert_eq!(Crop::new(10.0, 10.0, 10.2, 40.0, 100, 50), None);
        assert_eq!(Crop::new(f32::NAN, 0.0, 5.0, 5.0, 100, 50), None);
    }
}
