//! Size of the image export before it is made (html `estimateImgs`, `asIs`, `imgPx`, `jpgBpp`, `measure`, 1140-1266).
//! Pure sums: `Facts` says what is known of one page (read once, `imgfacts.rs`), the functions here do the rest.
//! A page the export saves as it is counts its exact bytes; the others use bytes per pixel, from the html figures
//! or from sample pages that were really made (`Calib`).

use super::imgs::{self, Dpi, Format};
use crate::io::imghead::ImgKind;

/// A picture drawn on a PDF page (html `analyzePdf` image info, 1090-1140).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pic {
    /// Pixels.
    pub w: f64,
    pub h: f64,
    /// Bytes the picture takes in the file (decrypted, still compressed).
    pub bytes: u64,
    /// JPEG (DCT) or JPEG 2000 coded: a photo or a scan.
    pub jpeg: bool,
    /// JPEG (DCT) coded.
    pub dct: bool,
    /// The page draws exactly one picture.
    pub one: bool,
    /// Name of the coding for the card badge (html `CODEC`).
    pub codec: &'static str,
}

/// What a page is.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// A picture file.
    Picture { file: ImgKind, bytes: u64 },
    /// A PDF page: its biggest picture, pixels per point of its sharpest picture, and the size of the JPEG when the page
    /// is one plain JPEG (what `Originals` saves).
    Pdf { pic: Option<Pic>, native: Option<f64>, raw: Option<u64> },
    Blank,
}

/// One page of the list.
#[derive(Clone, Debug, PartialEq)]
pub struct Facts {
    pub what: What,
    /// Size after the own turn: pixels for a picture, points for a PDF or blank page.
    pub w: f64,
    pub h: f64,
    /// The own turn is not 0.
    pub turned: bool,
    /// The page shows a crop of its picture.
    pub crop: bool,
}

/// Flat pages (text, drawings, blank) come out far smaller than pages with a picture.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Class {
    Flat,
    Pic,
}

/// Bytes per pixel measured on sample pages for the options they were made with.
#[derive(Clone, Debug, PartialEq)]
pub struct Calib {
    pub format: Format,
    pub dpi: Dpi,
    pub quality: u8,
    pub flat: Option<f64>,
    pub pic: Option<f64>,
    /// Sample pages made.
    pub n: usize,
}

impl Calib {
    /// The figures are for these options.
    pub fn fits(&self, format: Format, dpi: Dpi, quality: u8) -> bool {
        self.format == format && self.dpi == dpi && self.quality == quality
    }

    /// `parts` = (class, bytes, pixels) of each sample page made.
    pub fn new(format: Format, dpi: Dpi, quality: u8, parts: &[(Class, u64, u64)]) -> Self {
        let sum = |want: Class| {
            let (b, p) = parts.iter().filter(|(c, _, _)| *c == want).fold((0.0, 0.0), |(b, p), (_, pb, pp)| (b + *pb as f64, p + *pp as f64));
            (p > 0.0).then(|| b / p)
        };
        Self { format, dpi, quality, flat: sum(Class::Flat), pic: sum(Class::Pic), n: parts.len() }
    }
}

/// The estimate of a list.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub bytes: f64,
    /// Bytes of the originals (picture files, biggest picture of a PDF page), and how many pages have one.
    pub orig: u64,
    pub orig_pages: usize,
}

/// Bytes per pixel of a typical photo as JPEG at quality `q` (0 to 1), interpolated (html `jpgBpp`).
pub fn jpg_bpp(q: f64) -> f64 {
    const T: [(f64, f64); 5] = [(0.5, 0.08), (0.6, 0.11), (0.75, 0.17), (0.92, 0.4), (1.0, 0.7)];
    if q <= T[0].0 {
        return T[0].1;
    }
    for i in 1..T.len() {
        if q <= T[i].0 {
            let (a, b) = (T[i - 1], T[i]);
            return a.1 + (b.1 - a.1) * (q - a.0) / (b.0 - a.0);
        }
    }
    T[T.len() - 1].1
}

