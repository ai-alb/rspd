//! Pose of a text box (E2d): move, uniform scale and turn about the box centre, and the matrix of a `BoxEdit` that holds
//! it. Pure, unit tests. Device space: points from the top left of the page as turned, y down, so a positive turn goes
//! clockwise on the screen.

use super::apply::Mat;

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

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Pose = Pose { dx: 0.0, dy: 0.0, scale: 1.0, turn: 0.0 };

    #[test]
    fn plain_move_is_a_shift() {
        let m = matrix((100.0, 50.0), &Pose { dx: 7.0, dy: -3.0, ..NONE });
        assert_eq!(m, [1.0, 0.0, 0.0, 1.0, 7.0, -3.0]);
    }
}
