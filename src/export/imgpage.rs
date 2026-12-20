//! A picture as an image object of the output PDF (html `embedImage`, 1024-1088).
//! Nothing is re-encoded when it can be avoided (user: "no quality loss"):
//! - JPEG (8 bit, baseline or progressive) goes in as the file is; an EXIF turn becomes a page turn (idea I6),
//! - PNG without alpha, interlace or colour key goes in as its own compressed data (PNG predictor, idea I5),
//! - a JPEG that cannot go in as it is (mirrored turn, 12 / 16 bit) is turned upright and encoded as JPEG again,
//! - everything else is decoded and stored lossless (Flate), alpha as a soft mask.


use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder};
use pdf_writer::types::Predictor;
use pdf_writer::{Filter, Finish, Name, Ref};

use super::sink::Sink;

use super::copier::Alloc;
use super::pdf::Mode;
use crate::io::imghead::{ImgInfo, ImgKind};
use crate::model::crop::Crop;

/// A picture written into the output.
#[derive(Clone, Copy)]
pub struct Img {
    pub id: Ref,
    /// Size of the stored pixels (before the page turn).
    pub w: u32,
    pub h: u32,
    /// Turn the page needs to show the picture upright (from EXIF): 0, 90, 180 or 270.
    pub turn: u16,
    /// Size in pixels the page box and the drawn size are made from (I16): the picture before a dpi cap shrank it.
    pub lw: u32,
    pub lh: u32,
}

/// The dpi cap of a picture page (I16): the pixel size a picture of `w` x `h` pixels (as shown) gets, `None` = unchanged.
pub type Cap<'a> = Option<&'a dyn Fn(u32, u32) -> Option<(u32, u32)>>;

pub fn embed(out: &mut Sink<'_>, alloc: &mut Alloc, data: &[u8], info: &ImgInfo, mode: Mode, quality: u8, cap: Cap<'_>) -> Result<Img, String> {
    if let Some(img) = cap.map_or(Ok(None), |c| shrunk(out, alloc, data, info, mode, quality, c))? {
        return Ok(img);
    }
    if mode == Mode::Jpeg {
        return recompressed(out, alloc, data, info, quality);
    }
    match info.kind {
        ImgKind::Jpeg => {
            if let (Some(sof), Some(turn)) = (jpeg_sof(data), exif_turn(info.orient)) {
                if matches!(sof.comps, 1 | 3 | 4) && sof.precision == 8 {
                    let id = alloc.next();
                    let mut x = out.image_xobject(id, data);
                    x.width(sof.w as i32).height(sof.h as i32).bits_per_component(8);
                    match sof.comps {
                        1 => x.color_space().device_gray(),
                        3 => x.color_space().device_rgb(),
                        _ => {
                            x.color_space().device_cmyk();
                            // CMYK JPEGs store inverted values (what pdf-lib does for every 4 component JPEG)
                            x.decode([1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0]);
                        }
                    }
                    x.filter(Filter::DctDecode);
                    x.finish();
                    return Ok(Img { id, w: sof.w, h: sof.h, turn, lw: sof.w, lh: sof.h });
                }
            }
        }
        ImgKind::Png => {
            // R54: the zlib data must inflate to what the header says, else the decode path gives the error text
            if let Some(p) = png_pass(data).filter(idat_ok) {
                let id = alloc.next();
                let mut x = out.image_xobject(id, &p.idat);
                x.width(p.w as i32).height(p.h as i32).bits_per_component(i32::from(p.depth));
                let colors = match p.color {
                    0 => {
                        x.color_space().device_gray();
                        1
                    }
                    2 => {
                        x.color_space().device_rgb();
                        3
                    }
                    _ => {
                        let n = (p.palette.len() / 3).max(1);
                        x.color_space().indexed(Name(b"DeviceRGB"), n as i32 - 1, &p.palette);
                        1
                    }
                };
                x.filter(Filter::FlateDecode);
                x.decode_parms().predictor(Predictor::PngOptimum).colors(colors).bits_per_component(i32::from(p.depth)).columns(p.w as i32);
                x.finish();
                return Ok(Img { id, w: p.w, h: p.h, turn: 0, lw: p.w, lh: p.h });
            }
        }
        _ => {}
    }
    // a JPEG that cannot go in as it is (mirrored EXIF turn, 12 or 16 bit): a JPEG again, not a huge Flate picture (R5, html does the same)
    if info.kind == ImgKind::Jpeg {
        return recompressed(out, alloc, data, info, quality);
    }
    decoded(out, alloc, data, info)
}

