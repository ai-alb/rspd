//! Added boxes on the screen: outline, hit test and the rotate handle on top of the picked one (v9.37, as Acrobat).

use super::turnbox;
use super::*;

/// The rotate handle in hand.
#[derive(Clone, Copy)]
pub(super) struct Spin {
    pub k: usize,
    centre: (f64, f64),
    /// Angle of the pointer and turn of the box at the press.
    start: f64,
    turn: f64,
}

/// Width and height of an added box in points (lines counted by the line breaks of its words, wrapping not counted).
fn size(n: &NewBox) -> (f64, f64) {
    (n.width, n.text.lines().count().max(1) as f64 * n.size * 1.2)
}

/// Corners of added box `n` on the screen.
fn quad(n: &NewBox, v: &View) -> [Pos2; 4] {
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
    }
}

impl TextEdit {
    /// Is `p` on the rotate handle of the picked added box?
    pub(super) fn on_turn(&self, v: &View, p: Pos2) -> bool {
        !self.black && !self.reds.on && self.pick_new.and_then(|k| self.added.get(k)).is_some_and(|n| handle(n, v).0.distance(p) <= GRAB)
    }

    /// Takes the handle when the press at `p` is on it.
    pub(super) fn take_turn(&mut self, v: &View, p: Pos2) -> bool {
        if !self.on_turn(v, p) {
            return false;
        }
        let Some((k, n)) = self.pick_new.and_then(|k| self.added.get(k).map(|n| (k, n))) else { return false };
        let (w, h) = size(n);
        let (centre, q) = (turnbox::centre(n.at, n.turn, w, h), v.point(p));
        self.spin = Some(Spin { k, centre, start: (q.1 - centre.1).atan2(q.0 - centre.0), turn: n.turn });
        true
    }

    /// Turns the box with the pointer, about its centre. Shift: steps of 15 degrees.
    pub(super) fn turn_to(&mut self, v: &View, p: Pos2, shift: bool) {
        let Some(s) = self.spin else { return };
        let Some(n) = self.added.get_mut(s.k) else { return };
        let q = v.point(p);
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
    }
}
