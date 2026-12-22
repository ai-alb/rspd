//! Facts read from a PDF page for the image export: how sharp its best picture is (html `nativeScale`, 1459-1575)
//! and whether the page is one plain JPEG whose bytes can be saved untouched (html `rawOk` + `rawVerify`, 1172-1198).

use hayro::hayro_interpret::font::GlyphRun;
use hayro::hayro_interpret::kurbo::{BezPath, Rect};
use hayro::hayro_interpret::{
    interpret_page, BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageDrawProps, InterpreterCache, InterpreterSettings,
    SoftMask, TransformExt,
};
use hayro_syntax::content::ops::TypedInstruction;
use hayro_syntax::content::TypedIter;
use hayro_syntax::object::{Dict, MaybeRef, Name, Object, Stream};
use hayro_syntax::page::{Page, Resources, Rotation};
use hayro_syntax::Filter;

use super::imgest::Pic;
use super::imgpage::jpeg_sof;

/// A 2D matrix `[a b c d e f]` as in a PDF.
type Mat = [f64; 6];
const IDENTITY: Mat = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
/// Saved states kept per content stream (the PDF limit is 28).
const MAX_STACK: usize = 256;
/// Forms inside forms are followed this deep.
const MAX_FORM_DEPTH: usize = 8;
/// Work one walk may do (R21): an operator costs 1, a decoded form costs a quarter of its bytes. A PDF whose forms
/// call each other again and again stops here instead of running for hours.
const WALK_BUDGET: u64 = 20_000_000;

