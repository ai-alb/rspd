//! Builds the output PDF from the page list (html `buildCore`, 1268-1393).
//! PDF pages are copied as they are (own size, rotation = base + own turn), or put on pages of the chosen size
//! (`resizes`); pictures get a page of their own; blank pages are empty pages. Pages used twice share their data.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::Arc;

use pdf_writer::{Content, Filter, Finish, Name, Rect, Ref, Str, TextStr};

use super::forms::Forms;
use super::copier::{Alloc, Copier, Edit, Layer};
use super::editfont;
use super::imgpage::{self, Img};
use super::links::Targets;
use super::outline;
use super::place;
use super::sink::Sink;
use super::textlayer::{self, Geometry, PageText, TextSource, FONT_NAME};
use crate::model::crop::Crop;
use crate::model::page::{Page, PageSrc};
use crate::model::source::SourceKind;

/// Page size for picture pages (html `#size`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    /// Picture size at 96 dpi, longest side at most A4 (html default).
    FitA4,
    /// Picture size at 96 dpi, at most the PDF limit of 14400 pt.
    Fit,
    A4,
    Letter,
    /// 215 x 345 mm.
    IndianLegal,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Orient {
    Auto,
    Portrait,
    Landscape,
}

/// What goes into the PDF for a picture (html `#mode`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// PNG and JPEG as they are (see `imgpage`).
    Original,
    /// Every picture decoded and saved as a JPEG of the chosen quality.
    Jpeg,
}

/// Document info typed in Export settings. An empty field = as before: Title from the file name, Author / Subject / Keywords
/// copied when all PDF pages come from one file. `strip` = no document info at all.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    pub title: String,
    pub author: String,
    pub subject: String,
    pub keywords: String,
    pub strip: bool,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub size: Size,
    pub orient: Orient,
    /// Margin in points: 0, 18 or 36.
    pub margin: f32,
    pub mode: Mode,
    /// JPEG quality 50 to 100 for `Mode::Jpeg`.
    pub quality: u8,
    /// Also put the pages of PDFs (and blank pages) on pages of the chosen size (A4, Letter, Legal), as the pictures.
    pub fit_pdf: bool,
    pub title: String,
    /// Hidden text layer (recognised text) for pages that give some; pages that are resized or straightened get none.
    pub text: Option<TextSource>,
    /// Read the text of pages without text inside the app before the file is written (`export::ocr`, run by the job).
    pub ocr: Option<super::ocr::Cfg>,
    /// Document info (I13).
    pub meta: Meta,
    /// Shrink the pictures of scan pages (I14), `None` = copy as they are.
    pub shrink: Option<super::shrink::Shrink>,
}

impl Default for Options {
    /// The html defaults: fit to image (max A4), auto, small margin.
    fn default() -> Self {
        Self { size: Size::FitA4, orient: Orient::Auto, margin: 18.0, mode: Mode::Original, quality: 92, fit_pdf: false, title: "combined".into(), text: None, ocr: None, meta: Meta::default(), shrink: None }
    }
}

/// Page box `(width, height, margin)` in points for a picture of `w` x `h` pixels (html `pageDims`).
pub fn page_dims(w: f32, h: f32, o: &Options) -> (f32, f32, f32) {
    let m = o.margin;
    if matches!(o.size, Size::FitA4 | Size::Fit) {
        // pixels at 96 dpi to points; "max A4" caps the longest page edge at the A4 length
        let cap = if o.size == Size::FitA4 { 841.89 } else { 14400.0 };
        let k = ((cap - 2.0 * m) / (w.max(h) * 0.75)).min(1.0);
        return (w * 0.75 * k + 2.0 * m, h * 0.75 * k + 2.0 * m, m);
    }
    let (bw, bh) = match o.size {
        Size::A4 => (595.28, 841.89),
        Size::Letter => (612.0, 792.0),
        _ => (609.45, 977.95),
    };
    let landscape = o.orient == Orient::Landscape || (o.orient == Orient::Auto && w > h);
    if landscape {
        (bh, bw, m)
    } else {
        (bw, bh, m)
    }
}