/// I16: the picture decoded, scaled down to the dpi cap and saved as a JPEG. `None` = leave it to the normal path: no cap
/// reached, a picture with transparency, or (`Original` mode) the JPEG is not smaller than the file.
fn shrunk(out: &mut Sink<'_>, alloc: &mut Alloc, data: &[u8], info: &ImgInfo, mode: Mode, quality: u8, cap: &dyn Fn(u32, u32) -> Option<(u32, u32)>) -> Result<Option<Img>, String> {
    if cap(info.w, info.h).is_none() {
        return Ok(None);
    }
    let img = upright(data, info)?;
    if img.color().has_alpha() {
        return Ok(None);
    }
    let (w, h) = (img.width(), img.height());
    let Some((nw, nh)) = cap(w, h) else { return Ok(None) };
    let grey = img.color().channel_count() == 1;
    let (comps, px) = if grey { (1, img.into_luma8().into_raw()) } else { (3, img.into_rgb8().into_raw()) };
    let Some(small) = super::shrink::area_down(&px, comps, w as usize, h as usize, nw as usize, nh as usize) else { return Ok(None) };
    drop(px);
    let jpeg = if grey { super::jpegenc::encode_gray(&small, nw, nh, quality)? } else { super::jpegenc::encode_rgb(&small, nw, nh, quality)? };
    if mode == Mode::Original && jpeg.len() >= data.len() {
        return Ok(None);
    }
    let id = alloc.next();
    let mut x = out.image_xobject(id, &jpeg);
    x.width(nw as i32).height(nh as i32).bits_per_component(8);
    if grey {
        x.color_space().device_gray();
    } else {
        x.color_space().device_rgb();
    }
    x.filter(Filter::DctDecode);
    x.finish();
    Ok(Some(Img { id, w: nw, h: nh, turn: 0, lw: w, lh: h }))
}

/// `Compressed JPEG` mode (html `canvasBytes` with white): decode, turn upright, transparent parts over white,
/// encode as an RGB JPEG of `quality`.
fn recompressed(out: &mut Sink<'_>, alloc: &mut Alloc, data: &[u8], info: &ImgInfo, quality: u8) -> Result<Img, String> {
    store_jpeg(out, alloc, upright(data, info)?, quality, None)
}

/// The picture decoded and turned upright (its EXIF orientation applied). A JPEG goes through libjpeg-turbo with the
/// turn of `info`; one it does not take goes through the `image` decoder, which reads the turn itself.
fn upright(data: &[u8], info: &ImgInfo) -> Result<DynamicImage, String> {
    if info.kind == ImgKind::Jpeg {
        if let Some(img) = crate::io::decode::turbo(data) {
            return Ok(crate::io::orient::apply(img, info.orient));
        }
    }
    // AVIF: own decoder, its `irot` / `imir` turn is applied inside
    if crate::io::avif::sniff(data) {
        return crate::io::avif::decode(data);
    }
    let reader = crate::io::decode::reader(data).map_err(|e| e.to_string())?;
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let orient = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    img.apply_orientation(orient);
    Ok(img)
}

/// A reshaped picture (I12 crop, deskew): decoded, turned upright, straightened by `skew` degrees, `crop` cut out, stored as a
/// new picture. A JPEG (or `Compressed JPEG` mode) is encoded as a JPEG of `quality` once; every other type is stored
/// lossless. The pixels outside the crop are not in the file.
#[allow(clippy::too_many_arguments)]
pub fn embed_shown(out: &mut Sink<'_>, alloc: &mut Alloc, data: &[u8], info: &ImgInfo, skew: f32, crop: Option<Crop>, mode: Mode, quality: u8, cap: Cap<'_>) -> Result<Img, String> {
    let img = crate::io::orient::shown(upright(data, info)?, 1, skew, crop);
    if mode == Mode::Jpeg || info.kind == ImgKind::Jpeg {
        store_jpeg(out, alloc, img, quality, cap)
    } else {
        store_decoded(out, alloc, img)
    }
}