/// `a` applied first, then `b` (html `mul`).
fn mul(a: &Mat, b: &Mat) -> Mat {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

/// What a content stream draws, as far as the export cares.
enum Seen {
    /// A picture with the matrix it is drawn with.
    Image { m: Mat, pic: Pic },
    /// Text that is not invisible (render mode other than 3).
    Text,
    /// Invisible text (render mode 3): an earlier text layer.
    Hidden,
    /// A path is filled or stroked, or a shading is painted: vector drawing.
    Paint,
}

fn is_name(d: &Dict<'_>, key: &[u8], want: &[u8]) -> bool {
    d.get::<Name<'_>>(key).is_some_and(|n| &*n == want)
}

/// A number under its long or its inline-image short key.
fn num(d: &Dict<'_>, long: &[u8], short: &[u8]) -> f64 {
    d.get::<f64>(long).or_else(|| d.get::<f64>(short)).unwrap_or(0.0)
}

/// What the estimate needs to know of a picture stream.
fn pic_of(stream: &Stream<'_>) -> Pic {
    let d = stream.dict();
    let filters = stream.filters();
    let dct = filters.last() == Some(&Filter::DctDecode);
    Pic {
        w: num(d, b"Width", b"W"),
        h: num(d, b"Height", b"H"),
        bytes: stream.raw_data().len() as u64,
        jpeg: dct || filters.last() == Some(&Filter::JpxDecode),
        dct,
        one: false,
        codec: match filters.last() {
            Some(Filter::DctDecode) => "JPEG",
            Some(Filter::JpxDecode) => "JPEG 2000",
            Some(Filter::FlateDecode | Filter::LzwDecode | Filter::RunLengthDecode) => "Lossless",
            Some(Filter::CcittFaxDecode) => "CCITT",
            Some(Filter::Jbig2Decode) => "JBIG2",
            _ => "Picture",
        },
    }
}

/// Walks the operators and reports pictures and visible text. Forms are followed with their own matrix.
/// `false` = the work budget ran out, what was reported is incomplete.
fn walk(mut ops: TypedIter<'_>, xobjs: &Dict<'_>, base: Mat, depth: usize, budget: &mut u64, seen: &mut dyn FnMut(Seen)) -> bool {
    let mut m = base;
    let mut mode = 0_i64;
    let mut stack: Vec<(Mat, i64)> = Vec::new();
    // `q` beyond this depth is only counted (R51): a hostile page of `q q q ...` must not fill the memory
    let mut over = 0_usize;
    while let Some(op) = ops.next() {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        match op {
            TypedInstruction::SaveState(_) => {
                if stack.len() < MAX_STACK {
                    stack.push((m, mode));
                } else {
                    over += 1;
                }
            }
            TypedInstruction::RestoreState(_) => {
                if over > 0 {
                    over -= 1;
                } else if let Some((pm, pmode)) = stack.pop() {
                    m = pm;
                    mode = pmode;
                }
            }
            TypedInstruction::Transform(t) => {
                let a = [t.0.as_f64(), t.1.as_f64(), t.2.as_f64(), t.3.as_f64(), t.4.as_f64(), t.5.as_f64()];
                m = mul(&a, &m);
            }
            TypedInstruction::TextRenderingMode(t) => mode = t.0.as_i64(),
            TypedInstruction::ShowText(_) | TypedInstruction::NextLineAndShowText(_) | TypedInstruction::ShowTextWithParameters(_) | TypedInstruction::ShowTexts(_) => {
                seen(if mode != 3 { Seen::Text } else { Seen::Hidden });
            }
            TypedInstruction::StrokePath(_)
            | TypedInstruction::CloseAndStrokePath(_)
            | TypedInstruction::FillPathNonZero(_)
            | TypedInstruction::FillPathNonZeroCompatibility(_)
            | TypedInstruction::FillPathEvenOdd(_)
            | TypedInstruction::FillAndStrokeNonZero(_)
            | TypedInstruction::FillAndStrokeEvenOdd(_)
            | TypedInstruction::CloseFillAndStrokeNonZero(_)
            | TypedInstruction::CloseFillAndStrokeEvenOdd(_)
            | TypedInstruction::Shading(_) => seen(Seen::Paint),
            TypedInstruction::InlineImage(i) => seen(Seen::Image { m, pic: pic_of(i.0) }),
            TypedInstruction::XObject(x) => {
                let Some(stream) = xobjs.get::<Stream<'_>>(x.0) else { continue };
                let d = stream.dict();
                if is_name(d, b"Subtype", b"Image") {
                    seen(Seen::Image { m, pic: pic_of(&stream) });
                } else if is_name(d, b"Subtype", b"Form") && depth < MAX_FORM_DEPTH {
                    let Ok(data) = stream.decoded() else { continue };
                    *budget = budget.saturating_sub(data.len() as u64 / 4);
                    let own = d.get::<hayro_syntax::object::Array<'_>>(b"Matrix").map(|a| a.iter::<f64>().collect::<Vec<_>>());
                    let fm = match own.as_deref() {
                        Some([a, b, c, dd, e, f]) => [*a, *b, *c, *dd, *e, *f],
                        _ => IDENTITY,
                    };
                    // the form's own resources, else the ones it sits in
                    let inner = d.get::<Dict<'_>>(b"Resources").map(|r| Resources::new(r).x_objects);
                    if !walk(TypedIter::new(&data), inner.as_ref().unwrap_or(xobjs), mul(&fm, &m), depth + 1, budget, seen) {
                        return false;
                    }
                }
            }
            _ => {}
        }
    }
    true
}

/// Device for the hayro interpreter that only reports what is drawn (R6). The interpreter follows forms, tiling patterns,
/// Type3 glyphs and annotation appearances, which the operator walk does not see into (hayro-interpret 0.10.0
/// `Device::draw_image`, `interpret_annotation`).
struct Probe<'f> {
    seen: &'f mut dyn FnMut(Seen),
}

impl<'a> Device<'a> for Probe<'_> {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {
        (self.seen)(Seen::Paint);
    }
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn draw_glyph_run(&mut self, _: &GlyphRun<'_, 'a>, _: DrawProps<'a>, mode: &DrawMode) {
        (self.seen)(if matches!(mode, DrawMode::Invisible) { Seen::Hidden } else { Seen::Text });
    }
    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        let pic = match &image {
            Image::Raster(r) => pic_of(r.stream()),
            Image::Stencil(s) => pic_of(s.stream()),
        };
        // hayro hands over the matrix of the picture's pixel space; the walk's matrix is the unit square
        let [a, b, c, d, e, f] = props.transform.as_coeffs();
        let m = [a * pic.w, b * pic.w, c * pic.h, d * pic.h, e, f];
        (self.seen)(Seen::Image { m, pic });
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// The operator walk cannot see pictures inside annotations or tiling patterns: those pages go through the interpreter.
fn needs_probe(page: &Page<'_>) -> bool {
    page.raw().contains_key(b"Annots") || page.resources().patterns.entries().next().is_some()
}

