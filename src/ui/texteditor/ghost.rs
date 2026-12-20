//! No lag while a box is moved, scaled or turned (v7.2, design.md "v7.2"). The picture of the page is made on other
//! threads and comes late, so while a gesture goes on it is not asked for again. Instead the part of the old picture
//! where the box was is cut out (as a textured quad: same picture, new corners) and drawn at the box's new place over a
//! paper-white patch that hides the old place. When the picture with the finished edit is ready the ghost is dropped.

use super::*;
use crate::thumbs::Thumb;

/// A box whose text is drawn from the old picture: its matrix as that picture shows it.
#[derive(Clone, Copy)]
pub(super) struct Ghost {
    pub i: usize,
    pub t0: Mat,
}

impl TextEdit {
    /// Notes that box `i` is being changed (`t0` = its matrix now). A box that already has a ghost keeps the first one:
    /// the picture still shows it there. `ok` = false: no ghost (see `ghostable`), the picture is asked for again while the
    /// drag goes on.
    pub(super) fn hold(&mut self, i: usize, t0: Mat, ok: bool) {
        if ok && !self.ghosts.iter().any(|g| g.i == i) {
            self.ghosts.push(Ghost { i, t0 });
        }
    }
}

/// A ghost cuts the box out of the old picture and hides the old place with a white patch: right on plain paper, wrong
/// over a picture (the picture's background would move with the text and a white hole would be left). Not for a picture
/// itself, nor for a box that overlaps one: those are drawn again from new pictures while the drag goes on (v7.9).
pub(super) fn ghostable(found: &Found, b: &TextBox) -> bool {
    let over = |o: &TextBox| o.x0 < b.x1 && b.x0 < o.x1 && o.y0 < b.y1 && b.y0 < o.y1;
    !super::picks::is_pic(b) && !found.boxes.iter().any(|o| super::picks::is_pic(o) && over(o))
}

/// Draws the ghost of box `b`, now under matrix `now`.
pub(super) fn draw(painter: &egui::Painter, pic: Thumb, b: &TextBox, g: &Ghost, now: &Mat, v: &View) {
    let (r, pad) = (bounds(b, v), v.pad());
    let local = [(r[0] - pad, r[1] - pad), (r[2] + pad, r[1] - pad), (r[2] + pad, r[3] + pad), (r[0] - pad, r[3] + pad)];
    paint(painter, pic, local.map(|p| textedit::map(&g.t0, p)), local.map(|p| textedit::map(now, p)), v);
}

/// An added box that is being moved: where it stood in the picture that is on the screen (v8.2).
#[derive(Clone, Copy)]
pub(super) struct GhostNew {
    pub k: usize,
    pub at: (f64, f64),
}

impl TextEdit {
    /// Notes that added box `k`, now at `at`, is being moved. The first place is kept (the picture shows it there).
    pub(super) fn hold_new(&mut self, k: usize, at: (f64, f64)) {
        if !self.ghost_new.iter().any(|g| g.k == k) {
            self.ghost_new.push(GhostNew { k, at });
        }
    }
}

/// Lines of an added box with wrapping counted by a guess (0.6 em a letter): too many is better than too few, the part of
/// the picture that is cut out must hold all of the text.
fn rows(n: &NewBox) -> f64 {
    let em = (n.size * 0.6).max(1.0);
    n.text.lines().map(|l| (l.chars().count() as f64 * em / n.width.max(1.0)).ceil().max(1.0)).sum::<f64>().max(1.0)
}

/// Draws the ghost of added box `n`: the part of the old picture where it stood, now at `n.at`.
pub(super) fn draw_new(painter: &egui::Painter, pic: Thumb, n: &NewBox, g: &GhostNew, v: &View) {
    let pad = v.pad();
    let (w, h) = (n.width, rows(n) * n.size * 1.2);
    let local = [(-pad, -pad), (w + pad, -pad), (w + pad, h + pad), (-pad, h + pad)];
    paint(painter, pic, local.map(|p| (g.at.0 + p.0, g.at.1 + p.1)), local.map(|p| (n.at.0 + p.0, n.at.1 + p.1)), v);
}

/// A white patch over `from` (page points) and the old picture's part there drawn at `to`.
fn paint(painter: &egui::Painter, pic: Thumb, from: [(f64, f64); 4], to: [(f64, f64); 4], v: &View) {
    painter.add(Shape::convex_polygon(from.map(|p| v.screen(p)).to_vec(), Color32::WHITE, Stroke::NONE));
    let mut mesh = egui::Mesh::with_texture(pic.tex);
    for (dest, p) in to.into_iter().zip(from) {
        let uv = pos2((p.0 / f64::from(v.w_pt.max(1.0))) as f32, (p.1 / f64::from(v.h_pt.max(1.0))) as f32);
        mesh.vertices.push(egui::epaint::Vertex { pos: v.screen(dest), uv, color: Color32::WHITE });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(Shape::mesh(mesh));
}
