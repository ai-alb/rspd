//! A sharp picture of the part of a PDF page that is on screen (s129), for zooms where the one page bitmap
//! (`thumbs.rs`, longest side `MAX_SIDE`) is too small. One render at a time on its own thread; the last picture is
//! drawn where it belongs until the next one is ready. Places are kept as fractions of the unturned page.

use std::sync::{Arc, Mutex, MutexGuard};

use eframe::egui::{self, pos2, Color32, ColorImage, Pos2, Rect, TextureHandle, TextureOptions};
use hayro::hayro_interpret::util::TransformExt;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::kurbo::Affine;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::{Pixmap, RasterizerSettings, RenderContext, Resources, TargetInit};
use hayro::{render_into, RenderCache, RenderSettings};

use crate::model::page::{Page, PageSrc};
use crate::model::source::SourceKind;
use crate::thumbs::MAX_SIDE;

/// Longest side of one sharp picture.
const TILE_SIDE: f32 = 4096.0;

/// What one picture shows: the page, the pixels a point gets, and x, y, width, height in pixels of the whole page.
#[derive(Clone, Copy, PartialEq)]
struct Want {
    key: u64,
    scale: f32,
    px: [u32; 4],
}

struct Tile {
    want: Want,
    /// The same place as fractions of the page.
    part: Rect,
    tex: TextureHandle,
}

#[derive(Default)]
struct State {
    tile: Option<Tile>,
    busy: bool,
    /// The last render that failed: not tried again.
    failed: Option<Want>,
}

#[derive(Clone, Default)]
pub struct Sharp {
    state: Arc<Mutex<State>>,
}

fn lock(m: &Mutex<State>) -> MutexGuard<'_, State> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Screen point of the page point (`u`, `v`), both 0 to 1, when the page box `image` shows it turned by `rot`.
fn to_screen(image: Rect, rot: u16, u: f32, v: f32) -> Pos2 {
    let (s, t) = match rot % 360 {
        90 => (1.0 - v, u),
        180 => (1.0 - u, 1.0 - v),
        270 => (v, 1.0 - u),
        _ => (u, v),
    };
    pos2(image.left() + s * image.width(), image.top() + t * image.height())
}

/// The reverse: the part of the unturned page (fractions) that the screen rect `seen` shows.
fn to_page(image: Rect, rot: u16, seen: Rect) -> Rect {
    let one = |p: Pos2| {
        let s = (p.x - image.left()) / image.width().max(1.0);
        let t = (p.y - image.top()) / image.height().max(1.0);
        match rot % 360 {
            90 => pos2(t, 1.0 - s),
            180 => pos2(1.0 - s, 1.0 - t),
            270 => pos2(1.0 - t, s),
            _ => pos2(s, t),
        }
    };
    Rect::from_two_pos(one(seen.min), one(seen.max))
}

/// Start and length in pixels of one side of a picture: `lo` to `hi` (fractions) of `full` pixels, cut to `TILE_SIDE`
/// around the middle of the part seen.
fn span(lo: f32, hi: f32, seen_mid: f32, full: f32) -> (u32, u32) {
    let mut a = (lo * full).floor().max(0.0);
    let mut b = (hi * full).ceil().min(full.floor());
    if b - a > TILE_SIDE {
        a = (seen_mid * full - TILE_SIDE / 2.0).floor().min(b - TILE_SIDE).max(a);
        b = a + TILE_SIDE;
    }
    (a as u32, (b - a).max(1.0) as u32)
}

