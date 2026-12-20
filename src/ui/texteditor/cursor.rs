//! Pointer shapes of the text tool (v7.2). The resize arrow follows the corner's diagonal in the box's own frame, turned
//! with the box (a wide box has diagonal corners too: the old centre-to-corner angle gave a flat arrow). egui has no
//! "rotate" pointer, so the turn handle hides the system pointer and draws one (a circular arrow) at the pointer.

use super::*;

/// Index of the corner of `g` nearest to `p`.
pub(super) fn nearest(g: &([Pos2; 4], Pos2), p: Pos2) -> usize {
    (0..4).min_by(|a, b| g.0[*a].distance(p).total_cmp(&g.0[*b].distance(p))).unwrap_or(0)
}

/// The resize arrow of corner `k` (0 top left, 1 top right, 2 bottom right, 3 bottom left) of a box with corners `q`.
/// The corner's diagonal in the box is 45 degrees off its top edge; the edge's angle on the screen is added and the sum
/// goes to the nearest of the four arrows the system has (horizontal, down-right, vertical, up-right).
pub(super) fn corner_icon(q: &[Pos2; 4], k: usize) -> CursorIcon {
    let top = q[1] - q[0];
    let edge = top.y.atan2(top.x).to_degrees();
    let diagonal = if k % 2 == 0 { 45.0 } else { -45.0 };
    let a = (edge + diagonal).rem_euclid(180.0);
    match ((a / 45.0).round() as i32).rem_euclid(4) {
        0 => CursorIcon::ResizeHorizontal,
        1 => CursorIcon::ResizeNwSe,
        2 => CursorIcon::ResizeVertical,
        _ => CursorIcon::ResizeNeSw,
    }
}

/// Hides the system pointer and draws the turn pointer at `at`: a circular arrow, white with a dark edge.
pub(super) fn rotate(ctx: &egui::Context, at: Pos2) {
    ctx.set_cursor_icon(CursorIcon::None);
    let painter = ctx.layer_painter(egui::LayerId::new(Order::Tooltip, Id::unique("text turn pointer")));
    const R: f32 = 8.0;
    const STEPS: usize = 24;
    let on = |deg: f32| {
        let a = deg.to_radians();
        at + vec2(a.cos(), a.sin()) * R
    };
    let arc: Vec<Pos2> = (0..=STEPS).map(|k| on(-40.0 + 280.0 * k as f32 / STEPS as f32)).collect();
    painter.add(Shape::line(arc.clone(), Stroke::new(4.5, Color32::from_black_alpha(230))));
    painter.add(Shape::line(arc, Stroke::new(2.0, Color32::WHITE)));
    // the arrow head at the end of the arc, pointing along it (clockwise on the screen)
    let a = 240.0_f32.to_radians();
    let (end, along, out) = (on(240.0), vec2(-a.sin(), a.cos()), vec2(a.cos(), a.sin()));
    let head = vec![end + along * 6.5, end + out * 4.5, end - out * 4.5];
    painter.add(Shape::convex_polygon(head, Color32::WHITE, Stroke::new(1.2, Color32::from_black_alpha(230))));
}
