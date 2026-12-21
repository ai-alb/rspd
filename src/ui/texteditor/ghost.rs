//! No lag while a box is moved, scaled or turned (v7.2, design.md "v7.2"; text only since v8.3). The picture of the page is
//! made on other threads and comes late, so while a gesture goes on it is not asked for again. Instead the glyphs of the
//! box are cut out of the old picture (pixels that differ from the paper colour around them, nothing else), drawn at the
//! box's new place, and the glyphs at the old place are painted over with the paper colour. The background (lines, fills)
//! does not move and is not hidden. When the picture with the finished edit is ready the ghost is dropped.

use super::*;
use crate::thumbs::Pixels;
use eframe::egui::{ColorImage, TextureHandle, TextureOptions};

/// Glyphs cut out of a picture: two small textures for the same rectangle.
#[derive(Clone)]
pub(super) struct Cut {
    /// The rectangle in page points: x0, y0, x1, y1.
    rect: [f64; 4],
    /// The glyphs, transparent elsewhere.
    text: TextureHandle,
    /// The paper colour where the glyphs were (a little wider than they are).
    erase: TextureHandle,
}

/// A box whose text is drawn from the old picture: its matrix as that picture shows it.
#[derive(Clone)]
pub(super) struct Ghost {
    pub i: usize,
    pub t0: Mat,
    cut: Cut,
    /// Made from the page with and without the box (`cut_diff`): no background is copied or whited out.
    exact: bool,
}

/// An exact ghost on its way (v9.33): the page without the box is being rendered (`b`); `a` = the picture on the screen.
#[derive(Clone)]
pub(super) struct Pend {
    pub i: usize,
    pub a: u64,
    pub b: Arc<Page>,
    t0: Mat,
    /// The box with its padding under `t0`, page points.
    quad: [(f64, f64); 4],
}

impl TextEdit {
    /// Notes that box `i` is being changed (`t0` = its matrix now). A box that already has a ghost keeps the first one:
    /// the picture still shows it there. No ghost when `ok` is false (see `ghostable`) or the glyphs cannot be cut out
    /// (no pixels, a busy background): the picture is asked for again while the drag goes on.
    pub(super) fn hold(&mut self, ctx: &egui::Context, px: Option<&Pixels>, found: &Found, b: &TextBox, i: usize, t0: Mat, ok: bool, v: &View) {
        if !ok || self.ghosts.iter().any(|g| g.i == i) {
            return;
        }
        // a picture object (v9.32): its own footprint on the page, copied whole, drawn at the new pose; the old place keeps
        // the old picture until the new one is ready
        if super::picks::is_pic(b) {
            let Some(p) = b.calls.first().and_then(|c| found.pics.iter().find(|p| p.n + super::picks::BASE == *c)) else { return };
            let foot = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)].map(|u| textedit::map(&t0, textedit::map(&p.dev, u)));
            if let Some(cut) = px.and_then(|px| cut_solid(ctx, px, foot, v)) {
                self.ghosts.push(Ghost { i, t0, cut, exact: false });
            }
            return;
        }
        let (r, pad) = (bounds(b, v), v.pad());
        let local = [(r[0] - pad, r[1] - pad), (r[2] + pad, r[1] - pad), (r[2] + pad, r[3] + pad), (r[0] - pad, r[3] + pad)];
        // only what lies in the boxes of the glyphs can be ink: a fill or a line beside the text is not cut out with it
        let mask: Vec<[(f64, f64); 4]> = b
            .calls
            .iter()
            .filter_map(|c| found.calls.get(*c))
            .flat_map(|c| c.glyphs.iter())
            .map(|g| [(g.rect[0], g.rect[1]), (g.rect[2], g.rect[1]), (g.rect[2], g.rect[3]), (g.rect[0], g.rect[3])].map(|p| textedit::map(&t0, p)))
            .collect();
        if let Some(cut) = px.and_then(|px| cut_out(ctx, px, local.map(|p| textedit::map(&t0, p)), &mask, v)) {
            self.ghosts.push(Ghost { i, t0, cut, exact: false });
        }
    }
}

