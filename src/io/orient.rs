//! The EXIF turn of a picture (orientation 1 to 8), applied to decoded pixels. Used by thumbnails and image export.

use image::DynamicImage;

use crate::model::crop::Crop;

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

/// The picture as it is shown, turned by `skew` degrees (clockwise, same canvas, 0 = not turned), then `crop` cut out of
/// it: the pixels outside are gone (a crop that does not fit the picture is ignored).
pub fn shown(img: DynamicImage, orient: u8, skew: f32, crop: Option<Crop>) -> DynamicImage {
    let img = apply(img, orient);
    let img = if skew == 0.0 { img } else { super::skew::rotate(img, skew) };
    match crop {
        Some(c) if c.w > 0 && c.h > 0 && c.x.saturating_add(c.w) <= img.width() && c.y.saturating_add(c.h) <= img.height() => img.crop_imm(c.x, c.y, c.w, c.h),
        _ => img,
    }
}
