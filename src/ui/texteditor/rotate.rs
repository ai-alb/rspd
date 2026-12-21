//! Added boxes on the screen: outline, hit test, the rotate handle on top of the picked one (v9.37) and its corner
//! handles (v9.41), as Acrobat.

use super::turnbox;
use super::*;

/// The rotate handle or a corner handle in hand.
#[derive(Clone, Copy)]
pub(super) struct Spin {
    pub k: usize,
    centre: (f64, f64),
    /// Angle of the pointer and turn of the box at the press.
    start: f64,
    turn: f64,
    /// A corner is in hand: the box is resized, not turned.
    pub grow: Option<Grow>,
}

#[derive(Clone, Copy)]
pub(super) struct Grow {
    pub corner: usize,
    /// Distance of the pointer from the centre, size and width of the box at the press.
    from: f64,
    size: f64,
    width: f64,
}

/// Letter sizes a box can be resized to, points (as the size field of the panel).
const SIZES: (f64, f64) = (4.0, 400.0);

/// Moves `n` back onto the page shown by `v`.
pub(super) fn keep_on(n: &mut NewBox, v: &View) {
    let (w, h) = size(n);
    n.at = turnbox::keep_on(n.at, n.turn, w, h, (f64::from(v.w_pt), f64::from(v.h_pt)));
}

/// Width and height of an added box in points (lines as the words field showed them).
fn size(n: &NewBox) -> (f64, f64) {
    (n.width, n.rows.max(1) as f64 * n.size * 1.2)
}

/// Corners of added box `n` on the screen.
pub(super) fn quad(n: &NewBox, v: &View) -> [Pos2; 4] {
    let (w, h) = size(n);
    turnbox::corners(n.at, n.turn, w, h).map(|p| v.screen(p))
}

/// Does screen point `p` lie in added box `n`?
pub(super) fn has(n: &NewBox, v: &View, p: Pos2) -> bool {
    let (w, h) = size(n);
    turnbox::inside(n.at, n.turn, w, h, v.point(p))
}

/// Where the rotate handle is, and the middle of the top edge it stands on.
fn handle(n: &NewBox, v: &View) -> (Pos2, Pos2) {
    let q = quad(n, v);
    let (top, mid) = (q[0].lerp(q[1], 0.5), q[0].lerp(q[2], 0.5));
    (top + (top - mid).normalized() * TURN_OFFSET, top)
}

pub(super) fn draw(painter: &egui::Painter, over: &egui::Painter, n: &NewBox, on: bool, handles: bool, v: &View) {
    let green = Color32::from_rgb(0x20, 0xa0, 0x50);
    let q = quad(n, v);
    if on {
        painter.add(Shape::convex_polygon(q.to_vec(), green.gamma_multiply(0.2), Stroke::NONE));
    }
    for k in 0..4 {
        painter.line_segment([q[k], q[(k + 1) % 4]], Stroke::new(if on { 2.0 } else { 1.0 }, green));
    }
    if on && handles {
        let (turn, top) = handle(n, v);
        over.line_segment([top, turn], Stroke::new(1.0, theme::ACCENT));
        over.circle(turn, HANDLE * 0.6, Color32::WHITE, Stroke::new(1.0, theme::ACCENT));
        for c in q {
            over.rect(Rect::from_center_size(c, vec2(HANDLE, HANDLE)), 2.0, Color32::WHITE, Stroke::new(1.0, theme::ACCENT), StrokeKind::Outside);
        }
    }
}

impl TextEdit {
    /// Is `p` on the rotate handle of the picked added box?
    pub(super) fn on_turn(&self, v: &View, p: Pos2) -> bool {
        self.typing.is_none() && !self.black && !self.reds.on && self.pick_new.and_then(|k| self.added.get(k)).is_some_and(|n| handle(n, v).0.distance(p) <= GRAB)
    }

    /// The corner handle of the picked added box at `p`.
    pub(super) fn on_corner(&self, v: &View, p: Pos2) -> Option<usize> {
        let n = self.pick_new.and_then(|k| self.added.get(k)).filter(|_| self.typing.is_none() && !self.black && !self.reds.on)?;
        let q = quad(n, v);
        (0..4).filter(|&c| q[c].distance(p) <= GRAB).min_by(|a, b| q[*a].distance(p).total_cmp(&q[*b].distance(p)))
    }

    /// Takes a corner handle when the press at `p` is on one.
    pub(super) fn take_corner(&mut self, v: &View, p: Pos2) -> bool {
        let Some(corner) = self.on_corner(v, p) else { return false };
        let Some((k, n)) = self.pick_new.and_then(|k| self.added.get(k).map(|n| (k, n))) else { return false };
        let (w, h) = size(n);
        let (centre, q) = (turnbox::centre(n.at, n.turn, w, h), v.point(p));
        let grow = Grow { corner, from: (q.0 - centre.0).hypot(q.1 - centre.1), size: n.size, width: n.width };
        self.spin = Some(Spin { k, centre, start: 0.0, turn: n.turn, grow: Some(grow) });
        true
    }

    /// Takes the handle when the press at `p` is on it.
    pub(super) fn take_turn(&mut self, v: &View, p: Pos2) -> bool {
        if !self.on_turn(v, p) {
            return false;
        }
        let Some((k, n)) = self.pick_new.and_then(|k| self.added.get(k).map(|n| (k, n))) else { return false };
        let (w, h) = size(n);
        let (centre, q) = (turnbox::centre(n.at, n.turn, w, h), v.point(p));
        self.spin = Some(Spin { k, centre, start: (q.1 - centre.1).atan2(q.0 - centre.0), turn: n.turn, grow: None });
        true
    }

    /// Turns or resizes the box with the pointer, about its centre. Shift: turn in steps of 15 degrees.
    pub(super) fn turn_to(&mut self, v: &View, p: Pos2, shift: bool) {
        let Some(s) = self.spin else { return };
        let Some(n) = self.added.get_mut(s.k) else { return };
        let q = v.point(p);
        if let Some(g) = s.grow {
            if g.from > 1e-6 && g.size > 0.0 {
                let f = ((q.0 - s.centre.0).hypot(q.1 - s.centre.1) / g.from).clamp((SIZES.0 / g.size).min(1.0), (SIZES.1 / g.size).max(1.0));
                (n.size, n.width) = (g.size * f, g.width * f);
                let (w, h) = size(n);
                n.at = turnbox::corner_for(s.centre, n.turn, w, h);
                keep_on(n, v);
            }
            return;
        }
        let mut turn = s.turn + ((q.1 - s.centre.1).atan2(q.0 - s.centre.0) - s.start);
        if shift {
            let step = SNAP_DEG.to_radians();
            turn = (turn / step).round() * step;
        } else {
            turn = magnet(turn);
        }
        let (w, h) = size(n);
        n.turn = wrap(turn);
        n.at = turnbox::corner_for(s.centre, n.turn, w, h);
        keep_on(n, v);
    }
}
