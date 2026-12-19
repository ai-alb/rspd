//! Picture decoding with one memory limit for every caller (R20): the image crate default is 512 MiB, which
//! refuses pictures above about 170 MP. The limit counts the decoded output too, so 3 GiB takes about 700 MP RGBA.

use std::io::Cursor;

use image::{DynamicImage, ImageError, ImageReader, ImageResult, Limits};

const MAX_ALLOC: u64 = 3 << 30;

/// A reader for `data` with the format guessed from the bytes and the limit above.
pub fn reader(data: &[u8]) -> std::io::Result<ImageReader<Cursor<&[u8]>>> {
    let mut reader = ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    Ok(reader)
}

/// The whole picture, decoded.
pub fn load(data: &[u8]) -> ImageResult<DynamicImage> {
    if super::avif::sniff(data) {
        return super::avif::decode(data).map_err(|e| ImageError::IoError(std::io::Error::other(e)));
    }
    reader(data).map_err(ImageError::IoError)?.decode()
}
