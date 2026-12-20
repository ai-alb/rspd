//! Pictures under black boxes (redaction R3b, design.md "R3"). Runs the interpreter with a device that keeps the pixels of
//! every picture that lies under a box, matches them to the `Do` found by `redimg::scan`, paints the pixels under the
//! boxes black and says what the content stream must draw instead. Writing the new picture objects and dropping the old
//! ones is the copier's job (R3c). Fail closed: anything the program cannot prove it handled = `Err`, never a half cut.

use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::kurbo::{BezPath, Rect};
use hayro::hayro_interpret::{
    interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageData, ImageDrawProps, InterpreterCache,
    InterpreterSettings, SoftMask, TransformExt,
};
use hayro_syntax::page::Page;

use super::apply::{mul, Mat, Redact};
use super::redform;
use super::paper;
use super::redimg::{self, Alpha, Pic};

/// Pixels kept at most from one page (a hostile page): 60 million = 180 MB of RGB.
const MAX_PIXELS: usize = 60_000_000;

const NO_PICTURE: &str = "A line to erase does not lie on one picture of the page, so its old pixels cannot be replaced.";

/// Pictures with their pixels painted, and the content that draws them.
pub struct Redone {
    pub content: Vec<u8>,
    /// New picture number `k` is drawn by `/RdPx<k> Do` (`redimg::new_name`).
    pub pics: Vec<Pic>,
    /// Names of the pictures of the page that the content no longer draws (the copier must not copy them).
    pub replaced: Vec<Vec<u8>>,
}

struct Grab<'r> {
    rects: &'r [Redact],
    pics: Vec<Pic>,
    pixels: usize,
    err: Option<String>,
}

impl Grab<'_> {
    fn fail(&mut self, why: &str) {
        self.err.get_or_insert_with(|| why.to_owned());
    }
}

