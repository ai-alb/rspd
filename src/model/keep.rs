//! The part of a PDF page that is kept (I12 for PDF pages, design.md "I12 PDF-page crop / split plan"): a rectangle in points
//! from the top left of the page as shown (page rotation applied, own turn not). In this mode the rest of the page is only
//! hidden: the page box moves, the content stays in the file.

/// Left, top, width and height of the kept part, and the size of the whole page, all in points.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Keep {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// The whole page.
    pub fw: f32,
    pub fh: f32,
}

impl Keep {
    /// The rectangle from `x0, y0` to `x1, y1` (any order) cut to a page of `fw` x `fh` points. `None` when nothing is
    /// left, when the numbers are no use, or when it is the whole page (no crop).
    pub fn new(x0: f32, y0: f32, x1: f32, y1: f32, fw: f32, fh: f32) -> Option<Self> {
        if ![x0, y0, x1, y1, fw, fh].iter().all(|v| v.is_finite()) || fw < 1.0 || fh < 1.0 {
            return None;
        }
        let (left, right) = (x0.min(x1).clamp(0.0, fw), x0.max(x1).clamp(0.0, fw));
        let (top, bottom) = (y0.min(y1).clamp(0.0, fh), y0.max(y1).clamp(0.0, fh));
        if right - left < 1.0 || bottom - top < 1.0 {
            return None;
        }
        if left <= 0.5 && top <= 0.5 && right >= fw - 0.5 && bottom >= fh - 0.5 {
            return None;
        }
        Some(Self { x: left, y: top, w: right - left, h: bottom - top, fw, fh })
    }
}

#[cfg(test)]
mod tests {
    use super::Keep;

    #[test]
    fn whole_page_is_no_crop() {
        assert_eq!(Keep::new(0.0, 0.0, 600.0, 800.0, 600.0, 800.0), None);
        assert_eq!(Keep::new(-5.0, 0.2, 700.0, 800.0, 600.0, 800.0), None);
    }

    #[test]
    fn part_is_kept_in_any_order() {
        let k = Keep::new(300.0, 500.0, 100.0, 50.0, 600.0, 800.0).unwrap();
        assert_eq!((k.x, k.y, k.w, k.h), (100.0, 50.0, 200.0, 450.0));
        assert_eq!((k.fw, k.fh), (600.0, 800.0));
    }

    #[test]
    fn nothing_left_or_bad_numbers() {
        assert_eq!(Keep::new(10.0, 10.0, 10.5, 300.0, 600.0, 800.0), None);
        assert_eq!(Keep::new(f32::NAN, 0.0, 10.0, 10.0, 600.0, 800.0), None);
        assert_eq!(Keep::new(0.0, 0.0, 10.0, 10.0, 0.0, 800.0), None);
    }
}