impl TextEdit {
    /// Asks for the page without box `b` (everything else as now). When it is rendered, `upgrade` cuts the box out as the
    /// difference of the two pictures: exactly its pixels (text or picture object), and the old place is painted with what the
    /// page showed there without it (lines, fills, pictures stay). `a` = key of the picture on the screen.
    pub(super) fn prepare(&mut self, plain: &Arc<Page>, b: &TextBox, i: usize, t0: Mat, v: &View) {
        if self.pend.iter().any(|p| p.i == i) || self.ghosts.iter().any(|g| g.i == i && g.exact) {
            return;
        }
        let mut edits = self.edits.clone();
        super::remove_box(&mut edits, &b.calls);
        let Some(page) = super::history::page_with(plain, &edits, &self.added, &self.reds.list) else { return };
        let (r, pad) = (bounds(b, v), v.pad());
        let local = [(r[0] - pad, r[1] - pad), (r[2] + pad, r[1] - pad), (r[2] + pad, r[3] + pad), (r[0] - pad, r[3] + pad)];
        self.pend.push(Pend { i, a: self.live.good_key(), b: page, t0, quad: local.map(|p| textedit::map(&t0, p)) });
    }

    /// Makes the exact ghosts whose two pictures are ready. A page that failed to render is given up (the quick ghost stays).
    pub(super) fn upgrade(&mut self, ctx: &egui::Context, thumbs: &Thumbs, v: &View) {
        for p in std::mem::take(&mut self.pend) {
            if thumbs.failed(p.b.key) {
                continue;
            }
            match (thumbs.pixels(p.a), thumbs.pixels(p.b.key)) {
                (Some(a), Some(b)) => {
                    if let Some(cut) = cut_diff(ctx, &a, &b, p.quad, v) {
                        self.ghosts.retain(|g| g.i != p.i);
                        self.ghosts.push(Ghost { i: p.i, t0: p.t0, cut, exact: true });
                    }
                }
                _ => self.pend.push(p),
            }
        }
    }
}

/// The pixels that differ between picture `a` (with the box) and `b` (without it) inside `quad` (page points): the box as
/// `text` (opaque), and the `b` pixels around them (2 px wider) as `erase`, to paint over the old place. `None` when the two
/// differ in size or nothing differs.
fn cut_diff(ctx: &egui::Context, a: &Pixels, b: &Pixels, quad: [(f64, f64); 4], v: &View) -> Option<Cut> {
    if (a.w, a.h) != (b.w, b.h) {
        return None;
    }
    let (w, h) = (a.w as usize, a.h as usize);
    if w == 0 || h == 0 || a.rgba.len() != w * h * 4 || b.rgba.len() != w * h * 4 {
        return None;
    }
    let (sx, sy) = (w as f64 / f64::from(v.w_pt.max(1.0)), h as f64 / f64::from(v.h_pt.max(1.0)));
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for p in quad {
        if !(p.0.is_finite() && p.1.is_finite()) {
            return None;
        }
        lo = (lo.0.min(p.0 * sx), lo.1.min(p.1 * sy));
        hi = (hi.0.max(p.0 * sx), hi.1.max(p.1 * sy));
    }
    let x0 = lo.0.floor().clamp(0.0, w as f64) as usize;
    let y0 = lo.1.floor().clamp(0.0, h as f64) as usize;
    let x1 = hi.0.ceil().clamp(0.0, w as f64) as usize;
    let y1 = hi.1.ceil().clamp(0.0, h as f64) as usize;
    if x1 <= x0 + 1 || y1 <= y0 + 1 || ((x1 - x0) * (y1 - y0)) as u64 > MAX_AREA {
        return None;
    }
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut mask = vec![false; cw * ch];
    let mut any = false;
    for y in y0..y1 {
        for x in x0..x1 {
            let k = (y * w + x) * 4;
            let d = (0..3).map(|c| (i32::from(a.rgba[k + c]) - i32::from(b.rgba[k + c])).abs()).max().unwrap_or(0);
            if d >= 3 {
                mask[(y - y0) * cw + (x - x0)] = true;
                any = true;
            }
        }
    }
    if !any {
        return None;
    }
    // 2 px wider for the paint-over: the soft edge of the old glyphs is gone too
    let mut wide = mask.clone();
    for _ in 0..2 {
        let prev = wide.clone();
        for y in 0..ch {
            for x in 0..cw {
                let on = |xx: usize, yy: usize| prev[yy * cw + xx];
                wide[y * cw + x] = prev[y * cw + x] || (x > 0 && on(x - 1, y)) || (x + 1 < cw && on(x + 1, y)) || (y > 0 && on(x, y - 1)) || (y + 1 < ch && on(x, y + 1));
            }
        }
    }
    let (mut text, mut erase) = (Vec::with_capacity(cw * ch * 4), Vec::with_capacity(cw * ch * 4));
    for y in y0..y1 {
        for x in x0..x1 {
            let k = (y * w + x) * 4;
            let i = (y - y0) * cw + (x - x0);
            if mask[i] {
                text.extend_from_slice(&[a.rgba[k], a.rgba[k + 1], a.rgba[k + 2], 255]);
            } else {
                text.extend_from_slice(&[0, 0, 0, 0]);
            }
            if wide[i] {
                erase.extend_from_slice(&[b.rgba[k], b.rgba[k + 1], b.rgba[k + 2], 255]);
            } else {
                erase.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    let make = |name: &str, rgba: &[u8]| ctx.load_texture(name, ColorImage::from_rgba_unmultiplied([cw, ch], rgba), TextureOptions::LINEAR);
    Some(Cut { rect: [x0 as f64 / sx, y0 as f64 / sy, x1 as f64 / sx, y1 as f64 / sy], text: make("ghost diff text", &text), erase: make("ghost diff erase", &erase) })
}

/// A ghost cuts the glyphs of a text box out of the old picture; a picture object has its footprint copied (`cut_solid`).
/// Not for a text box that overlaps a picture: that one is drawn again from new pictures while the drag goes on (v7.9).
pub(super) fn ghostable(found: &Found, b: &TextBox) -> bool {
    let over = |o: &TextBox| o.x0 < b.x1 && b.x0 < o.x1 && o.y0 < b.y1 && b.y0 < o.y1;
    super::picks::is_pic(b) || !found.boxes.iter().any(|o| super::picks::is_pic(o) && over(o))
}

/// Draws the ghost of box `b`, now under matrix `now`.
pub(super) fn draw(painter: &egui::Painter, g: &Ghost, now: &Mat, v: &View) {
    let r = g.cut.rect;
    let old = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])];
    let new = old.map(|p| textedit::unmap(&g.t0, p).map_or(p, |q| textedit::map(now, q)));
    paint(painter, &g.cut, old, new, v);
}