/// `img` (already upright) as an RGB JPEG of `quality`, transparent parts over white.
fn store_jpeg(out: &mut Sink<'_>, alloc: &mut Alloc, img: DynamicImage, quality: u8, cap: Cap<'_>) -> Result<Img, String> {
    let (w, h) = (img.width(), img.height());
    // an opaque picture needs no alpha pass (R23: no RGBA copy, 4 bytes a pixel less at the peak)
    let rgb: Vec<u8> = if img.color().has_alpha() {
        let rgba = img.to_rgba8();
        drop(img);
        let mut rgb = Vec::with_capacity(w as usize * h as usize * 3);
        for p in rgba.pixels() {
            let a = u32::from(p.0[3]);
            for c in &p.0[..3] {
                rgb.push(((u32::from(*c) * a + 255 * (255 - a) + 127) / 255) as u8);
            }
        }
        rgb
    } else {
        img.into_rgb8().into_raw()
    };
    // I16: the dpi cap, the page box stays made from the full size (`lw`, `lh`)
    let (rgb, nw, nh) = match cap.and_then(|c| c(w, h)) {
        Some((nw, nh)) => match super::shrink::area_down(&rgb, 3, w as usize, h as usize, nw as usize, nh as usize) {
            Some(small) => (small, nw, nh),
            None => (rgb, w, h),
        },
        None => (rgb, w, h),
    };
    let jpeg = super::jpegenc::encode_rgb(&rgb, nw, nh, quality)?;
    let id = alloc.next();
    let mut x = out.image_xobject(id, &jpeg);
    x.width(nw as i32).height(nh as i32).bits_per_component(8);
    x.color_space().device_rgb();
    x.filter(Filter::DctDecode);
    x.finish();
    Ok(Img { id, w: nw, h: nh, turn: 0, lw: w, lh: h })
}

/// Page turn for an EXIF orientation that is a pure turn; mirrored ones (2, 4, 5, 7) are decoded instead.
fn exif_turn(orient: u8) -> Option<u16> {
    match orient {
        1 => Some(0),
        3 => Some(180),
        6 => Some(90),
        8 => Some(270),
        _ => None,
    }
}

/// zlib stream of `d`, level 6 (libdeflate: 2 - 3x faster than `miniz_oxide` at the same size, `research.md` s55).
/// The first buffer is half the input (pictures pack far below that); too small = one retry with the worst case, so a
/// 120 MP page never holds two full copies.
pub(super) fn flate(d: &[u8]) -> Vec<u8> {
    let mut c = libdeflater::Compressor::new(libdeflater::CompressionLvl::default());
    let mut out = vec![0u8; d.len() / 2 + 1024];
    let n = match c.zlib_compress(d, &mut out) {
        Ok(n) => n,
        Err(_) => {
            out = vec![0u8; c.zlib_compress_bound(d.len())];
            match c.zlib_compress(d, &mut out) {
                Ok(n) => n,
                // cannot happen with the bound; the old encoder never fails
                Err(_) => return miniz_oxide::deflate::compress_to_vec_zlib(d, 6),
            }
        }
    };
    out.truncate(n);
    out.shrink_to_fit();
    out
}

/// Decode, turn upright, store lossless.
fn decoded(out: &mut Sink<'_>, alloc: &mut Alloc, data: &[u8], info: &ImgInfo) -> Result<Img, String> {
    store_decoded(out, alloc, upright(data, info)?)
}

/// `img` (already upright) stored lossless; an alpha channel becomes a soft mask.
fn store_decoded(out: &mut Sink<'_>, alloc: &mut Alloc, img: DynamicImage) -> Result<Img, String> {
    let (w, h) = (img.width(), img.height());
    let gray = !img.color().has_color();
    // split colour and alpha; an alpha that is 255 everywhere is dropped
    let (pixels, alpha): (Vec<u8>, Option<Vec<u8>>) = if img.color().has_alpha() {
        // R55: an RGBA8 picture is borrowed, not copied; colour and alpha come out in one pass
        let owned;
        let rgba: &image::RgbaImage = match img.as_rgba8() {
            Some(r) => r,
            None => {
                owned = img.to_rgba8();
                &owned
            }
        };
        if rgba.pixels().all(|p| p.0[3] == 255) {
            (if gray { img.to_luma8().into_raw() } else { img.to_rgb8().into_raw() }, None)
        } else {
            let n = w as usize * h as usize;
            let mut a: Vec<u8> = Vec::with_capacity(n);
            let mut c: Vec<u8> = Vec::with_capacity(if gray { n } else { n * 3 });
            for p in rgba.pixels() {
                a.push(p.0[3]);
                if gray {
                    c.push(p.0[0]);
                } else {
                    c.extend_from_slice(&p.0[..3]);
                }
            }
            (c, Some(a))
        }
    } else if gray {
        (img.to_luma8().into_raw(), None)
    } else {
        (img.to_rgb8().into_raw(), None)
    };
    let mask = alpha.map(|a| {
        let id = alloc.next();
        let body = flate(&a);
        let mut m = out.image_xobject(id, &body);
        m.width(w as i32).height(h as i32).bits_per_component(8);
        m.color_space().device_gray();
        m.filter(Filter::FlateDecode);
        m.finish();
        id
    });
    let id = alloc.next();
    let body = flate(&pixels);
    let mut x = out.image_xobject(id, &body);
    x.width(w as i32).height(h as i32).bits_per_component(8);
    if gray {
        x.color_space().device_gray();
    } else {
        x.color_space().device_rgb();
    }
    x.filter(Filter::FlateDecode);
    if let Some(m) = mask {
        x.s_mask(m);
    }
    x.finish();
    Ok(Img { id, w, h, turn: 0, lw: w, lh: h })
}

