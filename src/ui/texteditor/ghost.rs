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
    /// the picture still shows it there.
    pub(super) fn hold(&mut self, i: usize, t0: Mat) {
        if !self.ghosts.iter().any(|g| g.i == i) {
            self.ghosts.push(Ghost { i, t0 });
        }
    }
}

/// Draws the ghost of box `b`, now under matrix `now`.
pub(super) fn draw(painter: &egui::Painter, pic: Thumb, b: &TextBox, g: &Ghost, now: &Mat, v: &View) {
    let (r, pad) = (bounds(b, v), v.pad());
    let local = [(r[0] - pad, r[1] - pad), (r[2] + pad, r[1] - pad), (r[2] + pad, r[3] + pad), (r[0] - pad, r[3] + pad)];
    let from = local.map(|p| textedit::map(&g.t0, p));
    let to = local.map(|p| v.screen(textedit::map(now, p)));
    painter.add(Shape::convex_polygon(from.map(|p| v.screen(p)).to_vec(), Color32::WHITE, Stroke::NONE));
    let mut mesh = egui::Mesh::with_texture(pic.tex);
    for (pos, p) in to.into_iter().zip(from) {
        let uv = pos2((p.0 / f64::from(v.w_pt.max(1.0))) as f32, (p.1 / f64::from(v.h_pt.max(1.0))) as f32);
        mesh.vertices.push(egui::epaint::Vertex { pos, uv, color: Color32::WHITE });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(Shape::mesh(mesh));
}
