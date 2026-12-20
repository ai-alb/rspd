//! Picture decoding with one memory limit for every caller (R20): the image crate default is 512 MiB, which
//! refuses pictures above about 170 MP. The limit counts the decoded output too, so 3 GiB takes about 700 MP RGBA.

use std::io::Cursor;

use image::{DynamicImage, ImageError, ImageReader, ImageResult, Limits, RgbImage};
use libjpeg_turbo_rs::{Decoder, PixelFormat};

const MAX_ALLOC: u64 = 3 << 30;

/// A reader for `data` with the format guessed from the bytes and the limit above.
pub fn reader(data: &[u8]) -> std::io::Result<ImageReader<Cursor<&[u8]>>> {
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    Ok(reader)
}

/// The whole picture, decoded. A plain JPEG goes through libjpeg-turbo (the decoder of the thumbs and of the lossless
/// turn); every other type, and a JPEG that decoder does not take, through the `image` crate.
pub fn load(data: &[u8]) -> ImageResult<DynamicImage> {
    if super::avif::sniff(data) {
        return super::avif::decode(data).map_err(|e| ImageError::IoError(std::io::Error::other(e)));
    }
    if let Some(img) = turbo(data) {
        return Ok(img);
    }
    reader(data).map_err(ImageError::IoError)?.decode()
}

/// An 8 bit grey or colour JPEG, full size, as RGB. `None` = use the `image` crate: not a JPEG, CMYK / YCCK, 12 bit,
/// lossless, damaged, or too big for the limit above (that decoder gives the error text).
pub(crate) fn turbo(data: &[u8]) -> Option<DynamicImage> {
    if !data.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let decoder = Decoder::new(data).ok()?;
    let head = decoder.header();
    if head.precision != 8 || head.is_lossless || !matches!(head.components.len(), 1 | 3) {
        return None;
    }
    // output 3 bytes a pixel; a progressive file also keeps every coefficient (about 4 bytes a pixel)
    if u64::from(head.width) * u64::from(head.height) * 8 > MAX_ALLOC {
        return None;
    }
    let image = decoder.with_output_format(PixelFormat::Rgb).decode_image().ok()?;
    let (w, h) = (u32::try_from(image.width).ok()?, u32::try_from(image.height).ok()?);
    if image.pixel_format != PixelFormat::Rgb || w == 0 || h == 0 || image.data.len() != w as usize * h as usize * 3 {
        return None;
    }
    RgbImage::from_raw(w, h, image.data).map(DynamicImage::ImageRgb8)
}