pub struct Sof {
    pub precision: u8,
    pub comps: u8,
    pub w: u32,
    pub h: u32,
}

/// Frame header of a JPEG that a PDF can hold as it is (baseline, extended or progressive Huffman).
pub fn jpeg_sof(d: &[u8]) -> Option<Sof> {
    if !d.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let mut at = 2;
    loop {
        while *d.get(at)? != 0xFF {
            at += 1;
        }
        while *d.get(at)? == 0xFF {
            at += 1;
        }
        let code = *d.get(at)?;
        at += 1;
        match code {
            0x00 | 0x01 | 0xD0..=0xD8 => continue,
            0xD9 | 0xDA => return None,
            _ => {}
        }
        let len = usize::from(u16::from_be_bytes([*d.get(at)?, *d.get(at + 1)?]));
        if len < 2 {
            return None;
        }
        match code {
            0xC0..=0xC2 => {
                let b = d.get(at + 2..at + 8)?;
                let h = u32::from(u16::from_be_bytes([b[1], b[2]]));
                let w = u32::from(u16::from_be_bytes([b[3], b[4]]));
                if w == 0 || h == 0 {
                    return None;
                }
                return Some(Sof { precision: b[0], comps: b[5], w, h });
            }
            // other frame types (lossless, arithmetic) are not PDF JPEGs
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return None,
            _ => {}
        }
        at += len;
    }
}

/// True when the joined IDAT data of `p` is one good zlib stream of exactly the size the header promises (R54).
fn idat_ok(p: &PngPass) -> bool {
    let channels = if p.color == 2 { 3 } else { 1 };
    super::pngcheck::raw_len(p.w, p.h, u32::from(p.depth) * channels).is_some_and(|n| super::pngcheck::inflates_to(&p.idat, n))
}

pub struct PngPass {
    pub w: u32,
    pub h: u32,
    pub depth: u8,
    /// 0 gray, 2 RGB, 3 palette.
    pub color: u8,
    pub palette: Vec<u8>,
    /// The zlib stream of the file (all IDAT chunks joined).
    pub idat: Vec<u8>,
}

/// A PNG whose compressed data a PDF can use unchanged: gray, RGB or palette, no interlace, no colour key.
pub fn png_pass(d: &[u8]) -> Option<PngPass> {
    if !d.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let mut at = 8;
    let (mut w, mut h, mut depth, mut color) = (0u32, 0u32, 0u8, 0u8);
    let mut palette = Vec::new();
    let mut idat = Vec::new();
    let mut seen_header = false;
    let mut ended = false;
    while at + 8 <= d.len() {
        let len = u32::from_be_bytes(d[at..at + 4].try_into().ok()?) as usize;
        let kind = &d[at + 4..at + 8];
        let body = d.get(at + 8..at + 8 + len)?;
        match kind {
            b"IHDR" => {
                if len < 13 || body[10] != 0 || body[11] != 0 || body[12] != 0 {
                    return None;
                }
                w = u32::from_be_bytes(body[0..4].try_into().ok()?);
                h = u32::from_be_bytes(body[4..8].try_into().ok()?);
                depth = body[8];
                color = body[9];
                seen_header = true;
            }
            b"PLTE" => palette = body.to_vec(),
            b"tRNS" => return None,
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => {
                ended = true;
                break;
            }
            _ => {}
        }
        at = at.checked_add(12 + len)?;
    }
    let depth_ok = match color {
        0 => matches!(depth, 1 | 2 | 4 | 8 | 16),
        2 => matches!(depth, 8 | 16),
        3 => matches!(depth, 1 | 2 | 4 | 8),
        _ => false,
    };
    let palette_ok = color != 3 || (!palette.is_empty() && palette.len() % 3 == 0 && palette.len() / 3 <= 256);
    // sides go into the PDF as i32 (R24)
    let dims_ok = w > 0 && h > 0 && w <= i32::MAX as u32 && h <= i32::MAX as u32;
    if !seen_header || !ended || !dims_ok || !depth_ok || !palette_ok || idat.is_empty() {
        return None;
    }
    Some(PngPass { w, h, depth, color, palette, idat })
}
