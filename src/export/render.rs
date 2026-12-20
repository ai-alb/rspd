//! Makes the file of one page for the image export: copies the original, renders, encodes
//! (html `pageCanvas` + `toBlob` + `exportImages`, 1459-1575).

use hayro::hayro_interpret::InterpreterSettings;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::peniko::ImageAlphaType;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};
use hayro_syntax::Pdf;
use image::codecs::png::PngEncoder;
use image::imageops::{self, FilterType};
use image::{DynamicImage, ExtendedColorType, ImageEncoder, Rgb, RgbImage};

use super::imgs::{self, Dpi, Format};
use super::orig;
use super::webp;
use crate::io::imghead::ImgKind;
use crate::io::orient;
use crate::model::crop::Crop;
use crate::model::keep::Keep;
use crate::model::page::{Page, PageSrc};
use crate::model::source::SourceKind;

/// The options that decide how a page is made.
#[derive(Clone, Copy)]
pub struct Settings {
    pub format: Format,
    pub dpi: Dpi,
    /// JPEG quality 1 to 100.
    pub quality: u8,
}

/// One finished file.
pub struct Made {
    pub bytes: Vec<u8>,
    /// `Originals` was asked but the page had to be rendered as JPEG (html `fell`).
    pub rendered: bool,
    /// Pixels of the picture made; 0 when the original was saved as it is.
    pub pixels: u64,
}

fn kind_ext(kind: ImgKind) -> &'static str {
    match kind {
        ImgKind::Jpeg => "jpg",
        ImgKind::Png => "png",
        ImgKind::Webp => "webp",
        ImgKind::Gif => "gif",
        ImgKind::Bmp => "bmp",
        ImgKind::Avif => "avif",
    }
}

/// Extension of the file the page will give (html `origExt` / `ext`), known before anything is made.
pub fn ext_of(page: &Page, own: u16, format: Format) -> &'static str {
    if format == Format::Originals && own % 360 == 0 && page.crop.is_none() && page.skew == 0 {
        if let PageSrc::Image { source } = &page.src {
            if let SourceKind::Image { info, .. } = &source.kind {
                return kind_ext(info.kind);
            }
        }
    }
    format.ext()
}

/// The page as a file: the original when that is allowed, else rendered and encoded.
pub fn make(page: &Page, own: u16, st: &Settings) -> Result<Made, String> {
    crate::guard::run(|| make_page(page, own, st)).unwrap_or_else(|_| Err("The page could not be made (internal error).".to_owned()))
}

fn make_page(page: &Page, own: u16, st: &Settings) -> Result<Made, String> {
    let turned = own % 360 != 0;
    // a cropped or straightened picture is never the file as it is: the pixels outside the crop are cut, the rest is resampled
    let cropped = page.crop.is_some() || page.skew != 0;
    // a picture already in the wanted shape is saved as it is: no re-encoding, no size growth
    if let (PageSrc::Image { source }, false) = (&page.src, turned || cropped) {
        if let SourceKind::Image { data, info } = &source.kind {
            let wanted = match st.format {
                Format::Originals => true,
                Format::Png => info.kind == ImgKind::Png && imgs::pic_as_is(st.dpi, info.w, info.h),
                Format::Jpeg => info.kind == ImgKind::Jpeg && imgs::pic_as_is(st.dpi, info.w, info.h),
                Format::Webp => info.kind == ImgKind::Webp && imgs::pic_as_is(st.dpi, info.w, info.h),
            };
            if wanted {
                return Ok(Made { bytes: data.clone(), rendered: false, pixels: 0 });
            }
        }
    }
    // a turned JPEG picture: `Originals` moves the DCT blocks, no pixel is re-encoded (I7); sides off the block grid render below
    if st.format == Format::Originals && turned && !cropped {
        if let PageSrc::Image { source } = &page.src {
            if let SourceKind::Image { data, info } = &source.kind {
                if info.kind == ImgKind::Jpeg {
                    if let Some(bytes) = super::lossless::turn_jpeg(&data[..], info.orient, own) {
                        return Ok(Made { bytes, rendered: false, pixels: 0 });
                    }
                }
            }
        }
    }
    // a PDF page that is one plain JPEG: the picture's own bytes (not when only a part of the page is kept)
    if st.format == Format::Originals && !turned && page.skew == 0 && page.keep.is_none() {
        if let Some(bytes) = raw_jpeg(page) {
            return Ok(Made { bytes, rendered: false, pixels: 0 });
        }
    }
    let img = shown_rgb(page, own, st.dpi)?;
    let bytes = encode(&img, st.format, st.quality)?;
    Ok(Made { bytes, rendered: st.format == Format::Originals, pixels: u64::from(img.width()) * u64::from(img.height()) })
}

