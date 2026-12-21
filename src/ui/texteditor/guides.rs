//! Alignment guides (v9.52): a dragged box snaps to the edges and centre of the other boxes and of the page.

use eframe::egui::{self, pos2, vec2, Color32, Id, LayerId, Order, Pos2, Rect, Stroke, Vec2};

/// How close (screen points) an edge must come to snap.
const SNAP: f32 = 6.0;

/// The box around four corners.
pub(super) fn around(q: [Pos2; 4]) -> Rect {
    q.into_iter().skip(1).fold(Rect::from_min_max(q[0], q[0]), |r, p| r.union(Rect::from_min_max(p, p)))
}

/// The shortest move that puts one of `mine` on one of `theirs`, with the line it lands on and the rect that gave it.
fn best(mine: [f32; 3], theirs: impl Iterator<Item = ([f32; 3], Rect)>) -> Option<(f32, f32, Rect)> {
    let mut found: Option<(f32, f32, Rect)> = None;
    for (lines, r) in theirs {
        for line in lines {
            for m in mine {
                let d = line - m;
                if d.abs() <= SNAP && found.is_none_or(|f| d.abs() < f.0.abs()) {
                    found = Some((d, line, r));
                }
            }
        }
    }
    found
}

/// The extra move that aligns `moving` with one of `others`; draws the guide lines. `free` = the axes it may move on.
pub(super) fn snap(ctx: &egui::Context, moving: Rect, others: &[Rect], free: (bool, bool)) -> Vec2 {
    let xs = |r: Rect| [r.left(), r.center().x, r.right()];
    let ys = |r: Rect| [r.top(), r.center().y, r.bottom()];
    let x = free.0.then(|| best(xs(moving), others.iter().map(|&r| (xs(r), r)))).flatten();
    let y = free.1.then(|| best(ys(moving), others.iter().map(|&r| (ys(r), r)))).flatten();
    let d = vec2(x.map_or(0.0, |f| f.0), y.map_or(0.0, |f| f.0));
    let at = moving.translate(d);
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("textedit_guides")));
    let pen = Stroke::new(1.0, Color32::from_rgb(235, 64, 120));
    if let Some((_, line, r)) = x {
        painter.line_segment([pos2(line, at.top().min(r.top())), pos2(line, at.bottom().max(r.bottom()))], pen);
    }
    if let Some((_, line, r)) = y {
        painter.line_segment([pos2(at.left().min(r.left()), line), pos2(at.right().max(r.right()), line)], pen);
    }
    d
}
