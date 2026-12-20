//! Builds the output PDF from the page list (html `buildCore`, 1268-1393).
//! PDF pages are copied as they are (own size, rotation = base + own turn), or put on pages of the chosen size
//! (`resizes`); pictures get a page of their own; blank pages are empty pages. Pages used twice share their data.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::Arc;

use pdf_writer::{Content, Finish, Name, Rect, Ref, Str, TextStr};

use super::copier::{Alloc, Copier};
use super::imgpage::{self, Img};
use super::links::Targets;
use super::outline;
use super::place;
use super::sink::Sink;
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
}

impl Default for Options {
    /// The html defaults: fit to image (max A4), auto, small margin.
    fn default() -> Self {
        Self { size: Size::FitA4, orient: Orient::Auto, margin: 18.0, mode: Mode::Original, quality: 92, fit_pdf: false, title: "combined".into() }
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
/// `dropped` is increased by the number of links left out (I2: not allowed, or their page is not in the file).
pub fn build(list: &[(Arc<Page>, u16)], o: &Options, w: &mut dyn Write, dropped: &mut usize, progress: &mut dyn FnMut(usize, usize) -> bool) -> Result<u64, String> {
    crate::guard::run(|| build_pdf(list, o, w, dropped, progress)).unwrap_or_else(|_| Err("A page could not be copied (internal error). Nothing was saved.".to_owned()))
}

fn build_pdf(list: &[(Arc<Page>, u16)], o: &Options, w: &mut dyn Write, dropped: &mut usize, progress: &mut dyn FnMut(usize, usize) -> bool) -> Result<u64, String> {
    let mut out = Sink::new(w);
    let mut alloc = Alloc::new();
    let catalog = alloc.next();
    let tree = alloc.next();
    let info = alloc.next();
    let mut copiers: HashMap<u64, Copier<'_>> = HashMap::new();
    // a picture is embedded once per source, crop and skew
    let mut images: HashMap<(u64, Option<Crop>, i16), Img> = HashMap::new();
    // every output page gets its number first, so a link can point to a page that comes later (I2)
    let kids: Vec<Ref> = list.iter().map(|_| alloc.next()).collect();
    let mut targets = Targets::new();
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
                let copier = copiers.entry(source.id).or_insert_with(|| Copier::new(pdf, source.id));
                let place = place::place(src_page, *own, o, page.skew_deg());
                let annots = copier.links(&mut out, &mut alloc, src_page, &targets, dropped, place.as_ref());
                copier.page(&mut out, &mut alloc, src_page, id, tree, *own, &annots, place.as_ref());
            }
            PageSrc::Image { source } => {
                let SourceKind::Image { data, info } = &source.kind else {
                    return Err(format!("\"{}\" is not a picture.", source.name));
                };
                let img = match images.get(&(source.id, page.crop, page.skew)) {
                    Some(img) => *img,
                    None => {
                        let made = if page.crop.is_some() || page.skew != 0 {
                            imgpage::embed_shown(&mut out, &mut alloc, data, info, page.skew_deg(), page.crop, o.mode, o.quality)
                        } else {
                            imgpage::embed(&mut out, &mut alloc, data, info, o.mode, o.quality)
                        };
                        let img = made.map_err(|e| format!("\"{}\": {e}", source.name))?;
                        images.insert((source.id, page.crop, page.skew), img);
                        img
                    }
                };
                if img.w == 0 || img.h == 0 {
                    return Err(format!("\"{}\" is a picture without pixels.", source.name));
                }
                image_page(&mut out, &mut alloc, id, tree, img, *own, o);
            }
        }
    }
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
            c.outline(&targets, &mut tree_out);
        }
    }
    let outlines = outline::write(&mut out, &mut alloc, &tree_out)?;
    {
        let mut cat = out.catalog(catalog);
        cat.pages(tree);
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
    let mut doc = out.document_info(info);
    doc.title(TextStr(&o.title)).producer(TextStr("PDF Page Sorter")).creator(TextStr("PDF Page Sorter"));
    if let Some(m) = meta {
        for (key, value) in [(&b"Author"[..], &m.author), (b"Subject", &m.subject), (b"Keywords", &m.keywords)] {
            if let Some(v) = value {
                doc.pair(Name(key), Str(&v[..]));
            }
        }
    }
    doc.finish();
    out.finish()
}

/// A page with the picture centred and as large as the margins allow (html `drawImage`).
fn image_page(out: &mut Sink<'_>, alloc: &mut Alloc, id: Ref, tree: Ref, img: Img, own: u16, o: &Options) {
    // the page box is made for the picture as shown; a picture that is stored sideways (EXIF turn) gets the
    // box turned back, and the page turn shows it upright
    let sideways = img.turn == 90 || img.turn == 270;
    let (shown_w, shown_h) = if sideways { (img.h, img.w) } else { (img.w, img.h) };
    let (pw, ph, m) = page_dims(shown_w as f32, shown_h as f32, o);
    let (bw, bh) = if sideways { (ph, pw) } else { (pw, ph) };
    let (iw, ih) = (img.w as f32, img.h as f32);
    let s = ((bw - 2.0 * m) / iw).min((bh - 2.0 * m) / ih);
    let (w, h) = (iw * s, ih * s);
    let mut c = Content::new();
    c.save_state();
    c.transform([w, 0.0, 0.0, h, (bw - w) / 2.0, (bh - h) / 2.0]);
    c.x_object(Name(b"Im0"));
    c.restore_state();
    let body = c.finish();
    let content = alloc.next();
    out.stream(content, &body);
    let mut page = out.page(id);
    page.parent(tree).media_box(Rect::new(0.0, 0.0, bw, bh)).contents(content);
    page.resources().x_objects().pair(Name(b"Im0"), img.id);
    let turn = (i32::from(img.turn) + i32::from(own)).rem_euclid(360);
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
