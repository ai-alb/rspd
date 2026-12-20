//! Where a source page sits on a page of another size or straightened (moved out of `copier.rs`, which was at its
//! 500 line limit; no change of behaviour).

use hayro_syntax::page::{Page, Rotation};

use super::pdf::{page_dims, resizes, Options};
use crate::model::keep::Keep;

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
    /// The page is put on a page of another size (`Options.fit_pdf`); false = only turned about its middle (`UserUnit` stays).
    pub(super) resized: bool,
    pub(super) m: [f64; 6],
    /// The crop box inside the media box: x, y, width, height.
    pub(super) bx: [f64; 4],
}

impl Place {
    pub(super) fn point(&self, x: f64, y: f64) -> (f64, f64) {
        (self.m[0] * x + self.m[2] * y + self.m[4], self.m[1] * x + self.m[3] * y + self.m[5])
    }
}

/// `Ok(None)` when the pages keep their size and are not straightened or cropped (option off, a picture-fit size, or a page
/// without a usable box). `skew` = straightening turn in degrees, clockwise, about the middle of the shown page (0 = none).
/// `keep` = the part of the page that stays (I12, hide mode): the page box shrinks to it and the rest is clipped, the content
/// outside stays in the file. `Err` only when `keep` cannot be used (never dropped silently).
pub fn place(page: &Page<'_>, own: u16, o: &Options, skew: f32, keep: Option<&Keep>) -> Result<Option<Place>, String> {
    let resized = resizes(o);
    let skew = if skew.is_finite() { skew } else { 0.0 };
    if !resized && skew == 0.0 && keep.is_none() {
        return Ok(None);
    }
    let b = page.intersected_crop_box();
    let (mut x0, mut y0, mut bw, mut bh) = (b.x0, b.y0, b.width(), b.height());
    if !(bw > 0.001 && bh > 0.001 && bw < 1e7 && bh < 1e7 && x0.abs() < 1e7 && y0.abs() < 1e7) {
        return if keep.is_some() { Err("The page has no usable size to crop.".to_owned()) } else { Ok(None) };
    }
    if let Some(k) = keep {
        let part = k.user_box([x0, y0, bw, bh], degrees(page.rotation())).ok_or_else(|| "The cropped part of the page is empty.".to_owned())?;
        [x0, y0, bw, bh] = part;
    }
    let t = (degrees(page.rotation()) + i32::from(own)).rem_euclid(360);
    let (vw, vh) = if t == 90 || t == 270 { (bh, bw) } else { (bw, bh) };
    let (pw, ph, margin) = if resized { page_dims(vw as f32, vh as f32, o) } else { (vw as f32, vh as f32, 0.0) };
    let (pw, ph, margin) = (f64::from(pw), f64::from(ph), f64::from(margin));
    // the scale does not depend on `UserUnit`: it only scales the page size, which cancels out
    let k = ((pw - 2.0 * margin) / vw).min((ph - 2.0 * margin) / vh);
    if !(k > 0.0 && k.is_finite()) {
        return if keep.is_some() { Err("The cropped part of the page has no usable size.".to_owned()) } else { Ok(None) };
    }
    let [a, b2, c, d, e, f] = match t {
        90 => [0.0, -1.0, 1.0, 0.0, -y0, bw + x0],
        180 => [-1.0, 0.0, 0.0, -1.0, bw + x0, bh + y0],
        270 => [0.0, 1.0, -1.0, 0.0, bh + y0, -x0],
        _ => [1.0, 0.0, 0.0, 1.0, -x0, -y0],
    };
    let mut m = [a * k, b2 * k, c * k, d * k, e * k + (pw - vw * k) / 2.0, f * k + (ph - vh * k) / 2.0];
    if skew != 0.0 {
        m = turn_about(m, f64::from(skew), pw / 2.0, ph / 2.0);
    }
    Ok(Some(Place { w: pw as f32, h: ph as f32, resized, m, bx: [x0, y0, bw, bh] }))
}

/// The matrix `m` followed by a clockwise turn of `deg` degrees about (`cx`, `cy`) (PDF y points up, so clockwise is
/// `[cos, -sin, sin, cos]`).
fn turn_about(m: [f64; 6], deg: f64, cx: f64, cy: f64) -> [f64; 6] {
    let (sn, cs) = deg.to_radians().sin_cos();
    let (ex, fy) = (m[4] - cx, m[5] - cy);
    [cs * m[0] + sn * m[1], -sn * m[0] + cs * m[1], cs * m[2] + sn * m[3], -sn * m[2] + cs * m[3], cs * ex + sn * fy + cx, -sn * ex + cs * fy + cy]
}

#[cfg(test)]
mod tests {
    use super::turn_about;

    fn at(m: [f64; 6], x: f64, y: f64) -> (f64, f64) {
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }

    #[test]
    fn turn_is_clockwise_about_the_middle() {
        let id = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let m = turn_about(id, 90.0, 50.0, 50.0);
        // the middle stays, the right middle goes to the bottom middle, the top middle to the right middle
        let (x, y) = at(m, 50.0, 50.0);
        assert!((x - 50.0).abs() < 1e-9 && (y - 50.0).abs() < 1e-9);
        let (x, y) = at(m, 100.0, 50.0);
        assert!((x - 50.0).abs() < 1e-9 && y.abs() < 1e-9);
        let (x, y) = at(m, 50.0, 100.0);
        assert!((x - 100.0).abs() < 1e-9 && (y - 50.0).abs() < 1e-9);
    }

    #[test]
    fn turn_follows_an_earlier_matrix() {
        // shifted by (10, 0) first, then turned 180 about (50, 50): (0, 0) -> (10, 0) -> (90, 100)
        let m = turn_about([1.0, 0.0, 0.0, 1.0, 10.0, 0.0], 180.0, 50.0, 50.0);
        let (x, y) = at(m, 0.0, 0.0);
        assert!((x - 90.0).abs() < 1e-9 && (y - 100.0).abs() < 1e-9);
    }
}