/// The pages of PDFs and the blank pages are put on pages of the chosen size (`Options.fit_pdf` with a fixed page size).
pub fn resizes(o: &Options) -> bool {
    o.fit_pdf && matches!(o.size, Size::A4 | Size::Letter | Size::IndianLegal)
}

/// `Err` text `Cancelled` when `progress` returned false.
pub const CANCELLED: &str = "Cancelled";

/// Writes the PDF to `w` as it is made (R8: the file is never whole in memory) and returns its size.
/// `progress(done, total)` is called before each page; return false to stop. On `Err` what `w` got is garbage.
/// What an export left out (shown in its note): links (I2), bookmarks (R6a), comments, drawings and form widgets; signatures kept as pictures (R81).
#[derive(Default)]
pub struct Left {
    pub links: usize,
    pub marks: usize,
    pub notes: usize,
    pub signs: usize,
}

/// `dropped` is increased by the number of links left out (I2: not allowed, or their page is not in the file).
pub fn build(list: &[(Arc<Page>, u16)], o: &Options, w: &mut dyn Write, dropped: &mut Left, progress: &mut dyn FnMut(usize, usize) -> bool) -> Result<u64, String> {
    crate::guard::run(|| build_pdf(list, o, w, dropped, progress)).unwrap_or_else(|_| Err("A page could not be copied (internal error). Nothing was saved.".to_owned()))
}