/// An added box that is being moved: where it stood in the picture that is on the screen (v8.2).
#[derive(Clone)]
pub(super) struct GhostNew {
    pub k: usize,
    pub at: (f64, f64),
    cut: Cut,
}

impl TextEdit {
    /// Notes that added box `k`, now at `at`, is being moved. The first place is kept (the picture shows it there).
    pub(super) fn hold_new(&mut self, ctx: &egui::Context, px: Option<&Pixels>, k: usize, at: (f64, f64), v: &View) {
        if self.ghost_new.iter().any(|g| g.k == k) {
            return;
        }
        let Some(n) = self.added.get(k) else { return };
        let pad = v.pad();
        let (w, h) = (n.width, rows(n) * n.size * 1.2);
        let from = [(-pad, -pad), (w + pad, -pad), (w + pad, h + pad), (-pad, h + pad)].map(|p| (at.0 + p.0, at.1 + p.1));
        if let Some(cut) = px.and_then(|px| cut_out(ctx, px, from, &[], v)) {
            self.ghost_new.push(GhostNew { k, at, cut });
        }
    }
}

/// Lines of an added box with wrapping counted by a guess (0.6 em a letter): too many is better than too few, the part of
/// the picture that is cut out must hold all of the text.
fn rows(n: &NewBox) -> f64 {
    let em = (n.size * 0.6).max(1.0);
    n.text.lines().map(|l| (l.chars().count() as f64 * em / n.width.max(1.0)).ceil().max(1.0)).sum::<f64>().max(1.0)
}

/// Draws the ghost of added box `n`: the glyphs of the old picture where it stood, now at `n.at`.
pub(super) fn draw_new(painter: &egui::Painter, n: &NewBox, g: &GhostNew, v: &View) {
    let r = g.cut.rect;
    let old = [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])];
    let (dx, dy) = (n.at.0 - g.at.0, n.at.1 - g.at.1);
    paint(painter, &g.cut, old, old.map(|p| (p.0 + dx, p.1 + dy)), v);
}

/// The paper colour painted over the old glyphs at `old`, then the glyphs at `new`.
fn paint(painter: &egui::Painter, cut: &Cut, old: [(f64, f64); 4], new: [(f64, f64); 4], v: &View) {
    for (tex, at) in [(&cut.erase, old), (&cut.text, new)] {
        let mut mesh = egui::Mesh::with_texture(tex.id());
        for (k, p) in at.into_iter().enumerate() {
            let uv = [pos2(0.0, 0.0), pos2(1.0, 0.0), pos2(1.0, 1.0), pos2(0.0, 1.0)][k];
            mesh.vertices.push(egui::epaint::Vertex { pos: v.screen(p), uv, color: Color32::WHITE });
        }
        mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
        painter.add(Shape::mesh(mesh));
    }
}

