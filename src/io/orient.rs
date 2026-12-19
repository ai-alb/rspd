//! The EXIF turn of a picture (orientation 1 to 8), applied to decoded pixels. Used by thumbnails and image export.

use image::DynamicImage;

/// The picture as it is shown: turned / mirrored by the EXIF orientation `orient` (1 = nothing to do).
pub fn apply(img: DynamicImage, orient: u8) -> DynamicImage {
    match orient {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.fliph().rotate270(),
        6 => img.rotate90(),
        7 => img.fliph().rotate90(),
        8 => img.rotate270(),
        _ => img,
    }
}
