//! No lag while a box is moved, scaled or turned (v9.36, design.md "Drag layers"). On the press two pictures are asked for:
//! the page with the box and without it. When both are there, the page without the box is shown and the box is drawn over
//! it by the graphics card, with no render per frame. The layer stays until the picture of the finished edit has come.
//! While it is shown the box lies above everything else.

use eframe::egui::{ColorImage, TextureHandle, TextureOptions};

use super::history::{fresh_page, Snap};
use super::turnbox;
use super::unmix::{unmix, Layer};
use super::*;
use crate::thumbs::Thumb;

/// The box in hand.
#[derive(Clone, PartialEq)]
enum Target {
    /// A box or picture of the page, by its calls.
    Found(Vec<usize>),
    /// An added box, by its place in the list.
    Added(usize),
}

#[derive(Clone)]
struct Cut {
    tex: TextureHandle,
    /// Corners in page points, where the box was at the press.
    quad: [(f64, f64); 4],
}

#[derive(Clone)]
pub(super) struct Layers {
    target: Target,
    /// The state with the box at its home place: any other change makes the layers out of date.
    shape: Snap,
    with: Arc<Page>,
    without: Arc<Page>,
    /// Width both pictures are made at, set on the first ask.
    width: Option<u32>,
    t0: Mat,
    at0: (f64, f64),
    turn0: f64,
    /// Letter size of an added box at the press.
    size0: f64,
    cut: Option<Cut>,
    /// The whole page, when added boxes lie on a page object that is moved: they are left out of `with` and `without`
    /// (their letters cannot be cut out of the object) and drawn on top from this.
    top: Option<Arc<Page>>,
    over: Option<Cut>,
    /// Where the box can be, page points (left, top, right, bottom); `None` = anywhere. The two pictures are made by two
    /// routes when the page had no edits, so a stray pixel far away must not move with the box.
    region: Option<[f64; 4]>,
    /// Nothing to cut (a picture failed, or the box cannot be seen): the live picture goes on.
    dead: bool,
}

/// `s` with the box of `target` taken back to its home place.
fn shape(s: &Snap, target: &Target) -> Snap {
    let mut s = s.clone();
    match target {
        Target::Found(calls) => {
            if let Some(k) = slot(&s.edits, calls) {
                s.edits[k].t = textedit::IDENTITY;
                if s.edits[k].keep && s.edits[k].text.is_none() {
                    s.edits.remove(k);
                }
            }
        }
        Target::Added(k) => {
            if let Some(n) = s.added.get_mut(*k) {
                n.at = (0.0, 0.0);
                n.turn = 0.0;
                // size and width may change together (a corner drag): only their ratio is compared
                n.width = (n.width / n.size * 1e6).round() / 1e6;
                n.size = 0.0;
            }
        }
    }
    s
}

/// The cut pixels as a texture, with their corners in page points (`scale` = points per pixel).
fn texture(ctx: &egui::Context, name: &str, l: &Layer, scale: (f64, f64)) -> Cut {
    let [x, y, cw, ch] = l.at;
    let tex = ctx.load_texture(name, ColorImage::from_rgba_unmultiplied([cw, ch], &l.rgba), TextureOptions::LINEAR);
    let (x0, y0, x1, y1) = (x as f64 * scale.0, y as f64 * scale.1, (x + cw) as f64 * scale.0, (y + ch) as f64 * scale.1);
    Cut { tex, quad: [(x0, y0), (x1, y0), (x1, y1), (x0, y1)] }
}

/// Draws `cut` with each corner put on the screen by `at`.
fn paint(painter: &egui::Painter, cut: &Cut, at: impl Fn((f64, f64)) -> Pos2) {
    let mut mesh = egui::Mesh::with_texture(cut.tex.id());
    for (k, p) in cut.quad.into_iter().enumerate() {
        let uv = [pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)][k];
        mesh.vertices.push(egui::epaint::Vertex { pos: at(p), uv, color: Color32::WHITE });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(Shape::mesh(mesh));
}

impl Layers {
    /// The pictures still to be made.
    pub fn pages(&mut self, width: u32) -> Vec<(Arc<Page>, u32)> {
        if self.cut.is_some() || self.dead {
            return Vec::new();
        }
        let width = *self.width.get_or_insert(width);
        [Some(&self.with), Some(&self.without), self.top.as_ref()].into_iter().flatten().map(|p| (p.clone(), width)).collect()
    }

    /// Keys of the pictures whose pixels are needed.
    pub fn pixel_keys(&self) -> Vec<u64> {
        if self.cut.is_some() || self.dead {
            Vec::new()
        } else {
            [Some(&self.with), Some(&self.without), self.top.as_ref()].into_iter().flatten().map(|p| p.key).collect()
        }
    }

    /// Key of the background picture.
    pub fn back_key(&self) -> u64 {
        self.without.key
    }

    pub fn ready(&self) -> bool {
        self.cut.is_some()
    }

    /// The background to show, when the box can be drawn over it.
    pub fn back(&self, thumbs: &mut Thumbs) -> Option<Thumb> {
        self.cut.as_ref().and_then(|_| thumbs.get(self.without.key))
    }

