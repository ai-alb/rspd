//! JPEG encoding for PDF picture pages and the image export: one encoder, libjpeg-turbo.
//! Colour detail stays as before (4:4:4, no chroma subsampling); the Huffman tables are optimised for the picture, so the
//! file is smaller at the same pixels.

use libjpeg_turbo_rs::{compress, compress_optimized, PixelFormat, Subsampling};

/// Pictures with more pixels than this use the one-pass encoder: the optimised pass keeps every quantised block of the
/// picture (about 2 bytes a sample, 1.4 GB at the 120 MP render cap).
const ONE_PASS_ABOVE: u64 = 64_000_000;

/// `rgb` (3 bytes a pixel, `w` x `h`) as a JPEG of `quality` 1 to 100.
pub fn encode_rgb(rgb: &[u8], w: u32, h: u32, quality: u8) -> Result<Vec<u8>, String> {
    if w == 0 || h == 0 || w > 65535 || h > 65535 {
        return Err(format!("a JPEG is 1 to 65535 pixels on a side, this picture is {w} x {h}"));
    }
    let pixels = u64::from(w) * u64::from(h);
    if rgb.len() as u64 != pixels * 3 {
        return Err("the picture data does not fit its size".to_owned());
    }
    let (w, h, quality) = (w as usize, h as usize, quality.clamp(1, 100));
    let made = if pixels > ONE_PASS_ABOVE {
        compress(rgb, w, h, PixelFormat::Rgb, quality, Subsampling::S444)
    } else {
        compress_optimized(rgb, w, h, PixelFormat::Rgb, quality, Subsampling::S444)
    };
    made.map_err(|e| e.to_string())
}

/// `gray` (1 byte a pixel, `w` x `h`) as a one-component JPEG of `quality` 1 to 100.
pub fn encode_gray(gray: &[u8], w: u32, h: u32, quality: u8) -> Result<Vec<u8>, String> {
    if w == 0 || h == 0 || w > 65535 || h > 65535 {
        return Err(format!("a JPEG is 1 to 65535 pixels on a side, this picture is {w} x {h}"));
    }
    if gray.len() as u64 != u64::from(w) * u64::from(h) {
        return Err("the picture data does not fit its size".to_owned());
    }
    let (w, h, quality) = (w as usize, h as usize, quality.clamp(1, 100));
    compress_optimized(gray, w, h, PixelFormat::Grayscale, quality, Subsampling::S444).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::encode_rgb;

    fn gradient(w: u32, h: u32) -> Vec<u8> {
        let mut px = Vec::new();
        for y in 0..h {
            for x in 0..w {
                px.extend_from_slice(&[(x * 255 / w) as u8, (y * 255 / h) as u8, ((x + y) * 255 / (w + h)) as u8]);
            }
        }
        px
    }

    #[test]
    fn round_trip_keeps_size_and_colour() {
        let (w, h) = (64, 48);
        let jpeg = encode_rgb(&gradient(w, h), w, h, 90).unwrap();
        assert_eq!(&jpeg[..2], &[0xFF, 0xD8]);
        let back = libjpeg_turbo_rs::decompress(&jpeg).unwrap();
        assert_eq!((back.width as u32, back.height as u32), (w, h));
        let src = gradient(w, h);
        let worst = src.iter().zip(&back.data).map(|(a, b)| (i32::from(*a) - i32::from(*b)).abs()).max().unwrap();
        assert!(worst <= 12, "worst channel difference {worst}");
    }

    #[test]
    fn bad_input_is_an_error() {
        assert!(encode_rgb(&[0; 3], 0, 1, 80).is_err());
        assert!(encode_rgb(&[0; 3], 70000, 1, 80).is_err());
        assert!(encode_rgb(&[0; 5], 1, 1, 80).is_err());
    }
}