fn build_pdf(list: &[(Arc<Page>, u16)], o: &Options, w: &mut dyn Write, dropped: &mut Left, progress: &mut dyn FnMut(usize, usize) -> bool) -> Result<u64, String> {
    let mut out = Sink::new(w);
    let mut alloc = Alloc::new();
    let catalog = alloc.next();
    let tree = alloc.next();
    let info = alloc.next();
    // scrub mode (R6a): any black box in the export = no hidden-text carriers (XMP, thumbnails, structure text) on any page
    let scrub = list.iter().any(|(page, _)| super::keepcut::edits_of(page).is_some_and(|e| !e.redact.is_empty()));
    // words cut by black boxes on any page: bookmarks that quote one are left out (R6a)
    let mut cut: Vec<String> = Vec::new();
    let mut copiers: HashMap<u64, Copier<'_>> = HashMap::new();
    // a picture is embedded once per source, crop and skew
    let mut images: HashMap<(u64, Option<Crop>, i16), Img> = HashMap::new();
    // I16: the dpi cap of Shrink scans for picture files: the points a picture is drawn at on its page give the pixels it needs
    let cap_fn = o.shrink.filter(|s| s.dpi > 0).map(|s| {
        move |w: u32, h: u32| -> Option<(u32, u32)> {
            let (pw, ph, m) = page_dims(w as f32, h as f32, o);
            let k = ((pw - 2.0 * m) / w as f32).min((ph - 2.0 * m) / h as f32);
            super::shrink::target(w, h, f64::from(w as f32 * k), f64::from(h as f32 * k), s.dpi)
        }
    });
    // every output page gets its number first, so a link can point to a page that comes later (I2)
    let kids: Vec<Ref> = list.iter().map(|_| alloc.next()).collect();
    let mut targets = Targets::new();
    let mut form = Forms::default();
    // the one font object of all text layers, made with the first layer
    let mut font: Option<Ref> = None;
    // sources of PDF pages in the order of first use
    let mut order: Vec<u64> = Vec::new();
    let mut seen: HashSet<u64> = HashSet::new();
    for ((page, _), id) in list.iter().zip(&kids) {
        let PageSrc::Pdf { source, index } = &page.src else { continue };
        if seen.insert(source.id) {
            order.push(source.id);
        }
        if let SourceKind::Pdf { pdf, .. } = &source.kind {
            if let Some(num) = pdf.pages().get(*index).and_then(|p| p.raw().obj_id()) {
                targets.add(source.id, num.obj_number, *id);
                if super::keepcut::edits_of(page).is_some_and(|e| !e.redact.is_empty()) {
                    targets.cover(source.id, num.obj_number);
                }
            }
        }
    }
    for (n, ((page, own), &id)) in list.iter().zip(&kids).enumerate() {
        if !progress(n, list.len()) {
            return Err(CANCELLED.into());
        }
        out.ok()?;
        match &page.src {
            PageSrc::Blank { .. } => {
                let mut w = out.page(id);
                if resizes(o) {
                    // a page of the chosen size, the own turn already in its shape
                    let (sw, sh) = if *own % 180 != 0 { (page.h, page.w) } else { (page.w, page.h) };
                    let (pw, ph, _) = page_dims(sw, sh, o);
                    w.parent(tree).media_box(Rect::new(0.0, 0.0, pw, ph));
                    w.resources();
                } else {
                    w.parent(tree).media_box(Rect::new(0.0, 0.0, page.w, page.h));
                    w.resources(); // empty, as a page needs the entry
                    if *own != 0 {
                        w.rotate(i32::from(*own));
                    }
                }
            }
            PageSrc::Pdf { source, index } => {
                let SourceKind::Pdf { pdf, .. } = &source.kind else {
                    return Err(format!("\"{}\" is not a PDF.", source.name));
                };
                let src_page = pdf.pages().get(*index).ok_or_else(|| format!("\"{}\" has no page {}.", source.name, index + 1))?;
                let copier = copiers.entry(source.id).or_insert_with(|| Copier::new(pdf, source.id, scrub, o.shrink));
                let place = place::place(src_page, *own, o, page.skew_deg(), page.keep.as_ref()).map_err(|why| format!("\"{}\" page {} cannot be cropped. {why}", source.name, index + 1))?;
                // black boxes (R5b): links under one are left out
                let page_edits = super::keepcut::edits_of(page);
                let covered = page_edits.as_deref().filter(|e| !e.redact.is_empty()).map(|e| (crate::textedit::device_matrix(src_page), e.redact.clone()));
                let mut annots = copier.links(&mut out, &mut alloc, src_page, &targets, &mut dropped.links, place.as_ref(), covered.as_ref().map(|(m, r)| (m, r.as_slice())));
                annots.extend(copier.notes(&mut out, &mut alloc, src_page, id, place.as_ref(), &mut form, dropped));
                // marks made in the preview (v9.79): highlight, underline, strikeout
                let marks: &[crate::model::mark::Mark] = match &page.marks {
                    Some(m) => m.as_slice(),
                    None => &[],
                };
                annots.extend(super::marks::write(&mut out, &mut alloc, src_page, id, place.as_ref(), marks));
                // the hidden text layer, in the user space of the page as it is written (crop box, turned)
                let layer = match (&o.text, &place) {
                    (Some(t), None) => t.get(page, *own).and_then(|pt| {
                        let c = src_page.crop_box();
                        let turn = (place::degrees(src_page.rotation()) + i32::from(*own)).rem_euclid(360) as u32;
                        let geo = Geometry { x: c.x0 as f32, y: c.y0 as f32, w: (c.x1 - c.x0) as f32, h: (c.y1 - c.y0) as f32, rotate: turn, px_w: pt.px_w, px_h: pt.px_h };
                        text_stream(&mut out, &mut alloc, &mut font, &pt, &geo)
                    }),
                    _ => None,
                };
                // text edits (E2b): the page's content rewritten, written before the page object; an edit that cannot be applied
                // stops the export with the reason (never dropped silently)
                let edited = match page_edits.as_deref() {
                    Some(e) => {
                        let done = super::redpass::content(page, src_page, e).map_err(|why| if page.keep.is_some() { format!("The crop of \"{}\" page {} cannot be saved in remove mode. {why} Use hide mode, or take the crop off.", source.name, index + 1) } else { format!("Text edits of \"{}\" page {} cannot be saved. {why}", source.name, index + 1) })?;
                        let stream = alloc.next();
                        out.stream(stream, &imgpage::flate(&done.content)).filter(Filter::FlateDecode);
                        for word in &done.cut_words {
                            if !cut.contains(word) {
                                cut.push(word.clone());
                            }
                        }
                        let fonts: Vec<(String, Ref)> = done.fonts.iter().map(|f| (f.name.clone(), editfont::write(&mut out, &mut alloc, f))).collect();
                        // pictures painted under black boxes (R3c): new objects, flate RGB; the old ones are left out by the copier
                        let mut images: Vec<(String, Ref)> = Vec::new();
                        for (k, p) in done.pics.iter().enumerate() {
                            // a stencil (R6d-2): new 1 bit image mask, the coverage under the boxes is gone
                            if p.stencil {
                                let bits = p.alpha.as_ref().map(crate::textedit::stencil_bits).unwrap_or_else(|| Err("A stencil picture lost its data.".to_owned()));
                                let bits = bits.map_err(|why| format!("Text edits of \"{}\" page {} cannot be saved. {why}", source.name, index + 1))?;
                                let (w, h) = p.alpha.as_ref().map_or((0, 0), |a| (a.w, a.h));
                                let (id, z) = (alloc.next(), imgpage::flate(&bits));
                                let mut x = out.image_xobject(id, &z);
                                x.width(w as i32).height(h as i32).bits_per_component(1).image_mask(true);
                                x.filter(Filter::FlateDecode);
                                x.finish();
                                images.push((crate::textedit::new_name(k), id));
                                continue;
                            }
                            // transparency (R6d): a new gray soft mask of its own size, painted opaque under the boxes
                            let mask = p.alpha.as_ref().map(|a| {
                                let (mid, mz) = (alloc.next(), imgpage::flate(&a.data));
                                let mut m = out.image_xobject(mid, &mz);
                                m.width(a.w as i32).height(a.h as i32).bits_per_component(8);
                                m.color_space().device_gray();
                                m.filter(Filter::FlateDecode);
                                m.finish();
                                mid
                            });
                            let (id, z) = (alloc.next(), imgpage::flate(&p.rgb));
                            let mut x = out.image_xobject(id, &z);
                            x.width(p.w as i32).height(p.h as i32).bits_per_component(8);
                            x.color_space().device_rgb();
                            x.filter(Filter::FlateDecode);
                            if let Some(m) = mask {
                                x.s_mask(m);
                            }
                            x.finish();
                            images.push((crate::textedit::new_name(k), id));
                        }
                        // forms written again with their glyphs cut (R6c-3c): new objects, the originals left out
                        let (form_adds, form_gone) = copier.cut_forms(&mut out, &mut alloc, &src_page.resources().x_objects, &done.forms, &done.content).map_err(|why| format!("Text edits of \"{}\" page {} cannot be saved. {why}", source.name, index + 1))?;
                        images.extend(form_adds);
                        let mut replaced = done.replaced.clone();
                        replaced.extend(form_gone);
                        // scrub mode (R6a): the XObjects this page does not draw are not copied
                        let used = if scrub { Some(crate::textedit::do_names(&done.content)) } else { None };
                        Some(Edit { stream, fonts, images, dropped: replaced, used, font_cuts: done.font_cuts.clone() })
                    }
                    None => None,
                };
                copier.page(&mut out, &mut alloc, src_page, id, tree, *own, &annots, place.as_ref(), layer, edited);
            }
            PageSrc::Image { source } => {
                let SourceKind::Image { data, info } = &source.kind else {
                    return Err(format!("\"{}\" is not a picture.", source.name));
                };
                let img = match images.get(&(source.id, page.crop, page.skew)) {
                    Some(img) => *img,
                    None => {
                        let cap: Option<&dyn Fn(u32, u32) -> Option<(u32, u32)>> = cap_fn.as_ref().map(|f| f as &dyn Fn(u32, u32) -> Option<(u32, u32)>);
                        let made = if page.crop.is_some() || page.skew != 0 {
                            imgpage::embed_shown(&mut out, &mut alloc, data, info, page.skew_deg(), page.crop, o.mode, o.quality, cap)
                        } else {
                            imgpage::embed(&mut out, &mut alloc, data, info, o.mode, o.quality, cap)
                        };
                        let img = made.map_err(|e| format!("\"{}\": {e}", source.name))?;
                        images.insert((source.id, page.crop, page.skew), img);
                        img
                    }
                };
                if img.w == 0 || img.h == 0 {
                    return Err(format!("\"{}\" is a picture without pixels.", source.name));
                }
                let text = o.text.as_ref().and_then(|t| t.get(page, *own));
                image_page(&mut out, &mut alloc, id, tree, img, *own, o, text.as_ref(), &mut font);
            }
        }
    }
    if let Some(f) = font {
        let mut d = out.indirect(f).dict();
        d.pair(Name(b"Type"), Name(b"Font")).pair(Name(b"Subtype"), Name(b"Type1")).pair(Name(b"BaseFont"), Name(b"Helvetica")).pair(Name(b"Encoding"), Name(b"WinAnsiEncoding"));
        d.finish();
    }
    // the form fields of all files (before `finish`, which writes the objects their values point to)
    let fields = form.write(&mut out, &mut alloc, &mut copiers);
    // in order of first use: the same list gives the same file every time (R53)
    for sid in &order {
        if let Some(copier) = copiers.get_mut(sid) {
            copier.finish(&mut out, &mut alloc)?;
        }
    }
    // R10: a stream that did not decrypt would leave blank or broken pages with no word: nothing is saved instead
    if copiers.values().any(|c| c.unreadable() > 0) {
        return Err("A page of a protected PDF could not be read (its contents did not decrypt). Nothing was saved.".to_owned());
    }
    // bookmarks of the sources, pruned to the pages that are in the file (I2)
    let mut tree_out = outline::Out::default();
    for sid in &order {
        if let Some(c) = copiers.get_mut(sid) {
            c.outline(&targets, &cut, &mut tree_out);
        }
    }
    dropped.marks += tree_out.lost;
    let outlines = outline::write(&mut out, &mut alloc, &tree_out)?;
    {
        let mut cat = out.catalog(catalog);
        cat.pages(tree);
        if let Some(f) = fields {
            cat.insert(Name(b"AcroForm")).primitive(f);
        }
        if let Some(r) = outlines {
            cat.outlines(r);
        }
    }
    out.pages(tree).kids(kids.iter().copied()).count(kids.len() as i32);
    // Author, Subject and Keywords only when every PDF page comes from one file; pictures and blank pages do not count
    let meta = match order.as_slice() {
        [only] => copiers.get(only).map(|c| c.pdf().metadata()),
        _ => None,
    };
    if !o.meta.strip {
        let title = if o.meta.title.is_empty() { &o.title } else { &o.meta.title };
        let mut doc = out.document_info(info);
        doc.title(TextStr(title)).producer(TextStr("PDF Page Sorter")).creator(TextStr("PDF Page Sorter"));
        // typed text wins over the copy of the one source
        let typed = [(&b"Author"[..], &o.meta.author), (b"Subject", &o.meta.subject), (b"Keywords", &o.meta.keywords)];
        for (key, value) in typed {
            if !value.is_empty() {
                doc.pair(Name(key), TextStr(value));
            }
        }
        if let Some(m) = meta {
            for (key, value) in [(&b"Author"[..], &m.author), (b"Subject", &m.subject), (b"Keywords", &m.keywords)] {
                if typed.iter().any(|(k, t)| *k == key && !t.is_empty()) {
                    continue;
                }
                if let Some(v) = value {
                    doc.pair(Name(key), Str(&v[..]));
                }
            }
        }
        doc.finish();
    }
    out.finish()
}