/// Reports what the page draws. `false` = the walk ran out of work budget, what was reported is incomplete. The probe
/// has the same exposure to hostile PDFs as the page render itself.
fn scan(page: &Page<'_>, seen: &mut dyn FnMut(Seen)) -> bool {
    if needs_probe(page) {
        let (w, h) = page.render_dimensions();
        let cache = InterpreterCache::new();
        let mut ctx = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, f64::from(w), f64::from(h)),
            &cache,
            page.xref(),
            InterpreterSettings::default(),
        );
        interpret_page(page, &mut ctx, &mut Probe { seen });
        return true;
    }
    walk(page.typed_operations(), &page.resources().x_objects, IDENTITY, 0, &mut WALK_BUDGET.clone(), seen)
}

/// Pixels per point of a drawn picture along its sharper axis (a stretched picture keeps its finer side).
fn sharp(m: &Mat, pic: &Pic) -> f64 {
    let (dx, dy) = (m[0].hypot(m[1]), m[2].hypot(m[3]));
    let sx = if pic.w > 0.0 && dx > 0.0 { pic.w / dx } else { 0.0 };
    let sy = if pic.h > 0.0 && dy > 0.0 { pic.h / dy } else { 0.0 };
    sx.max(sy)
}

/// The page shows or holds text, visible or not (an earlier text layer counts): no new text layer for it.
pub fn has_text(page: &Page<'_>) -> bool {
    let mut any = false;
    scan(page, &mut |s| {
        if matches!(s, Seen::Text | Seen::Hidden) {
            any = true;
        }
    });
    any
}

/// Pixels per point of the sharpest picture on the page, `None` when it draws none (html `nativeScale`).
pub fn native_scale(page: &Page<'_>) -> Option<f64> {
    let mut best = 0.0_f64;
    // a walk cut short by the budget keeps what it saw
    scan(page, &mut |s| {
        if let Seen::Image { m, pic } = s {
            best = best.max(sharp(&m, &pic));
        }
    });
    (best > 0.0).then_some(best)
}

/// The biggest picture the page draws (`one` = it is the only one), and the pixels per point of the sharpest one
/// (html `analyzePdf` info + `nativeScale`, one walk for both). `None` for a page without pictures.
pub fn picture_facts(page: &Page<'_>) -> (Option<Pic>, Option<f64>) {
    let (mut best, mut count, mut native) = (None::<Pic>, 0_usize, 0.0_f64);
    scan(page, &mut |s| {
        if let Seen::Image { m, pic } = s {
            count += 1;
            native = native.max(sharp(&m, &pic));
            if best.map_or(true, |b| pic.w * pic.h > b.w * b.h) {
                best = Some(pic);
            }
        }
    });
    (best.map(|b| Pic { one: count == 1, ..b }), (native > 0.0).then_some(native))
}

/// Components of a colour space that may be saved as it is: 1 for gray, 3 for RGB, also as an ICC profile with 1 or 3
/// components; CMYK stays out (html `csOk`). `None` = render the page instead.
pub(super) fn colour_comps(d: &Dict<'_>) -> Option<u8> {
    if let Some(n) = d.get::<Name<'_>>(b"ColorSpace") {
        return if &*n == &b"DeviceRGB"[..] {
            Some(3)
        } else if &*n == &b"DeviceGray"[..] {
            Some(1)
        } else {
            None
        };
    }
    let a = d.get::<hayro_syntax::object::Array<'_>>(b"ColorSpace")?;
    let mut it = a.flex_iter();
    if !it.next::<Name<'_>>().is_some_and(|n| &*n == &b"ICCBased"[..]) {
        return None;
    }
    let n = it.next::<Stream<'_>>().and_then(|s| s.dict().get::<f64>(b"N"))?;
    if (n - 1.0).abs() < 0.5 {
        Some(1)
    } else if (n - 3.0).abs() < 0.5 {
        Some(3)
    } else {
        None
    }
}

