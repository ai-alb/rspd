//! Geometry of an added box turned about its top left corner (v9.37). Page points, y down, so a positive turn goes
//! clockwise on the screen. Pure code.

/// `p` turned by `turn` radians about `about`.
pub fn spin(about: (f64, f64), turn: f64, p: (f64, f64)) -> (f64, f64) {
    let ((s, c), x, y) = (turn.sin_cos(), p.0 - about.0, p.1 - about.1);
    (about.0 + c * x - s * y, about.1 + s * x + c * y)
}

/// Corners of a `w` x `h` box at `at`: top left, top right, bottom right, bottom left.
pub fn corners(at: (f64, f64), turn: f64, w: f64, h: f64) -> [(f64, f64); 4] {
    [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|p| spin(at, turn, (at.0 + p.0, at.1 + p.1)))
}

/// Is page point `p` inside the box?
pub fn inside(at: (f64, f64), turn: f64, w: f64, h: f64, p: (f64, f64)) -> bool {
    let q = spin(at, -turn, p);
    q.0 >= at.0 && q.0 <= at.0 + w && q.1 >= at.1 && q.1 <= at.1 + h
}

/// The centre of the box.
pub fn centre(at: (f64, f64), turn: f64, w: f64, h: f64) -> (f64, f64) {
    spin(at, turn, (at.0 + w / 2.0, at.1 + h / 2.0))
}

/// The top left corner that puts the centre of the box, turned by `turn`, at `c`.
pub fn corner_for(c: (f64, f64), turn: f64, w: f64, h: f64) -> (f64, f64) {
    let off = spin((0.0, 0.0), turn, (w / 2.0, h / 2.0));
    (c.0 - off.0, c.1 - off.1)
}

/// `at` moved so that the whole turned box lies on a `page` (width, height). A box larger than the page starts at its
/// left or top edge.
pub fn keep_on(at: (f64, f64), turn: f64, w: f64, h: f64, page: (f64, f64)) -> (f64, f64) {
    let q = corners(at, turn, w, h);
    let shift = |lo: f64, hi: f64, max: f64| if lo < 0.0 || hi - lo > max { -lo } else { (max - hi).min(0.0) };
    let x = q.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.0), a.1.max(p.0)));
    let y = q.iter().fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.1), a.1.max(p.1)));
    (at.0 + shift(x.0, x.1, page.0), at.1 + shift(y.0, y.1, page.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
    }

    #[test]
    fn turning_keeps_the_centre() {
        let c = centre((10.0, 20.0), 0.3, 80.0, 14.0);
        let at = corner_for(c, 1.9, 80.0, 14.0);
        assert!(near(centre(at, 1.9, 80.0, 14.0), c));
    }

    #[test]
    fn a_box_stays_on_the_page() {
        let page = (100.0, 200.0);
        assert!(near(keep_on((-5.0, 195.0), 0.0, 20.0, 10.0, page), (0.0, 190.0)));
        assert!(near(keep_on((90.0, 50.0), 0.0, 20.0, 10.0, page), (80.0, 50.0)));
        assert!(near(keep_on((30.0, 50.0), 0.0, 20.0, 10.0, page), (30.0, 50.0)));
        assert!(near(keep_on((30.0, 50.0), 0.0, 120.0, 10.0, page), (0.0, 50.0)));
    }

    #[test]
    fn quarter_turn_hit_test() {
        let q = std::f64::consts::FRAC_PI_2;
        assert!(near(corners((0.0, 0.0), q, 10.0, 2.0)[1], (0.0, 10.0)));
        assert!(inside((0.0, 0.0), q, 10.0, 2.0, (-1.0, 5.0)));
        assert!(!inside((0.0, 0.0), q, 10.0, 2.0, (5.0, 1.0)));
    }
}
