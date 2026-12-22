//! Where a source page sits on a page of another size (moved out of `copier.rs`, which was at its
//! 500 line limit; no change of behaviour).

use hayro_syntax::page::{Page, Rotation};

use super::pdf::{page_dims, resizes, Options};

pub(super) fn degrees(r: Rotation) -> i32 {
    match r {
        Rotation::None => 0,
        Rotation::Horizontal => 90,
        Rotation::Flipped => 180,
        Rotation::FlippedHorizontal => 270,
    }
}

/// Where a source page sits on a page of another size (`Options.fit_pdf`): the page box, and the matrix that takes
/// the crop box of the source, turned by the page rotation and the own turn, onto it (centred, as large as the margins
/// allow). Hypothesis proven by rendering in a sandbox (`research.md` s55b).
pub struct Place {
    pub(super) w: f32,
    pub(super) h: f32,
    pub(super) m: [f64; 6],
    /// The crop box inside the media box: x, y, width, height.
    pub(super) bx: [f64; 4],
}

impl Place {
    pub(super) fn point(&self, x: f64, y: f64) -> (f64, f64) {
        (self.m[0] * x + self.m[2] * y + self.m[4], self.m[1] * x + self.m[3] * y + self.m[5])
    }
}

/// `None` when the pages keep their size (option off, a picture-fit size, or a page without a usable box).
pub fn place(page: &Page<'_>, own: u16, o: &Options) -> Option<Place> {
    if !resizes(o) {
        return None;
    }
    let b = page.intersected_crop_box();
    let (x0, y0, bw, bh) = (b.x0, b.y0, b.width(), b.height());
    if !(bw > 0.001 && bh > 0.001 && bw < 1e7 && bh < 1e7 && x0.abs() < 1e7 && y0.abs() < 1e7) {
        return None;
    }
    let t = (degrees(page.rotation()) + i32::from(own)).rem_euclid(360);
    let (vw, vh) = if t == 90 || t == 270 { (bh, bw) } else { (bw, bh) };
    let (pw, ph, margin) = page_dims(vw as f32, vh as f32, o);
    let (pw, ph, margin) = (f64::from(pw), f64::from(ph), f64::from(margin));
    // the scale does not depend on `UserUnit`: it only scales the page size, which cancels out
    let k = ((pw - 2.0 * margin) / vw).min((ph - 2.0 * margin) / vh);
    if !(k > 0.0 && k.is_finite()) {
        return None;
    }
    let [a, b2, c, d, e, f] = match t {
        90 => [0.0, -1.0, 1.0, 0.0, -y0, bw + x0],
        180 => [-1.0, 0.0, 0.0, -1.0, bw + x0, bh + y0],
        270 => [0.0, 1.0, -1.0, 0.0, bh + y0, -x0],
        _ => [1.0, 0.0, 0.0, 1.0, -x0, -y0],
    };
    let m = [a * k, b2 * k, c * k, d * k, e * k + (pw - vw * k) / 2.0, f * k + (ph - vh * k) / 2.0];
    Some(Place { w: pw as f32, h: ph as f32, m, bx: [x0, y0, bw, bh] })
}
