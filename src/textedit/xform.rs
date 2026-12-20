//! Pose of a text box (E2d): move, uniform scale and turn about the box centre, and the matrix of a `BoxEdit` that holds
//! it. Pure, unit tests. Device space: points from the top left of the page as turned, y down, so a positive turn goes
//! clockwise on the screen.

use super::apply::{inv, Mat};

/// The identity matrix: the box is where the page has it.
pub const IDENTITY: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// What was done to a box. The scale and the turn are about the box centre; `dx`, `dy` move the centre (points).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub dx: f64,
    pub dy: f64,
    pub scale: f64,
    /// Radians, clockwise on the screen.
    pub turn: f64,
}

/// The matrix of `p` for a box whose centre is `c`.
pub fn matrix(c: (f64, f64), p: &Pose) -> Mat {
    let (sin, cos) = p.turn.sin_cos();
    let (a, b) = (p.scale * cos, p.scale * sin);
    let (cc, d) = (-b, a);
    [a, b, cc, d, c.0 + p.dx - (a * c.0 + cc * c.1), c.1 + p.dy - (b * c.0 + d * c.1)]
}

/// The pose of matrix `m` (made by `matrix`, or any move, uniform scale and turn) for a box whose centre is `c`.
pub fn pose(c: (f64, f64), m: &Mat) -> Pose {
    let (x, y) = map(m, c);
    Pose { dx: x - c.0, dy: y - c.1, scale: m[0].hypot(m[1]), turn: m[1].atan2(m[0]) }
}

/// Where point `p` goes.
pub fn map(m: &Mat, p: (f64, f64)) -> (f64, f64) {
    (m[0] * p.0 + m[2] * p.1 + m[4], m[1] * p.0 + m[3] * p.1 + m[5])
}

/// The point that goes to `p`, `None` when the matrix has no inverse.
pub fn unmap(m: &Mat, p: (f64, f64)) -> Option<(f64, f64)> {
    inv(m).map(|i| map(&i, p))
}

/// True when the matrix changes nothing that shows (less than 0.01 pt, 0.0001 in the scale).
pub fn is_identity(m: &Mat) -> bool {
    (m[0] - 1.0).abs() < 1e-4 && m[1].abs() < 1e-4 && m[2].abs() < 1e-4 && (m[3] - 1.0).abs() < 1e-4 && m[4].abs() < 0.01 && m[5].abs() < 0.01
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Pose = Pose { dx: 0.0, dy: 0.0, scale: 1.0, turn: 0.0 };

    #[test]
    fn plain_move_is_a_shift() {
        let m = matrix((100.0, 50.0), &Pose { dx: 7.0, dy: -3.0, ..NONE });
        assert_eq!(m, [1.0, 0.0, 0.0, 1.0, 7.0, -3.0]);
    }

    #[test]
    fn centre_stays_put_when_turned_and_scaled() {
        let c = (120.0, 80.0);
        let m = matrix(c, &Pose { dx: 0.0, dy: 0.0, scale: 2.0, turn: 0.7 });
        let (x, y) = map(&m, c);
        assert!((x - c.0).abs() < 1e-9 && (y - c.1).abs() < 1e-9);
    }

    #[test]
    fn centre_follows_the_move() {
        let c = (120.0, 80.0);
        let m = matrix(c, &Pose { dx: 10.0, dy: 5.0, scale: 0.5, turn: -1.1 });
        let (x, y) = map(&m, c);
        assert!((x - 130.0).abs() < 1e-9 && (y - 85.0).abs() < 1e-9);
    }

    #[test]
    fn quarter_turn_is_clockwise_on_screen() {
        // a point right of the centre goes below it (y grows downwards)
        let m = matrix((0.0, 0.0), &Pose { turn: std::f64::consts::FRAC_PI_2, ..NONE });
        let (x, y) = map(&m, (10.0, 0.0));
        assert!(x.abs() < 1e-9 && (y - 10.0).abs() < 1e-9);
    }

    #[test]
    fn pose_reads_back() {
        let c = (33.0, 71.0);
        let p = Pose { dx: -4.0, dy: 9.5, scale: 1.8, turn: 0.4 };
        let q = pose(c, &matrix(c, &p));
        assert!((q.dx - p.dx).abs() < 1e-9 && (q.dy - p.dy).abs() < 1e-9 && (q.scale - p.scale).abs() < 1e-9 && (q.turn - p.turn).abs() < 1e-9);
    }

    #[test]
    fn unmap_undoes_map() {
        let m = matrix((10.0, 20.0), &Pose { dx: 3.0, dy: 4.0, scale: 1.5, turn: 2.0 });
        let p = map(&m, (5.0, 6.0));
        let (x, y) = unmap(&m, p).unwrap();
        assert!((x - 5.0).abs() < 1e-9 && (y - 6.0).abs() < 1e-9);
    }

    #[test]
    fn identity_test() {
        assert!(is_identity(&IDENTITY));
        assert!(is_identity(&matrix((5.0, 5.0), &NONE)));
        assert!(!is_identity(&matrix((5.0, 5.0), &Pose { dx: 0.5, ..NONE })));
        assert!(!is_identity(&matrix((5.0, 5.0), &Pose { turn: 0.01, ..NONE })));
    }
}