impl Sharp {
    /// Draws the sharp part over the page bitmap, and starts a render when the view has moved off it. `image` = the
    /// whole page on screen (turned), `area` = the room it is seen in. Pictures and blank pages: nothing.
    pub fn draw(&self, ctx: &egui::Context, painter: &egui::Painter, page: &Arc<Page>, rot: u16, image: Rect, area: Rect) {
        let PageSrc::Pdf { source, index } = &page.src else { return };
        let SourceKind::Pdf { pdf, .. } = &source.kind else { return };
        let Some((rw, rh)) = pdf.pages().get(*index).map(|p| p.render_dimensions()) else { return };
        let mut state = lock(&self.state);
        let unturned_w = if rot % 180 == 90 { image.height() } else { image.width() };
        let scale = unturned_w * ctx.pixels_per_point() / rw.max(1.0);
        let (full_w, full_h) = (rw * scale, rh * scale);
        let seen = image.intersect(area);
        // the page bitmap is sharp enough: give the memory back
        if !(full_w.max(full_h) > MAX_SIDE && seen.is_positive()) {
            state.tile = None;
            return;
        }
        if let Some(tile) = state.tile.as_ref().filter(|t| t.want.key == page.key) {
            let p = tile.part;
            let corners = [(p.left(), p.top(), 0.0, 0.0), (p.right(), p.top(), 1.0, 0.0), (p.right(), p.bottom(), 1.0, 1.0), (p.left(), p.bottom(), 0.0, 1.0)];
            let mut mesh = egui::Mesh::with_texture(tile.tex.id());
            for (u, v, tu, tv) in corners {
                mesh.vertices.push(egui::epaint::Vertex { pos: to_screen(image, rot, u, v), uv: pos2(tu, tv), color: Color32::WHITE });
            }
            mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
            painter.add(egui::Shape::mesh(mesh));
        }
        if state.busy {
            return;
        }
        let part = to_page(image, rot, seen);
        // still inside the last picture, at the same zoom: nothing to do
        if state.tile.as_ref().is_some_and(|t| t.want.key == page.key && (t.want.scale / scale - 1.0).abs() < 0.005 && t.part.expand(1e-5).contains_rect(part)) {
            return;
        }
        // a quarter of the room more on each side, so a small drag needs no new render
        let wide = to_page(image, rot, seen.expand2(area.size() * 0.25).intersect(image));
        let (x, w) = span(wide.left(), wide.right(), part.center().x, full_w);
        let (y, h) = span(wide.top(), wide.bottom(), part.center().y, full_h);
        let want = Want { key: page.key, scale, px: [x, y, w, h] };
        // a window larger than one picture never fits: do not render the same again and again
        if state.failed == Some(want) || state.tile.as_ref().is_some_and(|t| t.want == want) {
            return;
        }
        state.busy = true;
        drop(state);
        let (shared, page, ctx) = (self.state.clone(), page.clone(), ctx.clone());
        std::thread::spawn(move || {
            let made = crate::guard::run(|| render_part(&page, want)).ok().flatten();
            let tile = made.map(|(w, h, rgba)| {
                let image = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                let [x, y, _, _] = want.px;
                let part = Rect::from_min_max(
                    pos2(x as f32 / full_w, y as f32 / full_h),
                    pos2((x as usize + w) as f32 / full_w, (y as usize + h) as f32 / full_h),
                );
                Tile { want, part, tex: ctx.load_texture("sharp", image, TextureOptions::LINEAR) }
            });
            let mut state = lock(&shared);
            state.busy = false;
            match tile {
                Some(tile) => state.tile = Some(tile),
                None => state.failed = Some(want),
            }
            drop(state);
            ctx.request_repaint();
        });
    }
}

/// The part `want` of a PDF page on white: width, height, RGBA.
fn render_part(page: &Page, want: Want) -> Option<(usize, usize, Vec<u8>)> {
    let PageSrc::Pdf { source, index } = &page.src else { return None };
    let SourceKind::Pdf { pdf, .. } = &source.kind else { return None };
    let pages = pdf.pages();
    let page = pages.get(*index)?;
    let [x, y, w, h] = want.px;
    let mut target = RenderContext::new(u16::try_from(w).ok()?, u16::try_from(h).ok()?);
    let transform = Affine::translate((-f64::from(x), -f64::from(y))) * Affine::scale(f64::from(want.scale)) * page.initial_transform(true).to_kurbo();
    let cache = RenderCache::new();
    render_into(page, &cache, &InterpreterSettings::default(), &RenderSettings::default(), &mut target, transform);
    target.flush();
    let mut pixmap = Pixmap::new(target.width(), target.height());
    target.render_with(&mut pixmap, &mut Resources::default(), RasterizerSettings { target_init: TargetInit::Clear(WHITE), ..Default::default() });
    Some((usize::from(pixmap.width()), usize::from(pixmap.height()), pixmap.data_as_u8_slice().to_vec()))
}