/// The page as pixels, as shown (own turn, crop and straightening applied), never the original bytes. For the text
/// reader (`ocr.rs`): no encode, no decode in between.
pub fn make_rgb(page: &Page, own: u16, dpi: u32) -> Result<RgbImage, String> {
    crate::guard::run(|| shown_rgb(page, own, Dpi::At(dpi))).unwrap_or_else(|_| Err("The page could not be made (internal error).".to_owned()))
}

fn shown_rgb(page: &Page, own: u16, dpi: Dpi) -> Result<RgbImage, String> {
    Ok(match &page.src {
        PageSrc::Blank { .. } => blank_image(page, own, dpi),
        PageSrc::Pdf { source, index } => match &source.kind {
            SourceKind::Pdf { pdf, .. } => pdf_image(pdf, *index, own, dpi, page.skew_deg(), page.keep.as_ref())?,
            SourceKind::Image { .. } => return Err("The page has no source.".to_owned()),
        },
        PageSrc::Image { source } => match &source.kind {
            SourceKind::Image { data, info } => pic_image(data, info.orient, own, dpi, page.skew_deg(), page.crop)?,
            SourceKind::Pdf { .. } => return Err("The page has no source.".to_owned()),
        },
    })
}

fn raw_jpeg(page: &Page) -> Option<Vec<u8>> {
    if let PageSrc::Pdf { source, index } = &page.src {
        if let SourceKind::Pdf { pdf, .. } = &source.kind {
            return orig::raw_jpeg(pdf.pages().get(*index)?);
        }
    }
    None
}

/// Sides of a page after the own turn.
fn turned_size(w: f64, h: f64, own: u16) -> (f64, f64) {
    if own % 180 != 0 {
        (h, w)
    } else {
        (w, h)
    }
}

fn turn(img: RgbImage, own: u16) -> RgbImage {
    match own % 360 {
        90 => imageops::rotate90(&img),
        180 => imageops::rotate180(&img),
        270 => imageops::rotate270(&img),
        _ => img,
    }
}

/// An empty white page (html `whiteCanvas`).
fn blank_image(page: &Page, own: u16, dpi: Dpi) -> RgbImage {
    let (w, h) = turned_size(f64::from(page.w), f64::from(page.h), own);
    let sc = imgs::pdf_scale(dpi, w.max(1.0), h.max(1.0), None);
    let (pw, ph) = (((w * sc).round() as u32).max(1), ((h * sc).round() as u32).max(1));
    RgbImage::from_pixel(pw, ph, Rgb([255, 255, 255]))
}

/// The page as a picture, `keep` cut out (I12 crop of a PDF page), turned by `own`, then straightened by `skew` degrees about
/// its middle (white corners). The sharpness follows the kept part, the whole page stays inside the size limits.
fn pdf_image(pdf: &Pdf, index: usize, own: u16, dpi: Dpi, skew: f32, keep: Option<&Keep>) -> Result<RgbImage, String> {
    let pages = pdf.pages();
    let page = pages.get(index).ok_or_else(|| "The page was not found in its file.".to_owned())?;
    let (w, h) = page.render_dimensions();
    let (w, h) = (f64::from(w), f64::from(h));
    // also false for NaN
    if !(w >= 1.0 && h >= 1.0) {
        return Err("The page has no size.".to_owned());
    }
    let (tw, th) = turned_size(w, h, own);
    // the part that is kept, as a share of the whole page (the sharpness is worked out on it)
    let (kw, kh) = keep.map_or((w, h), |k| (w * f64::from(k.w) / f64::from(k.fw).max(1e-6), h * f64::from(k.h) / f64::from(k.fh).max(1e-6)));
    let (ktw, kth) = turned_size(kw.max(1.0), kh.max(1.0), own);
    let native = if matches!(dpi, Dpi::Full) { orig::native_scale(page) } else { None };
    let sc = imgs::fit_scale(imgs::pdf_scale(dpi, ktw, kth, native), tw, th) as f32;
    let cache = RenderCache::new();
    let pixmap = render(
        page,
        &cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings { x_scale: sc, y_scale: sc, bg_color: WHITE },
    );
    let (pw, ph) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    if pw == 0 || ph == 0 {
        return Err("The page came out empty.".to_owned());
    }
    // opaque (white background): the colour bytes are the picture. The pixmap's own buffer is packed to RGB in place
    // (R1: a second 360 MB copy next to the 480 MB buffer of a 120 MP page is gone).
    let n = pw as usize * ph as usize;
    let mut rgb = pixmap.take_rgba8(ImageAlphaType::AlphaPremultiplied);
    if rgb.len() < n * 4 {
        return Err("The page came out damaged.".to_owned());
    }
    for i in 0..n {
        let (r, g, b) = (rgb[i * 4], rgb[i * 4 + 1], rgb[i * 4 + 2]);
        rgb[i * 3] = r;
        rgb[i * 3 + 1] = g;
        rgb[i * 3 + 2] = b;
    }
    rgb.truncate(n * 3);
    let img = RgbImage::from_raw(pw, ph, rgb).ok_or_else(|| "The page came out damaged.".to_owned())?;
    let img = match keep {
        Some(k) => {
            let (x, y, cw, ch) = k.px(pw, ph);
            imageops::crop_imm(&img, x, y, cw, ch).to_image()
        }
        None => img,
    };
    let img = turn(img, own);
    if skew == 0.0 {
        return Ok(img);
    }
    Ok(crate::io::skew::rotate(DynamicImage::ImageRgb8(img), skew).into_rgb8())
}

