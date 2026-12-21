//! Links under black boxes (redaction R5b, design.md "R5"): a link whose box meets a black box is left out of the file,
//! its address (a mail address, a web address) may hold the words the box hides. Pure.

use super::apply::Redact;

/// True when the link box `rect` (x0, y0, x1, y1 in the user space of the page, any corner order) meets a box of `rects`
/// (device points, from the top left of the page as turned). `init` = the page's user space to device matrix (six numbers
/// of an affine). Fail closed: a `rect` that is not four finite numbers, or a bad matrix, counts as a hit.
pub fn meets(init: &[f64; 6], rect: &[f64], rects: &[Redact]) -> bool {
    if rects.is_empty() {
        return false;
    }
    if rect.len() != 4 || !rect.iter().chain(init.iter()).all(|v| v.is_finite()) {
        return true;
    }
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for (x, y) in [(rect[0], rect[1]), (rect[2], rect[1]), (rect[0], rect[3]), (rect[2], rect[3])] {
        let (dx, dy) = (init[0] * x + init[2] * y + init[4], init[1] * x + init[3] * y + init[5]);
        x0 = x0.min(dx);
        y0 = y0.min(dy);
        x1 = x1.max(dx);
        y1 = y1.max(dy);
    }
    rects.iter().any(|r| x0 < r.at.0 + r.w && x1 > r.at.0 && y0 < r.at.1 + r.h && y1 > r.at.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A4 page 595 x 842, y turned down: device y = 842 - user y.
    const INIT: [f64; 6] = [1.0, 0.0, 0.0, -1.0, 0.0, 842.0];

    fn red(x: f64, y: f64, w: f64, h: f64) -> Redact {
        Redact { at: (x, y), w, h, white: false }
    }

    #[test]
    fn link_inside_overlapping_and_away() {
        // link at user y 700..712 = device y 130..142
        let link = [100.0, 700.0, 180.0, 712.0];
        assert!(meets(&INIT, &link, &[red(90.0, 120.0, 100.0, 30.0)]));
        assert!(meets(&INIT, &link, &[red(170.0, 135.0, 50.0, 50.0)]));
        assert!(!meets(&INIT, &link, &[red(90.0, 300.0, 100.0, 30.0)]));
        assert!(!meets(&INIT, &link, &[red(200.0, 120.0, 50.0, 30.0)]));
    }

    #[test]
    fn corner_order_does_not_matter() {
        let link = [180.0, 712.0, 100.0, 700.0];
        assert!(meets(&INIT, &link, &[red(90.0, 120.0, 100.0, 30.0)]));
    }

    #[test]
    fn no_boxes_no_hit_and_bad_input_fails_closed() {
        let link = [100.0, 700.0, 180.0, 712.0];
        assert!(!meets(&INIT, &link, &[]));
        assert!(!meets(&INIT, &[], &[]));
        let r = [red(0.0, 0.0, 1.0, 1.0)];
        assert!(meets(&INIT, &[], &r));
        assert!(meets(&INIT, &[1.0, 2.0, 3.0], &r));
        assert!(meets(&INIT, &[1.0, 2.0, f64::NAN, 4.0], &r));
        assert!(meets(&[f64::NAN, 0.0, 0.0, 1.0, 0.0, 0.0], &link, &r));
    }

    #[test]
    fn turned_page_matrix() {
        // page turned 90 degrees: device x = user y, device y = user x
        let init = [0.0, 1.0, 1.0, 0.0, 0.0, 0.0];
        let link = [100.0, 700.0, 180.0, 712.0];
        assert!(meets(&init, &link, &[red(695.0, 105.0, 10.0, 10.0)]));
        assert!(!meets(&init, &link, &[red(100.0, 700.0, 10.0, 10.0)]));
    }
}