impl<'a> Device<'a> for Grab<'_> {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_glyph_run(&mut self, _: &GlyphRun<'_, 'a>, _: DrawProps<'a>, _: &DrawMode) {}
    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        // the transform maps pixels (y down) to device: `ctm * [1/w 0 0 -1/h 0 1]` (hayro-interpret 0.10.0 `x_object/image.rs`)
        let (ow, oh) = (f64::from(image.width()), f64::from(image.height()));
        let dev: Mat = mul(&props.transform.as_coeffs(), &[ow, 0.0, 0.0, -oh, 0.0, oh]);
        if !dev.iter().all(|v| v.is_finite()) || !redimg::over(redimg::unit_box(&dev), self.rects) {
            return;
        }
        // a stencil (R6d-2): coverage on its own grid, 255 = painted (hayro `image.rs`: the stencil is the mask over a solid paint)
        if let Image::Stencil(s) = &image {
            let mut got = None;
            s.with_stencil(|l, _| got = Some(l), None);
            let Some(l) = got else {
                return self.fail("A stencil picture under a black box could not be decoded.");
            };
            let (w, h) = (l.width as usize, l.height as usize);
            if w == 0 || h == 0 || l.data.len() != w.saturating_mul(h) {
                return self.fail("A stencil picture under a black box has data that does not match its size.");
            }
            self.pixels = self.pixels.saturating_add(w.saturating_mul(h));
            if self.pixels > MAX_PIXELS {
                return self.fail("The pictures under the black boxes are too big.");
            }
            self.pics.push(Pic { dev, w, h, rgb: Vec::new(), alpha: Some(Alpha { w, h, data: l.data }), stencil: true });
            return;
        }
        let Image::Raster(r) = image else {
            return;
        };
        let mut got = None;
        r.with_rgba(|d, a| got = Some((d, a)), None);
        let (data, alpha) = match got {
            Some(g) => g,
            None => return self.fail("A picture under a black box could not be decoded."),
        };
        let (w, h) = (data.width() as usize, data.height() as usize);
        self.pixels = self.pixels.saturating_add(w.saturating_mul(h));
        // transparency (R6d): its own size, one byte a pixel
        let alpha = match alpha {
            None => None,
            Some(a) => {
                let (aw, ah) = (a.width as usize, a.height as usize);
                if aw == 0 || ah == 0 || a.data.len() != aw.saturating_mul(ah) {
                    return self.fail("A picture under a black box has transparency data that does not match its size.");
                }
                self.pixels = self.pixels.saturating_add(aw.saturating_mul(ah));
                Some(Alpha { w: aw, h: ah, data: a.data })
            }
        };
        if self.pixels > MAX_PIXELS {
            return self.fail("The pictures under the black boxes are too big.");
        }
        let rgb = match data {
            ImageData::Rgb(d) => d.data,
            ImageData::Luma(d) => d.data.iter().flat_map(|&g| [g, g, g]).collect(),
        };
        if w == 0 || h == 0 || rgb.len() != w * h * 3 {
            return self.fail("A picture under a black box has data that does not match its size.");
        }
        self.pics.push(Pic { dev, w, h, rgb, alpha, stencil: false });
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// `content` = the content stream of `page` (the text cut may already be in it; the pictures are read from `page`
/// itself, the places come from `content`, and a cut keeps every place). `rects` = black boxes in device space.
pub fn redo(page: &Page<'_>, content: &[u8], rects: &[Redact], erase: &[Redact]) -> Result<Redone, String> {
    let (w, h) = page.render_dimensions();
    // also false for NaN
    if !(w >= 1.0 && h >= 1.0) {
        return Err("The page has no usable size.".to_owned());
    }
    let init = page.initial_transform(true).to_kurbo().as_coeffs();
    let xo = page.resources().x_objects.clone();
    let is_form = |n: &[u8]| redform::form_of(&xo, n).is_some();
    // black boxes and the old pictures of scanned lines (E6c) meet the same pictures: one scan, one grab
    let all: Vec<Redact> = rects.iter().chain(erase).copied().collect();
    let sc = redimg::scan(content, &init, &all, &is_form)?;
    if sc.hits.is_empty() && !sc.forms_under {
        if !erase.is_empty() {
            return Err(NO_PICTURE.to_owned());
        }
        return Ok(Redone { content: content.to_vec(), pics: Vec::new(), replaced: Vec::new() });
    }
    let cache = InterpreterCache::new();
    let mut ctx = Context::new(page.initial_transform(true).to_kurbo(), Rect::new(0.0, 0.0, f64::from(w), f64::from(h)), &cache, page.xref(), InterpreterSettings::default());
    let mut dev = Grab { rects: &all, pics: Vec::new(), pixels: 0, err: None };
    interpret_page(page, &mut ctx, &mut dev);
    if let Some(e) = dev.err {
        return Err(e);
    }
    let mut pics = redimg::match_up(&sc.hits, dev.pics)?;
    for p in &mut pics {
        let on_line = redimg::over(redimg::unit_box(&p.dev), erase);
        if p.stencil {
            if on_line {
                return Err("A stencil picture under a line to erase cannot be filled with paper.".to_owned());
            }
            let Some(a) = &mut p.alpha else {
                return Err("A stencil picture under a black box has lost its data.".to_owned());
            };
            redimg::paint_mask(a, &p.dev, rects)?;
        } else {
            // the paper first, black over it where both meet (E6c)
            if on_line {
                paper::paint_paper(&mut p.rgb, p.w, p.h, &p.dev, erase)?;
            }
            redimg::paint(&mut p.rgb, p.w, p.h, &p.dev, rects)?;
            if let Some(a) = &mut p.alpha {
                redimg::paint_alpha(a, &p.dev, rects)?;
            }
        }
        redimg::verify(p, rects)?;
    }
    // every line to erase must lie on a picture that was filled, else its old pixels would stay
    for r in erase {
        if !pics.iter().any(|p| redimg::over(redimg::unit_box(&p.dev), std::slice::from_ref(r))) {
            return Err(NO_PICTURE.to_owned());
        }
    }
    let content = redimg::rewrite(content, &sc.hits)?;
    let mut replaced: Vec<Vec<u8>> = Vec::new();
    for h in &sc.hits {
        if !replaced.contains(&h.name) {
            replaced.push(h.name.clone());
        }
    }
    Ok(Redone { content, pics, replaced })
}