    /// Cuts the box out once both pictures are there. `w_pt`, `h_pt` = page size in points.
    pub fn build(&mut self, ctx: &egui::Context, thumbs: &Thumbs, w_pt: f32, h_pt: f32) {
        if self.cut.is_some() || self.dead {
            return;
        }
        if thumbs.failed(self.with.key) || thumbs.failed(self.without.key) || self.top.as_ref().is_some_and(|t| thumbs.failed(t.key)) {
            self.dead = true;
            return;
        }
        let (Some(a), Some(b)) = (thumbs.pixels(self.with.key), thumbs.pixels(self.without.key)) else { return };
        let (px, py) = (f64::from(a.w) / f64::from(w_pt.max(1.0)), f64::from(a.h) / f64::from(h_pt.max(1.0)));
        let clip = self.region.map_or([0, 0, a.w as usize, a.h as usize], |r| [(r[0] * px).floor().max(0.0) as usize, (r[1] * py).floor().max(0.0) as usize, (r[2] * px).ceil().max(0.0) as usize, (r[3] * py).ceil().max(0.0) as usize]);
        let Some(l) = unmix(&a.rgba, &b.rgba, a.w as usize, a.h as usize, clip).filter(|_| (a.w, a.h) == (b.w, b.h)) else {
            self.dead = true;
            return;
        };
        let (pw, ph) = (f64::from(w_pt), f64::from(h_pt));
        let over = match &self.top {
            None => None,
            Some(t) => {
                let Some(t) = thumbs.pixels(t.key) else { return };
                // nothing differs = the added boxes do not show at all
                unmix(&t.rgba, &a.rgba, a.w as usize, a.h as usize, [0, 0, a.w as usize, a.h as usize]).filter(|_| (t.w, t.h) == (a.w, a.h)).map(|o| texture(ctx, "drag top", &o, (pw / f64::from(a.w), ph / f64::from(a.h))))
            }
        };
        self.over = over;
        self.cut = Some(texture(ctx, "drag layer", &l, (pw / f64::from(a.w), ph / f64::from(a.h))));
    }

    /// The box at the pose it has in `now`.
    pub fn draw(&self, painter: &egui::Painter, now: &Snap, v: &View) {
        let Some(cut) = &self.cut else { return };
        let moved = |p: (f64, f64)| match &self.target {
            Target::Found(calls) => textedit::unmap(&self.t0, p).map_or(p, |q| textedit::map(&matrix_of(&now.edits, calls), q)),
            Target::Added(k) => now.added.get(*k).map_or(p, |n| {
                let q = turnbox::spin(self.at0, n.turn - self.turn0, p);
                let s = if self.size0 > 0.0 { n.size / self.size0 } else { 1.0 };
                (n.at.0 + (q.0 - self.at0.0) * s, n.at.1 + (q.1 - self.at0.1) * s)
            }),
        };
        paint(painter, cut, |p| v.screen(moved(p)));
        if let Some(over) = &self.over {
            paint(painter, over, |p| v.screen(p));
        }
    }

    /// False when something other than the place of the box has changed.
    pub fn fits(&self, now: &Snap) -> bool {
        shape(now, &self.target) == self.shape
    }
}

impl TextEdit {
    /// Called on the press, before the box moves.
    pub(super) fn lift(&mut self, plain: &Arc<Page>, found: &Found, v: &View) {
        let mut region = None;
        let target = if let Some(i) = self.grip.map(|g| g.i).or(self.drag) {
            let Some(b) = found.boxes.get(i) else { return };
            // changed words can run past the box they came from: no limit then
            if slot(&self.edits, &b.calls).is_none_or(|k| self.edits[k].text.is_none()) {
                let (r, t) = (shown(&self.edits, b, v), matrix_of(&self.edits, &b.calls));
                let q = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])].map(|p| textedit::map(&t, p));
                // room for letters that reach out of their box
                let m = 4.0;
                region = Some(q.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, p| [a[0].min(p.0 - m), a[1].min(p.1 - m), a[2].max(p.0 + m), a[3].max(p.1 + m)]));
            }
            Target::Found(b.calls.clone())
        } else if let Some(k) = self.spin.map(|s| s.k).or(self.drag_new) {
            Target::Added(k)
        } else {
            return;
        };
        let now = self.snap();
        // the same box taken again before its picture came: the layers still hold
        if self.layers.as_ref().is_some_and(|l| l.target == target && !l.dead && l.fits(&now)) {
            return;
        }
        self.layers = None;
        let mut rest = now.clone();
        let (mut t0, mut at0, mut turn0) = (textedit::IDENTITY, (0.0, 0.0), 0.0);
        let mut size0 = 0.0;
        match &target {
            Target::Found(calls) => {
                t0 = matrix_of(&now.edits, calls);
                remove_box(&mut rest.edits, calls);
            }
            Target::Added(k) => {
                // a box that also erases old picture pixels keeps the live picture: the erased patch must not move
                let Some(n) = now.added.get(*k).filter(|n| n.erase.is_none()) else { return };
                (at0, turn0, size0) = (n.at, n.turn, n.size);
                rest.added.remove(*k);
            }
        }
        let shape = shape(&now, &target);
        let mut with = now.clone();
        let mut top = None;
        if matches!(target, Target::Found(_)) && !now.added.is_empty() {
            top = Some(fresh_page(plain, &now));
            with.added.clear();
            rest.added.clear();
        }
        self.layers = Some(Layers { top, over: None, target, shape, with: fresh_page(plain, &with), without: fresh_page(plain, &rest), width: None, t0, at0, turn0, size0, cut: None, region, dead: false });
    }
}
