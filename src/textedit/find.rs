//! The finder: runs the hayro interpreter over a page with a device that collects every shown glyph run (unicode,
//! place, size), then groups the runs into boxes (`group.rs`). Read only: the words of a page for Select and copy text.
//! hayro-interpret 0.10.0: `Device::draw_glyph_run` gets the glyphs with their transform (glyph space, 1000 units per em,
//! to device space = points from the top left of the page as turned), `as_unicode()`, `advance_width()`.

use hayro::hayro_interpret::font::{Glyph, GlyphRun};
use hayro::hayro_interpret::hayro_cmap::{BfString, WritingMode};
use hayro::hayro_interpret::kurbo::{BezPath, Point, Rect};
use hayro::hayro_interpret::{
    interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache, InterpreterSettings,
    SoftMask, TransformExt,
};
use hayro_syntax::page::Page;

use super::group::{self, Run, TextBox};

/// One glyph as the page draws it.
#[derive(Clone, Debug)]
pub struct GlyphInfo {
    /// Box in device space (points from the top left of the page as turned): left, top, right, bottom.
    pub rect: [f64; 4],
    /// The text the glyph stands for (empty when the font gives none).
    pub text: String,
}

/// The glyphs of one glyph run (one call of the device).
#[derive(Clone, Debug, Default)]
pub struct CallGlyphs {
    pub glyphs: Vec<GlyphInfo>,
    /// Why the run cannot be edited (Type 3, vertical, turned), `None` = it can.
    pub lock: Option<&'static str>,
}

/// Glyph space units per em (hayro-font `UNITS_PER_EM`).
const EM: f64 = 1000.0;
/// A glyph box reaches this far below the baseline and above it, in em (a plain guess: no font metrics are read).
const DESCENT: f64 = -0.2;
const ASCENT: f64 = 0.8;
/// Glyphs read from one page at most (a hostile page).
const MAX_GLYPHS: usize = 400_000;
/// Runs kept at most (the line search is quadratic in a small window, the box search in the lines).
const MAX_RUNS: usize = 30_000;

/// What the finder saw on one page. Boxes are fractions of the page width and height, from the top left.
pub struct Found {
    pub boxes: Vec<TextBox>,
    /// Per visible glyph run the page draws, in drawing order: the glyphs with their boxes.
    pub calls: Vec<CallGlyphs>,
    /// Per invisible glyph run (an OCR layer), in drawing order.
    pub hidden_calls: Vec<CallGlyphs>,
}

struct Collect {
    runs: Vec<Run>,
    calls: Vec<CallGlyphs>,
    hidden_calls: Vec<CallGlyphs>,
    glyphs: usize,
}

fn text_of(g: &Glyph<'_>) -> String {
    match g.as_unicode() {
        Some(BfString::Char(c)) => c.to_string(),
        Some(BfString::String(s)) => s,
        None => String::new(),
    }
}

fn advance(g: &Glyph<'_>) -> Option<f32> {
    match g {
        Glyph::Outline(o) => o.advance_width(),
        Glyph::Type3(t) => t.advance_width(),
    }
}