/// Bytes when the page is saved without making a new picture (the same cases as `render::make`): exact, except a JPEG
/// turned by the lossless DCT turn (I7), which comes out a little smaller than the file (`optimize`, R58).
pub fn as_is(f: &Facts, format: Format, dpi: Dpi) -> Option<u64> {
    if f.turned && !f.crop && format == Format::Originals {
        // the turn works on whole blocks: both sides on the 16 px grid always pass (`lossless::turn_jpeg`, `perfect`)
        if let What::Picture { file: ImgKind::Jpeg, bytes } = &f.what {
            if *bytes > 0 && f.w >= 16.0 && f.h >= 16.0 && f.w % 16.0 == 0.0 && f.h % 16.0 == 0.0 {
                return Some(*bytes);
            }
        }
    }
    if f.turned || f.crop {
        return None;
    }
    match &f.what {
        What::Picture { file, bytes } => {
            let same = match format {
                Format::Originals => true,
                Format::Png => *file == ImgKind::Png,
                Format::Jpeg => *file == ImgKind::Jpeg,
                Format::Webp => *file == ImgKind::Webp,
            };
            (same && (format == Format::Originals || imgs::pic_as_is(dpi, f.w as u32, f.h as u32)) && *bytes > 0).then_some(*bytes)
        }
        What::Pdf { raw, .. } if format == Format::Originals => *raw,
        _ => None,
    }
}

pub fn class(f: &Facts) -> Class {
    match &f.what {
        What::Blank | What::Pdf { pic: None, .. } => Class::Flat,
        _ => Class::Pic,
    }
}

/// Pixels of the picture the page gives, from the same scale rules as the export (html `imgPx`).
pub fn pixels(f: &Facts, dpi: Dpi) -> f64 {
    let (w, h) = (f.w.max(1.0), f.h.max(1.0));
    let sc = match &f.what {
        What::Picture { .. } => imgs::pic_scale(dpi, w, h),
        What::Pdf { native, .. } => imgs::pdf_scale(dpi, w, h, *native),
        What::Blank => imgs::pdf_scale(dpi, w, h, None),
    };
    w * h * sc * sc
}

/// What a picture is made from: stored bytes and pixels of a JPEG scan (0 when none), and whether it is a photo.
fn source(f: &Facts) -> (f64, f64, bool) {
    match &f.what {
        What::Picture { file: ImgKind::Jpeg, bytes } => (*bytes as f64, f.w * f.h, true),
        What::Pdf { pic: Some(p), .. } => (if p.one && p.dct { p.bytes as f64 } else { 0.0 }, p.w * p.h, p.jpeg),
        _ => (0.0, 0.0, false),
    }
}

/// Bytes of one page. `quality` is 1 to 100.
pub fn page_bytes(f: &Facts, format: Format, dpi: Dpi, quality: u8, cal: Option<&Calib>) -> f64 {
    if let Some(b) = as_is(f, format, dpi) {
        return b as f64;
    }
    let q = f64::from(quality) / 100.0;
    let enc = if format == Format::Originals { Format::Jpeg } else { format };
    let px = pixels(f, dpi);
    let cls = class(f);
    if let Some(bpp) = cal.and_then(|c| if cls == Class::Flat { c.flat } else { c.pic }) {
        return px * bpp;
    }
    if cls == Class::Flat {
        return px
            * match enc {
                Format::Png => 0.02,
                Format::Webp => 0.006,
                _ => 0.008,
            };
    }
    let (src_b, src_px, photo) = source(f);
    if enc != Format::Png && src_b > 0.0 && src_px > 0.0 {
        // a JPEG scan made into another JPEG or WebP stays close to its stored size
        let k = (jpg_bpp(q) / jpg_bpp(0.8)).clamp(0.3, 1.6);
        return src_b * (px / src_px) * if enc == Format::Webp { 0.75 } else { 0.92 } * k;
    }
    px * match enc {
        Format::Png => {
            if photo {
                1.0
            } else {
                0.8
            }
        }
        Format::Webp => 0.22,
        _ => jpg_bpp(q) * 0.5,
    }
}

/// Bytes of the original of a page (html `origOf`), 0 when it has none.
pub fn orig_bytes(f: &Facts) -> u64 {
    match &f.what {
        What::Picture { bytes, .. } => *bytes,
        What::Pdf { pic: Some(p), .. } => p.bytes,
        _ => 0,
    }
}

/// Sum over the pages (html `estimateImgs` + `origBytes`).
pub fn estimate<'a>(list: impl Iterator<Item = &'a Facts>, format: Format, dpi: Dpi, quality: u8, cal: Option<&Calib>) -> Size {
    let mut size = Size::default();
    for f in list {
        size.bytes += page_bytes(f, format, dpi, quality, cal);
        let o = orig_bytes(f);
        if o > 0 {
            size.orig += o;
            size.orig_pages += 1;
        }
    }
    size
}