/// A picture on white (transparent parts become white, as the html canvas does).
fn on_white(img: DynamicImage) -> Result<RgbImage, String> {
    if !img.color().has_alpha() {
        return Ok(img.into_rgb8());
    }
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    let mut out = Vec::with_capacity(w as usize * h as usize * 3);
    for p in rgba.as_raw().chunks_exact(4) {
        let a = u32::from(p[3]);
        for &c in &p[..3] {
            out.push(((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8);
        }
    }
    RgbImage::from_raw(w, h, out).ok_or_else(|| "The picture came out damaged.".to_owned())
}

/// A picture: EXIF turn, own turn, shrunk to the limit of `dpi`, never enlarged (html `pageCanvas`, kind `img`).
/// R19: the picture is shrunk first, the turns run on the small copy (resize and turn commute), so no full-size
/// oriented or turned copy exists.
fn pic_image(data: &[u8], exif: u8, own: u16, dpi: Dpi, skew: f32, crop: Option<Crop>) -> Result<RgbImage, String> {
    let img = crate::io::decode::load(data).map_err(|e| format!("Could not read the picture: {e}"))?;
    if crop.is_some() || skew != 0.0 {
        // a crop or a skew turns the full picture first (the crop is in pixels as shown), then cuts, shrinks and turns the part
        let img = orient::shown(img, exif, skew, crop);
        let (fw, fh) = if own % 180 != 0 { (img.height(), img.width()) } else { (img.width(), img.height()) };
        let k = imgs::pic_scale(dpi, f64::from(fw), f64::from(fh));
        let mut rgb = on_white(img)?;
        if k < 1.0 {
            let (nw, nh) = (((f64::from(rgb.width()) * k).round() as u32).max(1), ((f64::from(rgb.height()) * k).round() as u32).max(1));
            rgb = imageops::resize(&rgb, nw, nh, FilterType::Lanczos3);
        }
        return Ok(turn(rgb, own));
    }
    let (w, h) = (img.width(), img.height());
    // EXIF 5 to 8 and a quarter own turn each swap the sides
    let swap = (5..=8).contains(&exif) != (own % 180 != 0);
    let (fw, fh) = if swap { (h, w) } else { (w, h) };
    let k = imgs::pic_scale(dpi, f64::from(fw), f64::from(fh));
    let mut rgb = on_white(img)?;
    if k < 1.0 {
        let (nw, nh) = (((f64::from(w) * k).round() as u32).max(1), ((f64::from(h) * k).round() as u32).max(1));
        rgb = imageops::resize(&rgb, nw, nh, FilterType::Lanczos3);
    }
    let rgb = orient::apply(DynamicImage::ImageRgb8(rgb), exif).into_rgb8();
    Ok(turn(rgb, own))
}

fn encode(img: &RgbImage, format: Format, quality: u8) -> Result<Vec<u8>, String> {
    let (w, h) = img.dimensions();
    let mut out = Vec::new();
    let done = match format {
        Format::Webp => return webp::encode(img, quality),
        Format::Png => PngEncoder::new(&mut out).write_image(img.as_raw(), w, h, ExtendedColorType::Rgb8),
        Format::Jpeg | Format::Originals => return super::jpegenc::encode_rgb(img.as_raw(), w, h, quality).map_err(|e| format!("Could not encode the page ({w} x {h} pixels): {e}")),
    };
    done.map_err(|e| format!("Could not encode the page ({w} x {h} pixels): {e}"))?;
    Ok(out)
}