/// Writes the content stream of a text layer and gives it with the shared font; `None` when there is nothing to write.
fn text_stream(out: &mut Sink<'_>, alloc: &mut Alloc, font: &mut Option<Ref>, pt: &PageText, geo: &Geometry) -> Option<Layer> {
    let bytes = textlayer::content(&pt.lines, geo);
    if bytes.is_empty() {
        return None;
    }
    let stream = alloc.next();
    out.stream(stream, &bytes);
    let font = *font.get_or_insert_with(|| alloc.next());
    Some(Layer { stream, font })
}

/// A page with the picture centred and as large as the margins allow (html `drawImage`). `text` = recognised lines of
/// the picture as shown (turn included): written as a hidden layer over it.
#[allow(clippy::too_many_arguments)]
fn image_page(out: &mut Sink<'_>, alloc: &mut Alloc, id: Ref, tree: Ref, img: Img, own: u16, o: &Options, text: Option<&PageText>, font: &mut Option<Ref>) {
    // the page box is made for the picture as shown; a picture that is stored sideways (EXIF turn) gets the
    // box turned back, and the page turn shows it upright
    let sideways = img.turn == 90 || img.turn == 270;
    let (shown_w, shown_h) = if sideways { (img.lh, img.lw) } else { (img.lw, img.lh) };
    let (pw, ph, m) = page_dims(shown_w as f32, shown_h as f32, o);
    let (bw, bh) = if sideways { (ph, pw) } else { (pw, ph) };
    let (iw, ih) = (img.lw as f32, img.lh as f32);
    let s = ((bw - 2.0 * m) / iw).min((bh - 2.0 * m) / ih);
    let (w, h) = (iw * s, ih * s);
    let mut c = Content::new();
    c.save_state();
    c.transform([w, 0.0, 0.0, h, (bw - w) / 2.0, (bh - h) / 2.0]);
    c.x_object(Name(b"Im0"));
    c.restore_state();
    let mut body: Vec<u8> = c.finish().to_vec();
    let turn = (i32::from(img.turn) + i32::from(own)).rem_euclid(360);
    let mut layer_font = None;
    if let Some(pt) = text {
        let geo = Geometry { x: (bw - w) / 2.0, y: (bh - h) / 2.0, w, h, rotate: turn as u32, px_w: pt.px_w, px_h: pt.px_h };
        let bytes = textlayer::content(&pt.lines, &geo);
        if !bytes.is_empty() {
            body.extend_from_slice(&bytes);
            layer_font = Some(*font.get_or_insert_with(|| alloc.next()));
        }
    }
    let content = alloc.next();
    out.stream(content, &body);
    let mut page = out.page(id);
    page.parent(tree).media_box(Rect::new(0.0, 0.0, bw, bh)).contents(content);
    {
        let mut res = page.resources();
        res.x_objects().pair(Name(b"Im0"), img.id);
        if let Some(f) = layer_font {
            res.fonts().pair(Name(FONT_NAME.as_bytes()), f);
        }
    }
    if turn != 0 {
        page.rotate(turn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizes_needs_a_fixed_size() {
        let on = Options { fit_pdf: true, ..Options::default() };
        assert!(!resizes(&on), "fit to image: no resize");
        assert!(resizes(&Options { size: Size::A4, ..on.clone() }));
        assert!(resizes(&Options { size: Size::IndianLegal, ..on.clone() }));
        assert!(!resizes(&Options { size: Size::A4, fit_pdf: false, ..on }));
    }

    #[test]
    fn dims() {
        let o = Options::default();
        // 800 x 1200 px = 600 x 900 pt, too long for A4 with 18 pt margins: scaled
        let (w, h, m) = page_dims(800.0, 1200.0, &o);
        assert_eq!(m, 18.0);
        assert!((h - 841.89).abs() < 0.01);
        assert!((w - (600.0 * (805.89 / 900.0) + 36.0)).abs() < 0.01);
        // small picture keeps its size
        let (w, h, _) = page_dims(100.0, 100.0, &o);
        assert!((w - 111.0).abs() < 0.01 && (h - 111.0).abs() < 0.01);
        let a4 = Options { size: Size::A4, ..Options::default() };
        assert_eq!(page_dims(1000.0, 500.0, &a4).0, 841.89);
        assert_eq!(page_dims(500.0, 1000.0, &a4).0, 595.28);
    }
}