/// How many times bigger than the originals PNG gets, when that is more than 3 (html `warnOn`, `bt / bo.b > 3`).
pub fn png_ratio(size: &Size, format: Format) -> Option<f64> {
    if format != Format::Png || size.orig_pages == 0 || size.orig == 0 {
        return None;
    }
    let r = size.bytes / size.orig as f64;
    (r > 3.0).then_some(r)
}

/// Up to 3 pages of each class that are really made (not saved as they are): first, middle, last (html `pick`).
/// `list` = (index, facts).
pub fn samples<'a>(list: impl Iterator<Item = (usize, &'a Facts)>, format: Format, dpi: Dpi) -> Vec<(usize, Class)> {
    let (mut flat, mut pic) = (Vec::new(), Vec::new());
    for (i, f) in list {
        if as_is(f, format, dpi).is_none() {
            if class(f) == Class::Flat {
                flat.push(i);
            } else {
                pic.push(i);
            }
        }
    }
    let pick = |v: Vec<usize>| -> Vec<usize> {
        if v.len() <= 3 {
            v
        } else {
            vec![v[0], v[v.len() >> 1], v[v.len() - 1]]
        }
    };
    let mut out: Vec<(usize, Class)> = pick(flat).into_iter().map(|i| (i, Class::Flat)).collect();
    out.extend(pick(pic).into_iter().map(|i| (i, Class::Pic)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pdf(w: f64, h: f64, pic: Option<Pic>, raw: Option<u64>) -> Facts {
        Facts { what: What::Pdf { pic, native: None, raw }, w, h, turned: false, crop: false }
    }

    fn scan() -> Pic {
        Pic { w: 2480.0, h: 3508.0, bytes: 600_000, jpeg: true, dct: true, one: true, codec: "JPEG" }
    }

    #[test]
    fn bpp_table() {
        assert!((jpg_bpp(0.3) - 0.08).abs() < 1e-9);
        assert!((jpg_bpp(0.92) - 0.4).abs() < 1e-9);
        assert!((jpg_bpp(1.0) - 0.7).abs() < 1e-9);
        assert!((jpg_bpp(0.835) - (0.17 + 0.23 * (0.835 - 0.75) / 0.17)).abs() < 1e-9);
        assert!((jpg_bpp(2.0) - 0.7).abs() < 1e-9);
    }

    #[test]
    fn exact_when_as_is() {
        let jpg = Facts { what: What::Picture { file: ImgKind::Jpeg, bytes: 5000 }, w: 1000.0, h: 800.0, turned: false, crop: false };
        assert_eq!(as_is(&jpg, Format::Jpeg, Dpi::Full), Some(5000));
        assert_eq!(as_is(&jpg, Format::Originals, Dpi::Auto), Some(5000));
        // too big for Auto: made again
        let big = Facts { w: 4000.0, h: 3000.0, ..jpg.clone() };
        assert_eq!(as_is(&big, Format::Jpeg, Dpi::Auto), None);
        assert_eq!(as_is(&big, Format::Png, Dpi::Full), None);
        let turned = Facts { turned: true, ..jpg.clone() };
        assert_eq!(as_is(&turned, Format::Originals, Dpi::Full), None);
        // R58: sides on the 16 px grid: the lossless turn keeps about the file size; a crop never does
        let grid = Facts { w: 1024.0, h: 768.0, turned: true, ..jpg.clone() };
        assert_eq!(as_is(&grid, Format::Originals, Dpi::Full), Some(5000));
        assert_eq!(as_is(&grid, Format::Jpeg, Dpi::Full), None);
        assert_eq!(as_is(&Facts { crop: true, ..grid }, Format::Originals, Dpi::Full), None);
        let page = pdf(595.0, 842.0, Some(scan()), Some(600_000));
        assert_eq!(as_is(&page, Format::Originals, Dpi::Full), Some(600_000));
        assert_eq!(as_is(&page, Format::Jpeg, Dpi::Full), None);
    }

    #[test]
    fn models() {
        // blank page, JPEG: flat figure
        let blank = Facts { what: What::Blank, w: 595.0, h: 842.0, turned: false, crop: false };
        let px = pixels(&blank, Dpi::At(72));
        assert!((px - 595.0 * 842.0).abs() < 1.0);
        assert!((page_bytes(&blank, Format::Jpeg, Dpi::At(72), 92, None) - px * 0.008).abs() < 1e-6);
        assert!((page_bytes(&blank, Format::Png, Dpi::At(72), 92, None) - px * 0.02).abs() < 1e-6);
        // JPEG scan to JPEG: stored size x pixel ratio x .92 x quality factor
        let page = Facts { what: What::Pdf { pic: Some(scan()), native: Some(2480.0 / 595.0), raw: None }, w: 595.0, h: 842.0, turned: false, crop: false };
        let b = page_bytes(&page, Format::Jpeg, Dpi::Full, 80, None);
        assert!((b - 600_000.0 * 0.92).abs() < 600_000.0 * 0.02, "{b}");
        // not a one-picture JPEG: photo figure
        let two = Facts { what: What::Pdf { pic: Some(Pic { one: false, ..scan() }), native: None, raw: None }, ..page.clone() };
        let p2 = pixels(&two, Dpi::At(150));
        assert!((page_bytes(&two, Format::Png, Dpi::At(150), 92, None) - p2).abs() < 1e-6);
        assert!((page_bytes(&two, Format::Webp, Dpi::At(150), 92, None) - p2 * 0.22).abs() < 1e-6);
    }

    #[test]
    fn calibration_wins() {
        let page = pdf(595.0, 842.0, Some(scan()), None);
        let cal = Calib::new(Format::Jpeg, Dpi::Full, 92, &[(Class::Pic, 1000, 10_000), (Class::Pic, 3000, 10_000)]);
        assert_eq!(cal.n, 2);
        assert!((cal.pic.unwrap() - 0.2).abs() < 1e-12);
        assert_eq!(cal.flat, None);
        assert!(cal.fits(Format::Jpeg, Dpi::Full, 92));
        assert!(!cal.fits(Format::Png, Dpi::Full, 92));
        let b = page_bytes(&page, Format::Jpeg, Dpi::Full, 92, Some(&cal));
        assert!((b - pixels(&page, Dpi::Full) * 0.2).abs() < 1e-6);
        // a flat page has no figure: the model stays
        let blank = Facts { what: What::Blank, w: 100.0, h: 100.0, turned: false, crop: false };
        assert!((page_bytes(&blank, Format::Jpeg, Dpi::At(72), 92, Some(&cal)) - pixels(&blank, Dpi::At(72)) * 0.008).abs() < 1e-9);
    }

    #[test]
    fn sums_and_warning() {
        let png = Facts { what: What::Picture { file: ImgKind::Jpeg, bytes: 100_000 }, w: 2000.0, h: 1500.0, turned: false, crop: false };
        let list = [png.clone(), png];
        let size = estimate(list.iter(), Format::Png, Dpi::Full, 92, None);
        assert_eq!(size.orig, 200_000);
        assert_eq!(size.orig_pages, 2);
        // photo as PNG: 1 byte per pixel = 6 MB for 200 KB of originals
        assert!((size.bytes - 6_000_000.0).abs() < 1.0);
        assert!(png_ratio(&size, Format::Png).unwrap() > 29.0);
        assert_eq!(png_ratio(&size, Format::Jpeg), None);
        let none = estimate([Facts { what: What::Blank, w: 100.0, h: 100.0, turned: false, crop: false }].iter(), Format::Png, Dpi::At(72), 92, None);
        assert_eq!(png_ratio(&none, Format::Png), None);
    }

    #[test]
    fn sample_pick() {
        let blank = Facts { what: What::Blank, w: 100.0, h: 100.0, turned: false, crop: false };
        let page = pdf(595.0, 842.0, Some(scan()), None);
        let raw = pdf(595.0, 842.0, Some(scan()), Some(600_000));
        let mut list = vec![blank.clone()];
        for _ in 0..8 {
            list.push(page.clone());
        }
        list.push(raw);
        let s = samples(list.iter().enumerate(), Format::Jpeg, Dpi::Full);
        assert_eq!(s, vec![(0, Class::Flat), (1, Class::Pic), (5, Class::Pic), (9, Class::Pic)]);
        // Originals: the raw JPEG page is saved as it is, so it is no sample
        let s = samples(list.iter().enumerate(), Format::Originals, Dpi::Full);
        assert_eq!(s, vec![(0, Class::Flat), (1, Class::Pic), (5, Class::Pic), (8, Class::Pic)]);
    }
}
