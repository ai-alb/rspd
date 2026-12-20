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
    /// Remove mode: what lies outside is deleted from the file on export (black bands, `export/keepcut.rs`). Off = hide mode:
    /// the page box moves, the content stays in the file.
    pub remove: bool,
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
        Some(Self { x: left, y: top, w: right - left, h: bottom - top, fw, fh, remove: false })
    }

    /// The whole page as a part (no crop), hide mode.
    pub fn whole(fw: f32, fh: f32) -> Self {
        Self { x: 0.0, y: 0.0, w: fw, h: fh, fw, fh, remove: false }
    }

    /// The two halves of this part, cut by a line `at` points from its left edge (`vertical`) or its top edge: the left (upper)
    /// half first. Both keep the page size and the mode. `None` when a half would be under 1 pt or the numbers are no use.
    pub fn halves(&self, vertical: bool, at: f32) -> Option<(Self, Self)> {
        let len = if vertical { self.w } else { self.h };
        if !at.is_finite() || !len.is_finite() || at < 1.0 || len - at < 1.0 {
            return None;
        }
        Some(if vertical {
            (Self { w: at, ..*self }, Self { x: self.x + at, w: self.w - at, ..*self })
        } else {
            (Self { h: at, ..*self }, Self { y: self.y + at, h: self.h - at, ..*self })
        })
    }

    /// The kept part on a picture of the whole page that is `w` x `h` px: left, top, width, height in pixels, inside the
    /// picture, at least 1 px each.
    pub fn px(&self, w: u32, h: u32) -> (u32, u32, u32, u32) {
        let (w, h) = (w.max(1), h.max(1));
        let sx = f64::from(w) / f64::from(self.fw).max(1e-6);
        let sy = f64::from(h) / f64::from(self.fh).max(1e-6);
        let x0 = (f64::from(self.x) * sx).round().clamp(0.0, f64::from(w - 1)) as u32;
        let y0 = (f64::from(self.y) * sy).round().clamp(0.0, f64::from(h - 1)) as u32;
        let x1 = (f64::from(self.x + self.w) * sx).round().clamp(f64::from(x0 + 1), f64::from(w)) as u32;
        let y1 = (f64::from(self.y + self.h) * sy).round().clamp(f64::from(y0 + 1), f64::from(h)) as u32;
        (x0, y0, x1 - x0, y1 - y0)
    }

    /// The kept part in the user space of the source page: `b` = x0, y0, width, height of its crop box, `rot` = the page's own
    /// /Rotate in degrees (0, 90, 180, 270). The answer has the same shape. `None` when it comes out empty or not finite.
    /// The part is a share of the whole page (`x / fw` ...), so it holds whatever unit the size was measured in.
    pub fn user_box(&self, b: [f64; 4], rot: i32) -> Option<[f64; 4]> {
        let [x0, y0, bw, bh] = b;
        let rot = rot.rem_euclid(360);
        // the page as shown: crop box turned by /Rotate
        let (sw, sh) = if rot == 90 || rot == 270 { (bh, bw) } else { (bw, bh) };
        let (fw, fh) = (f64::from(self.fw).max(1e-6), f64::from(self.fh).max(1e-6));
        let (left, right) = (f64::from(self.x) / fw * sw, f64::from(self.x + self.w) / fw * sw);
        let (top, bottom) = (f64::from(self.y) / fh * sh, f64::from(self.y + self.h) / fh * sh);
        // a point of the shown page (x right, y down from its top left corner) in user space (y up)
        let at = |sx: f64, sy: f64| match rot {
            90 => (x0 + sy, y0 + sx),
            180 => (x0 + bw - sx, y0 + sy),
            270 => (x0 + bw - sy, y0 + bh - sx),
            _ => (x0 + sx, y0 + bh - sy),
        };
        let (ax, ay) = at(left, top);
        let (cx, cy) = at(right, bottom);
        let out = [ax.min(cx), ay.min(cy), (ax - cx).abs(), (ay - cy).abs()];
        (out.iter().all(|v| v.is_finite()) && out[2] > 1e-3 && out[3] > 1e-3).then_some(out)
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
    fn pixels_of_the_part() {
        let k = Keep::new(100.0, 50.0, 300.0, 350.0, 600.0, 800.0).unwrap();
        // the same page drawn at half size: 300 x 400 px
        assert_eq!(k.px(300, 400), (50, 25, 100, 150));
        // never empty, never outside
        let tiny = Keep::new(599.0, 799.0, 600.0, 800.0, 600.0, 800.0).unwrap();
        let (x, y, w, h) = tiny.px(30, 40);
        assert!(w >= 1 && h >= 1 && x + w <= 30 && y + h <= 40);
    }

    #[test]
    fn user_box_for_each_page_turn() {
        // crop box 10, 20, 600 x 800; keep 100, 50 .. 300, 350 of the page as shown
        let b = [10.0, 20.0, 600.0, 800.0];
        let k = Keep::new(100.0, 50.0, 300.0, 350.0, 600.0, 800.0).unwrap();
        let got = k.user_box(b, 0).unwrap();
        assert_eq!(got, [110.0, 20.0 + 800.0 - 350.0, 200.0, 300.0]);
        // turned 180: the part comes from the other corner
        let got = k.user_box(b, 180).unwrap();
        assert_eq!(got, [10.0 + 600.0 - 300.0, 20.0 + 50.0, 200.0, 300.0]);
        // turned 90 (shown 800 x 600): shown x runs up the page, shown y runs right
        let k90 = Keep::new(100.0, 50.0, 300.0, 350.0, 800.0, 600.0).unwrap();
        let got = k90.user_box(b, 90).unwrap();
        assert_eq!(got, [10.0 + 50.0, 20.0 + 100.0, 300.0, 200.0]);
        // turned 270: shown x runs down the page, shown y runs left
        let got = k90.user_box(b, 270).unwrap();
        assert_eq!(got, [10.0 + 600.0 - 350.0, 20.0 + 800.0 - 300.0, 300.0, 200.0]);
    }

    #[test]
    fn user_box_follows_the_share_not_the_unit() {
        // the size was measured in other units than the crop box: the part is the same share of the page
        let k = Keep::new(0.0, 0.0, 150.0, 200.0, 300.0, 400.0).unwrap();
        let got = k.user_box([0.0, 0.0, 600.0, 800.0], 0).unwrap();
        assert_eq!(got, [0.0, 400.0, 300.0, 400.0]);
    }

    #[test]
    fn halves_of_a_part() {
        let k = Keep::new(100.0, 50.0, 300.0, 350.0, 600.0, 800.0).unwrap();
        let (a, b) = k.halves(true, 80.0).unwrap();
        assert_eq!((a.x, a.y, a.w, a.h), (100.0, 50.0, 80.0, 300.0));
        assert_eq!((b.x, b.y, b.w, b.h), (180.0, 50.0, 120.0, 300.0));
        assert_eq!((b.fw, b.fh), (600.0, 800.0));
        let (c, d) = k.halves(false, 100.0).unwrap();
        assert_eq!((c.x, c.y, c.w, c.h), (100.0, 50.0, 200.0, 100.0));
        assert_eq!((d.x, d.y, d.w, d.h), (100.0, 150.0, 200.0, 200.0));
        // a half under 1 pt, or bad numbers
        assert_eq!(k.halves(true, 0.5), None);
        assert_eq!(k.halves(true, 199.5), None);
        assert_eq!(k.halves(true, f32::NAN), None);
        // the whole page splits too, and keeps the mode
        let mut w = Keep::whole(600.0, 800.0);
        w.remove = true;
        let (e, f) = w.halves(true, 300.0).unwrap();
        assert!(e.remove && f.remove);
        assert_eq!((e.w, f.x, f.w), (300.0, 300.0, 300.0));
    }

    #[test]
    fn nothing_left_or_bad_numbers() {
        assert_eq!(Keep::new(10.0, 10.0, 10.5, 300.0, 600.0, 800.0), None);
        assert_eq!(Keep::new(f32::NAN, 0.0, 10.0, 10.0, 600.0, 800.0), None);
        assert_eq!(Keep::new(0.0, 0.0, 10.0, 10.0, 0.0, 800.0), None);
    }
}