/// No `/Decode` array, or one that changes nothing (`[0 1 0 1 ...]`): an inverting one would show other colours.
fn decode_plain(d: &Dict<'_>) -> bool {
    match d.get::<hayro_syntax::object::Array<'_>>(b"Decode") {
        None => true,
        Some(a) => a.iter::<f64>().enumerate().all(|(i, v)| (v - (i % 2) as f64).abs() < 1e-6),
    }
}

/// The unit square under `m` has its edges on the edges of `area` (`x0 y0 x1 y1`), each within 10 % of that side.
fn on_box(m: &[f64; 6], area: &[f64; 4]) -> bool {
    let xs = [m[4], m[4] + m[0], m[4] + m[2], m[4] + m[0] + m[2]];
    let ys = [m[5], m[5] + m[1], m[5] + m[3], m[5] + m[1] + m[3]];
    let low = |v: &[f64; 4]| v.iter().copied().fold(f64::MAX, f64::min);
    let high = |v: &[f64; 4]| v.iter().copied().fold(f64::MIN, f64::max);
    let (dx, dy) = ((area[2] - area[0]).abs() * 0.1, (area[3] - area[1]).abs() * 0.1);
    (low(&xs) - area[0]).abs() <= dx && (high(&xs) - area[2]).abs() <= dx && (low(&ys) - area[1]).abs() <= dy && (high(&ys) - area[3]).abs() <= dy
}

/// The picture's own bytes when the page is one plain JPEG and nothing else is visible (html `rawOk` + `rawVerify`).
/// The caller has checked that the own turn is 0. `None` = render the page instead.
pub fn raw_jpeg(page: &Page<'_>) -> Option<Vec<u8>> {
    if !matches!(page.rotation(), Rotation::None) {
        return None;
    }
    let res = page.resources();
    // exactly one picture and no form (a form could hold more pictures)
    let mut found: Option<Stream<'_>> = None;
    for (name, _) in res.x_objects.entries() {
        let Some(s) = res.x_objects.get::<Stream<'_>>(&name) else { continue };
        if is_name(s.dict(), b"Subtype", b"Image") {
            if found.is_some() {
                return None;
            }
            found = Some(s);
        } else if is_name(s.dict(), b"Subtype", b"Form") {
            return None;
        }
    }
    let img = found?;
    let d = img.dict();
    let filters = img.filters();
    if filters.len() != 1 || filters[0] != Filter::DctDecode || !decode_plain(d) || d.contains_key(b"SMask") || d.contains_key(b"Mask") {
        return None;
    }
    // the JPEG must hold what the colour space says: 8 bit, 1 or 3 components (R61)
    let want = colour_comps(d)?;
    let sof = jpeg_sof(&img.raw_data())?;
    if sof.precision != 8 || sof.comps != want {
        return None;
    }
    // no vector drawing may be on the page (R4); the picture must cover the page (R52), stand upright, and no text
    // may be visible
    let (pw, ph) = page.render_dimensions();
    let (pw, ph) = (f64::from(pw), f64::from(ph));
    let (mut cover, mut text, mut paint, mut upright) = (false, false, false, false);
    // the probe walk runs in device space (y flipped), the operator walk in user space (R52)
    let flipped = needs_probe(page);
    // the page box in the space of the walk in use
    let area = if flipped {
        [0.0, 0.0, pw, ph]
    } else {
        let c = page.intersected_crop_box();
        [c.x0, c.y0, c.x1, c.y1]
    };
    // R22: every picture drawn counts (inline ones too), and the one drawn must be this stream
    let (mut images, mut drawn) = (0_usize, 0_u64);
    let complete = scan(page, &mut |s| match s {
        Seen::Text => text = true,
        Seen::Hidden => {}
        Seen::Paint => paint = true,
        Seen::Image { m, pic } => {
            images += 1;
            drawn = pic.bytes;
            let (sw, sh) = (m[0].hypot(m[1]), m[2].hypot(m[3]));
            // sides between 90 % and 110 % of the page: a small logo or a picture that shows only a part is no scan
            // and it lies on the page, not beside it (R96)
            if sw >= pw * 0.9 && sw <= pw * 1.1 && sh >= ph * 0.9 && sh <= ph * 1.1 && on_box(&m, &area) {
                cover = true;
            }
            // no turn, no mirror: the bare JPEG would come out sideways or flipped
            upright = m[0] > 0.0 && (m[3] > 0.0) != flipped && m[1].abs() <= m[0].abs() * 0.02 && m[2].abs() <= m[3].abs() * 0.02;
        }
    });
    // a cut walk may have missed vector drawing: render instead
    if !complete || images != 1 || paint || !cover || !upright || text {
        return None;
    }
    let bytes = img.raw_data().into_owned();
    if drawn != bytes.len() as u64 {
        return None;
    }
    Some(bytes)
}