/// Is `p` in the convex quadrilateral `q` (either winding)?
fn in_quad(q: &[(f64, f64); 4], p: (f64, f64)) -> bool {
    let mut sign = 0.0_f64;
    for k in 0..4 {
        let (a, b) = (q[k], q[(k + 1) % 4]);
        let c = (b.0 - a.0) * (p.1 - a.1) - (b.1 - a.1) * (p.0 - a.0);
        if c == 0.0 {
            continue;
        }
        if sign == 0.0 {
            sign = c;
        } else if sign * c < 0.0 {
            return false;
        }
    }
    true
}

/// Copies the pixels inside the quadrilateral `quad` (page points, the footprint of a picture object) out of `px`: opaque
/// inside, transparent outside. The `erase` texture is empty (the old place is not painted over).
fn cut_solid(ctx: &egui::Context, px: &Pixels, quad: [(f64, f64); 4], v: &View) -> Option<Cut> {
    let (w, h) = (px.w as usize, px.h as usize);
    if w == 0 || h == 0 || px.rgba.len() != w * h * 4 {
        return None;
    }
    let (sx, sy) = (w as f64 / f64::from(v.w_pt.max(1.0)), h as f64 / f64::from(v.h_pt.max(1.0)));
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for p in quad {
        if !(p.0.is_finite() && p.1.is_finite()) {
            return None;
        }
        lo = (lo.0.min(p.0 * sx), lo.1.min(p.1 * sy));
        hi = (hi.0.max(p.0 * sx), hi.1.max(p.1 * sy));
    }
    let x0 = lo.0.floor().clamp(0.0, w as f64) as usize;
    let y0 = lo.1.floor().clamp(0.0, h as f64) as usize;
    let x1 = hi.0.ceil().clamp(0.0, w as f64) as usize;
    let y1 = hi.1.ceil().clamp(0.0, h as f64) as usize;
    if x1 <= x0 + 1 || y1 <= y0 + 1 || ((x1 - x0) * (y1 - y0)) as u64 > MAX_AREA {
        return None;
    }
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut rgba = Vec::with_capacity(cw * ch * 4);
    for y in y0..y1 {
        for x in x0..x1 {
            if in_quad(&quad, ((x as f64 + 0.5) / sx, (y as f64 + 0.5) / sy)) {
                let k = (y * w + x) * 4;
                rgba.extend_from_slice(&[px.rgba[k], px.rgba[k + 1], px.rgba[k + 2], 255]);
            } else {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    let make = |name: &str, size: [usize; 2], data: &[u8]| ctx.load_texture(name, ColorImage::from_rgba_unmultiplied(size, data), TextureOptions::LINEAR);
    Some(Cut { rect: [x0 as f64 / sx, y0 as f64 / sy, x1 as f64 / sx, y1 as f64 / sy], text: make("ghost pic", [cw, ch], &rgba), erase: make("ghost none", [1, 1], &[0, 0, 0, 0]) })
}

/// Smallest difference from the paper colour that counts as glyph, and the difference that counts as full ink.
const MIN_DIFF: i32 = 14;
const FULL_DIFF: i32 = 200;
/// More than this share of the rectangle differing from its border colour = busy background: no ghost.
const BUSY: f64 = 0.6;
/// Largest rectangle cut out, in pixels.
const MAX_AREA: u64 = 16_000_000;

/// Cuts the glyphs out of the rectangle that `from` (page points) covers in `px`. With `mask` (the boxes of the glyphs, page
/// points) only pixels inside them can be ink and the paper colour is the commonest colour inside them (a fill behind the text
/// is paper then, and is not copied). `None` when the rectangle is empty or
/// huge, or its background is not one plain colour.
fn cut_out(ctx: &egui::Context, px: &Pixels, from: [(f64, f64); 4], mask: &[[(f64, f64); 4]], v: &View) -> Option<Cut> {
    let (w, h) = (px.w as usize, px.h as usize);
    if w == 0 || h == 0 || px.rgba.len() != w * h * 4 {
        return None;
    }
    let (sx, sy) = (w as f64 / f64::from(v.w_pt.max(1.0)), h as f64 / f64::from(v.h_pt.max(1.0)));
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (f64::MIN, f64::MIN));
    for p in from {
        lo = (lo.0.min(p.0 * sx), lo.1.min(p.1 * sy));
        hi = (hi.0.max(p.0 * sx), hi.1.max(p.1 * sy));
    }
    let x0 = lo.0.floor().clamp(0.0, w as f64) as usize;
    let y0 = lo.1.floor().clamp(0.0, h as f64) as usize;
    let x1 = hi.0.ceil().clamp(0.0, w as f64) as usize;
    let y1 = hi.1.ceil().clamp(0.0, h as f64) as usize;
    if x1 <= x0 + 1 || y1 <= y0 + 1 || ((x1 - x0) * (y1 - y0)) as u64 > MAX_AREA {
        return None;
    }
    let at = |x: usize, y: usize| -> [i32; 3] {
        let k = (y * w + x) * 4;
        [i32::from(px.rgba[k]), i32::from(px.rgba[k + 1]), i32::from(px.rgba[k + 2])]
    };
    let (cw, ch) = (x1 - x0, y1 - y0);
    let mut inside = vec![mask.is_empty(); cw * ch];
    for q in mask {
        let xs = q.iter().map(|p| p.0 * sx);
        let ys = q.iter().map(|p| p.1 * sy);
        let (qx0, qx1) = (xs.clone().fold(f64::MAX, f64::min).floor().max(x0 as f64) as usize, xs.fold(f64::MIN, f64::max).ceil().min(x1 as f64) as usize);
        let (qy0, qy1) = (ys.clone().fold(f64::MAX, f64::min).floor().max(y0 as f64) as usize, ys.fold(f64::MIN, f64::max).ceil().min(y1 as f64) as usize);
        for y in qy0..qy1 {
            for x in qx0..qx1 {
                if in_quad(q, ((x as f64 + 0.5) / sx, (y as f64 + 0.5) / sy)) {
                    inside[(y - y0) * cw + (x - x0)] = true;
                }
            }
        }
    }
    // the paper colour: the commonest colour on the border of the rectangle (with a mask: inside the glyph boxes)
    let mut votes: std::collections::HashMap<[i32; 3], (u32, [i64; 3])> = std::collections::HashMap::new();
    let mut vote = |c: [i32; 3]| {
        let e = votes.entry([c[0] >> 3, c[1] >> 3, c[2] >> 3]).or_insert((0, [0; 3]));
        e.0 += 1;
        for k in 0..3 {
            e.1[k] += i64::from(c[k]);
        }
    };
    if mask.is_empty() {
        for x in x0..x1 {
            vote(at(x, y0));
            vote(at(x, y1 - 1));
        }
        for y in y0..y1 {
            vote(at(x0, y));
            vote(at(x1 - 1, y));
        }
    } else {
        for y in y0..y1 {
            for x in x0..x1 {
                if inside[(y - y0) * cw + (x - x0)] {
                    vote(at(x, y));
                }
            }
        }
    }
    let (n, sum) = votes.values().max_by_key(|e| e.0).map(|e| (i64::from(e.0), e.1))?;
    let bg = [(sum[0] / n) as i32, (sum[1] / n) as i32, (sum[2] / n) as i32];
    let mut text = Vec::with_capacity(cw * ch * 4);
    let mut erase = Vec::with_capacity(cw * ch * 4);
    let mut ink = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let c = at(x, y);
            let d = (c[0] - bg[0]).abs().max((c[1] - bg[1]).abs()).max((c[2] - bg[2]).abs());
            let a = if d < MIN_DIFF || !inside[(y - y0) * cw + (x - x0)] { 0 } else { (d * 255 / FULL_DIFF).min(255) };
            if a > 0 {
                ink += 1;
            }
            // colour of the glyph without the paper that shows through its soft edge
            let un = |k: usize| (bg[k] + (c[k] - bg[k]) * 255 / a.max(1)).clamp(0, 255) as u8;
            if a > 0 {
                text.extend_from_slice(&[un(0), un(1), un(2), a as u8]);
                erase.extend_from_slice(&[bg[0] as u8, bg[1] as u8, bg[2] as u8, (a * 2).min(255) as u8]);
            } else {
                text.extend_from_slice(&[0, 0, 0, 0]);
                erase.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    if ink as f64 > BUSY * (cw * ch) as f64 {
        return None;
    }
    let make = |name: &str, rgba: &[u8]| ctx.load_texture(name, ColorImage::from_rgba_unmultiplied([cw, ch], rgba), TextureOptions::LINEAR);
    Some(Cut { rect: [x0 as f64 / sx, y0 as f64 / sy, x1 as f64 / sx, y1 as f64 / sy], text: make("ghost text", &text), erase: make("ghost erase", &erase) })
}