impl<'a> Device<'a> for Collect {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        let hidden = matches!(mode, DrawMode::Invisible);
        // the number of this call among the visible ones: its index in `calls`
        let call = self.calls.len();
        if self.glyphs >= MAX_GLYPHS || self.runs.len() >= MAX_RUNS {
            if hidden {
                self.hidden_calls.push(CallGlyphs::default());
            } else {
                self.calls.push(CallGlyphs::default());
            }
            return;
        }
        let vertical = matches!(run.writing_mode(), WritingMode::Vertical);
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        let (mut text, mut size, mut lock) = (String::new(), 0.0_f64, None);
        let list = run.glyphs();
        let mut infos: Vec<GlyphInfo> = Vec::with_capacity(list.len());
        for pg in list.iter() {
            self.glyphs += 1;
            let t = props.transform * pg.transform();
            let g: &Glyph<'_> = pg;
            let s = text_of(g);
            let blank = s.chars().all(char::is_whitespace);
            text.push_str(&s);
            let o = t * Point::new(0.0, 0.0);
            let up = t * Point::new(0.0, EM);
            let along = t * Point::new(EM, 0.0);
            let em = ((up.x - o.x).powi(2) + (up.y - o.y).powi(2)).sqrt();
            size = size.max(em);
            let (vx, vy) = (along.x - o.x, along.y - o.y);
            if lock.is_none() {
                if matches!(g, Glyph::Type3(_)) {
                    lock = Some("Type 3 font");
                } else if vertical {
                    lock = Some("Vertical text");
                } else if vx <= 0.0 || vy.abs() > 0.03 * vx.abs() {
                    lock = Some("Turned text");
                }
            }
            let adv_font = f64::from(advance(g).unwrap_or(500.0)).max(0.0);
            let mut rect = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
            for (gx, gy) in [(0.0, DESCENT * EM), (adv_font, DESCENT * EM), (adv_font, ASCENT * EM), (0.0, ASCENT * EM)] {
                let p = t * Point::new(gx, gy);
                rect = [rect[0].min(p.x), rect[1].min(p.y), rect[2].max(p.x), rect[3].max(p.y)];
            }
            infos.push(GlyphInfo { rect, text: s.clone() });
            if blank {
                continue;
            }
            let adv = f64::from(advance(g).unwrap_or(500.0)).max(0.0);
            for (gx, gy) in [(0.0, DESCENT * EM), (adv, DESCENT * EM), (adv, ASCENT * EM), (0.0, ASCENT * EM)] {
                let p = t * Point::new(gx, gy);
                x0 = x0.min(p.x);
                y0 = y0.min(p.y);
                x1 = x1.max(p.x);
                y1 = y1.max(p.y);
            }
        }
        if hidden {
            // an invisible run (an OCR layer) is not a text box; Select reads its glyphs when the page shows no other text
            self.hidden_calls.push(CallGlyphs { glyphs: infos, lock });
            return;
        }
        self.calls.push(CallGlyphs { glyphs: infos, lock });
        if x0 > x1 || y0 > y1 || !size.is_finite() || size <= 0.0 || text.trim().is_empty() {
            return;
        }
        let r = Run { x0: x0 as f32, y0: y0 as f32, x1: x1 as f32, y1: y1 as f32, size: size as f32, text, lock, calls: vec![call] };
        // a run drawn twice (fill and stroke) is one run that knows both calls
        if let Some(p) = self.runs.last_mut().filter(|p| p.text == r.text && (p.x0 - r.x0).abs() < 0.01 && (p.y0 - r.y0).abs() < 0.01) {
            p.calls.push(call);
            return;
        }
        self.runs.push(r);
    }
    fn draw_image(&mut self, _: Image<'a, '_>, _: ImageDrawProps<'a>) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// Reads the text boxes of `page`. `None` when the page has no usable size.
pub fn find(page: &Page<'_>) -> Option<Found> {
    let (w, h) = page.render_dimensions();
    // also false for NaN
    if !(w >= 1.0 && h >= 1.0) {
        return None;
    }
    let cache = InterpreterCache::new();
    let mut ctx = Context::new(page.initial_transform(true).to_kurbo(), Rect::new(0.0, 0.0, f64::from(w), f64::from(h)), &cache, page.xref(), InterpreterSettings::default());
    let mut dev = Collect { runs: Vec::new(), calls: Vec::new(), hidden_calls: Vec::new(), glyphs: 0 };
    interpret_page(page, &mut ctx, &mut dev);
    // fractions of the page, so the box does not depend on the size it is shown at
    let (fw, fh) = (w, h);
    let runs: Vec<Run> = dev
        .runs
        .into_iter()
        .map(|r| Run { x0: r.x0 / fw, x1: r.x1 / fw, y0: r.y0 / fh, y1: r.y1 / fh, size: r.size / fh, ..r })
        .collect();
    let boxes = group::boxes(group::lines(runs));
    Some(Found { boxes, calls: dev.calls, hidden_calls: dev.hidden_calls })
}
