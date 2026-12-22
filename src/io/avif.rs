//! AVIF pictures (P1): the size without decoding, and the whole picture decoded to 8 bit.
//! Pure Rust (`avif-decode` on rav1d). The `irot` / `imir` turn is read by `avifbox.rs` and applied here, so the
//! picture and its size come out as shown (EXIF orientation of `ImgInfo` stays 1). Not supported by the crate: HDR,
//! ICC profiles, animation (the first frame is shown).

use std::borrow::Cow;
use std::sync::Mutex;

use avif_decode::{Decoder, Image as Av};
use image::{DynamicImage, GrayImage, RgbImage, RgbaImage};

/// Most pixels one AVIF picture may have (RGBA decode = 4 bytes a pixel).
const MAX_PIXELS: u64 = 400_000_000;

/// `true` when the first bytes are an AVIF `ftyp` box: brand `avif` or `avis`, as the main brand or a compatible one.
pub fn sniff(d: &[u8]) -> bool {
    if d.len() < 12 || &d[4..8] != b"ftyp" {
        return false;
    }
    let ours = |b: &[u8]| b == b"avif" || b == b"avis";
    let end = u32::from_be_bytes([d[0], d[1], d[2], d[3]]) as usize;
    // the compatible brands follow the main brand and the minor version
    ours(&d[8..12]) || d.get(16..end.min(d.len())).is_some_and(|list| list.chunks_exact(4).any(ours))
}

/// `avif-parse` 2.1.0 takes the main brand `avif` only: a file that names it elsewhere is read from a copy that says so
/// (R100).
fn readable(d: &[u8]) -> Cow<'_, [u8]> {
    if d.get(8..12).is_none_or(|b| b == b"avif") {
        return Cow::Borrowed(d);
    }
    let mut copy = d.to_vec();
    copy[8..12].copy_from_slice(b"avif");
    Cow::Owned(copy)
}

/// Width and height as shown (after the `irot` turn) from the AV1 sequence header; no pixel is decoded.
pub fn size(d: &[u8]) -> Option<(u32, u32)> {
    let (w, h) = stored_size(d)?;
    Some(if super::avifbox::orientation(d) >= 5 { (h, w) } else { (w, h) })
}

/// Width and height as stored.
fn stored_size(d: &[u8]) -> Option<(u32, u32)> {
    let d = readable(d);
    let mut rd: &[u8] = &d;
    let data = avif_parse::read_avif(&mut rd).ok()?;
    let meta = data.primary_item_metadata().ok()?;
    Some((meta.max_frame_width.get(), meta.max_frame_height.get()))
}

/// One decode at a time (R36): the decoder starts a thread for every core, and the thumbnail and export workers
/// decode in parallel, so N workers would run N x N threads. A panic in a decode (caught by `guard`) must not
/// lock the others out.
static GATE: Mutex<()> = Mutex::new(());

/// The picture as 8 bit gray, RGB or RGBA. 10 and 12 bit pictures keep their top 8 bits.
pub fn decode(d: &[u8]) -> Result<DynamicImage, String> {
    let (w, h) = stored_size(d).ok_or_else(|| "the AVIF picture could not be read.".to_string())?;
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err("the AVIF picture is bigger than 400 megapixels.".into());
    }
    let img = {
        let _one = GATE.lock().unwrap_or_else(|e| e.into_inner());
        Decoder::from_avif(&readable(d)).map_err(|e| e.to_string())?.to_image().map_err(|e| e.to_string())?
    };
    Ok(super::orient::apply(to_dynamic(img)?, super::avifbox::orientation(d)))
}

fn to_dynamic(img: Av) -> Result<DynamicImage, String> {
    let bad = || "the AVIF picture has a broken size.".to_string();
    Ok(match img {
        Av::Rgb8(i) => {
            let (w, h) = (i.width() as u32, i.height() as u32);
            let mut raw = Vec::with_capacity(w as usize * h as usize * 3);
            for p in i.pixels() {
                raw.extend_from_slice(&[p.r, p.g, p.b]);
            }
            DynamicImage::ImageRgb8(RgbImage::from_raw(w, h, raw).ok_or_else(bad)?)
        }
        Av::Rgba8(i) => {
            let (w, h) = (i.width() as u32, i.height() as u32);
            let mut raw = Vec::with_capacity(w as usize * h as usize * 4);
            for p in i.pixels() {
                raw.extend_from_slice(&[p.r, p.g, p.b, p.a]);
            }
            DynamicImage::ImageRgba8(RgbaImage::from_raw(w, h, raw).ok_or_else(bad)?)
        }
        Av::Gray8(i) => {
            let (w, h) = (i.width() as u32, i.height() as u32);
            let raw: Vec<u8> = i.pixels().map(|p| p.value()).collect();
            DynamicImage::ImageLuma8(GrayImage::from_raw(w, h, raw).ok_or_else(bad)?)
        }
        Av::Rgb16(i) => {
            let (w, h) = (i.width() as u32, i.height() as u32);
            let mut raw = Vec::with_capacity(w as usize * h as usize * 3);
            for p in i.pixels() {
                raw.extend_from_slice(&[(p.r >> 8) as u8, (p.g >> 8) as u8, (p.b >> 8) as u8]);
            }
            DynamicImage::ImageRgb8(RgbImage::from_raw(w, h, raw).ok_or_else(bad)?)
        }
        Av::Rgba16(i) => {
            let (w, h) = (i.width() as u32, i.height() as u32);
            let mut raw = Vec::with_capacity(w as usize * h as usize * 4);
            for p in i.pixels() {
                raw.extend_from_slice(&[(p.r >> 8) as u8, (p.g >> 8) as u8, (p.b >> 8) as u8, (p.a >> 8) as u8]);
            }
            DynamicImage::ImageRgba8(RgbaImage::from_raw(w, h, raw).ok_or_else(bad)?)
        }
        Av::Gray16(i) => {
            let (w, h) = (i.width() as u32, i.height() as u32);
            let raw: Vec<u8> = i.pixels().map(|p| (p.value() >> 8) as u8).collect();
            DynamicImage::ImageLuma8(GrayImage::from_raw(w, h, raw).ok_or_else(bad)?)
        }
    })
}
