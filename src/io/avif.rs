//! AVIF pictures (P1): the size without decoding, and the whole picture decoded to 8 bit.
//! Pure Rust (`avif-decode` on rav1d). Not supported by the crate: HDR, ICC profiles, `irot` / `imir` turns,
//! animation (the first frame is shown).

use avif_decode::{Decoder, Image as Av};
use image::{DynamicImage, GrayImage, RgbImage, RgbaImage};

/// Most pixels one AVIF picture may have (RGBA decode = 4 bytes a pixel).
const MAX_PIXELS: u64 = 400_000_000;

/// `true` when the first bytes are an AVIF `ftyp` box (brand `avif` or `avis`).
pub fn sniff(d: &[u8]) -> bool {
    d.len() >= 12 && &d[4..8] == b"ftyp" && (&d[8..12] == b"avif" || &d[8..12] == b"avis")
}

/// Width and height from the AV1 sequence header; no pixel is decoded.
pub fn size(d: &[u8]) -> Option<(u32, u32)> {
    let mut rd = d;
    let data = avif_parse::read_avif(&mut rd).ok()?;
    let meta = data.primary_item_metadata().ok()?;
    Some((meta.max_frame_width.get(), meta.max_frame_height.get()))
}

/// The picture as 8 bit gray, RGB or RGBA. 10 and 12 bit pictures keep their top 8 bits.
pub fn decode(d: &[u8]) -> Result<DynamicImage, String> {
    let (w, h) = size(d).ok_or_else(|| "the AVIF picture could not be read.".to_string())?;
    if u64::from(w) * u64::from(h) > MAX_PIXELS {
        return Err("the AVIF picture is bigger than 400 megapixels.".into());
    }
    let img = Decoder::from_avif(d).map_err(|e| e.to_string())?.to_image().map_err(|e| e.to_string())?;
    to_dynamic(img)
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
