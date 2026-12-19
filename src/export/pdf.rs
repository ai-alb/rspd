//! Builds the output PDF from the page list (html `buildCore`, 1268-1393).
//! PDF pages are copied as they are (own size, rotation = base + own turn); pictures get a page of their own;
//! blank pages are empty pages. Pages used twice share their data.

use std::collections::HashMap;
use std::io::Write;
use std::sync::Arc;

use pdf_writer::{Content, Finish, Name, Rect, Ref, TextStr};

use super::copier::{Alloc, Copier};
use super::imgpage::{self, Img};
use super::sink::Sink;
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
    pub title: String,
}

impl Default for Options {
    /// The html defaults: fit to image (max A4), auto, small margin.
    fn default() -> Self {
        Self { size: Size::FitA4, orient: Orient::Auto, margin: 18.0, mode: Mode::Original, quality: 92, title: "combined".into() }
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

/// `Err` text `Cancelled` when `progress` returned false.
pub const CANCELLED: &str = "Cancelled";

/// Writes the PDF to `w` as it is made (R8: the file is never whole in memory) and returns its size.
/// `progress(done, total)` is called before each page; return false to stop. On `Err` what `w` got is garbage.
pub fn build(list: &[(Arc<Page>, u16)], o: &Options, w: &mut dyn Write, progress: &mut dyn FnMut(usize, usize) -> bool) -> Result<u64, String> {
    crate::guard::run(|| build_pdf(list, o, w, progress)).unwrap_or_else(|_| Err("A page could not be copied (internal error). Nothing was saved.".to_owned()))
}

fn build_pdf(list: &[(Arc<Page>, u16)], o: &Options, w: &mut dyn Write, progress: &mut dyn FnMut(usize, usize) -> bool) -> Result<u64, String> {
    let mut out = Sink::new(w);
    let mut alloc = Alloc::new();
    let catalog = alloc.next();
    let tree = alloc.next();
    let info = alloc.next();
    let mut copiers: HashMap<u64, Copier<'_>> = HashMap::new();
    let mut images: HashMap<u64, Img> = HashMap::new();
    let mut kids: Vec<Ref> = Vec::with_capacity(list.len());
    for (n, (page, own)) in list.iter().enumerate() {
        if !progress(n, list.len()) {
            return Err(CANCELLED.into());
        }
        out.ok()?;
        let id = alloc.next();
        kids.push(id);
        match &page.src {
            PageSrc::Blank { .. } => {
                let mut w = out.page(id);
                w.parent(tree).media_box(Rect::new(0.0, 0.0, page.w, page.h));
                w.resources(); // empty, as a page needs the entry
                if *own != 0 {
                    w.rotate(i32::from(*own));
                }
            }
            PageSrc::Pdf { source, index } => {
                let SourceKind::Pdf { pdf, .. } = &source.kind else {
                    return Err(format!("\"{}\" is not a PDF.", source.name));
                };
                let src_page = pdf.pages().get(*index).ok_or_else(|| format!("\"{}\" has no page {}.", source.name, index + 1))?;
                let copier = copiers.entry(source.id).or_insert_with(|| Copier::new(pdf));
                copier.page(&mut out, &mut alloc, src_page, id, tree, *own);
            }
            PageSrc::Image { source } => {
                let SourceKind::Image { data, info } = &source.kind else {
                    return Err(format!("\"{}\" is not a picture.", source.name));
                };
                let img = match images.get(&source.id) {
                    Some(img) => *img,
                    None => {
                        let img = imgpage::embed(&mut out, &mut alloc, data, info, o.mode, o.quality).map_err(|e| format!("\"{}\": {e}", source.name))?;
                        images.insert(source.id, img);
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
    for copier in copiers.values_mut() {
        copier.finish(&mut out, &mut alloc)?;
    }
    // R10: a stream that did not decrypt would leave blank or broken pages with no word: nothing is saved instead
    if copiers.values().any(|c| c.unreadable() > 0) {
        return Err("A page of a protected PDF could not be read (its contents did not decrypt). Nothing was saved.".to_owned());
    }
    out.catalog(catalog).pages(tree);
    out.pages(tree).kids(kids.iter().copied()).count(kids.len() as i32);
    let mut doc = out.document_info(info);
    doc.title(TextStr(&o.title)).producer(TextStr("PDF Page Sorter")).creator(TextStr("PDF Page Sorter"));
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