/// The one picture of a scan page (I14): object key `(number, generation)` of the picture and the size in points it is drawn
/// at. `None` for every other page: a form, a second picture, vector drawing, visible text, an unfinished walk, or a picture
/// that is not an indirect object. Such a page is copied as it is.
pub fn sole_picture(page: &Page<'_>) -> Option<((u32, i32), f64, f64)> {
    let res = page.resources();
    let mut found: Option<(Name<'_>, Stream<'_>)> = None;
    for (name, _) in res.x_objects.entries() {
        let s = res.x_objects.get::<Stream<'_>>(&name)?;
        if is_name(s.dict(), b"Subtype", b"Image") {
            if found.is_some() {
                return None;
            }
            found = Some((name, s));
        } else {
            // a form (or anything else) could hold more pictures
            return None;
        }
    }
    let (name, img) = found?;
    let key = match res.x_objects.get_raw::<Object<'_>>(&name)? {
        MaybeRef::Ref(r) => (r.obj_number, r.gen_number),
        MaybeRef::NotRef(_) => return None,
    };
    let want = img.raw_data().len() as u64;
    let (mut images, mut other, mut drawn, mut size) = (0_usize, false, 0_u64, (0.0_f64, 0.0_f64));
    let complete = scan(page, &mut |s| match s {
        Seen::Text | Seen::Paint => other = true,
        Seen::Hidden => {}
        Seen::Image { m, pic } => {
            images += 1;
            drawn = pic.bytes;
            size = (m[0].hypot(m[1]), m[2].hypot(m[3]));
        }
    });
    (complete && images == 1 && !other && drawn == want && size.0 > 0.0 && size.1 > 0.0).then_some((key, size.0, size.1))
}

/// Every picture object a page can draw: the pictures of its resources and, through forms, of theirs (to `MAX_FORM_DEPTH`),
/// and the picture objects those pictures use as `SMask` / `Mask`. I14 keeps both kinds at full size on a page other than a
/// scan page (`copier.rs`). Returns `(pictures, masks)`.
pub fn picture_keys(page: &Page<'_>) -> (Vec<(u32, i32)>, Vec<(u32, i32)>) {
    let (mut out, mut masks) = (Vec::new(), Vec::new());
    let mut seen = std::collections::HashSet::new();
    keys_of(&page.resources().x_objects, 0, &mut out, &mut masks, &mut seen);
    (out, masks)
}

fn keys_of(xo: &Dict<'_>, depth: usize, out: &mut Vec<(u32, i32)>, masks: &mut Vec<(u32, i32)>, seen: &mut std::collections::HashSet<(u32, i32)>) {
    for (name, _) in xo.entries() {
        let Some(MaybeRef::Ref(r)) = xo.get_raw::<Object<'_>>(&name) else { continue };
        let key = (r.obj_number, r.gen_number);
        let Some(s) = xo.get::<Stream<'_>>(&name) else { continue };
        if is_name(s.dict(), b"Subtype", b"Image") {
            out.push(key);
            for k in [&b"SMask"[..], &b"Mask"[..]] {
                if let Some(MaybeRef::Ref(m)) = s.dict().get_raw::<Object<'_>>(k) {
                    masks.push((m.obj_number, m.gen_number));
                }
            }
        } else if depth < MAX_FORM_DEPTH && seen.len() < 10_000 && seen.insert(key) {
            if let Some(inner) = s.dict().get::<Dict<'_>>(b"Resources").and_then(|r| r.get::<Dict<'_>>(b"XObject")) {
                keys_of(&inner, depth + 1, out, masks, seen);
            }
        }
    }
}
