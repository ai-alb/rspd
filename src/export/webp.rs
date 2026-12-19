//! WebP encoding with libwebp (html `toBlob('image/webp', q)`, 1459-1575). The only `unsafe` in the app: one call into C.

use image::RgbImage;

/// libwebp refuses a side above this.
const MAX_SIDE: u32 = 16383;

/// The picture as a lossy WebP of `quality` 1 to 100.
pub fn encode(img: &RgbImage, quality: u8) -> Result<Vec<u8>, String> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err(format!("A WebP picture can be at most {MAX_SIDE} pixels on a side (this page is {w} x {h}). Choose a lower sharpness."));
    }
    // both fit: the sides are at most 16383, a row is at most 49149 bytes
    let (wi, hi, stride) = (w as i32, h as i32, (w * 3) as i32);
    let rgb = img.as_raw();
    debug_assert!(rgb.len() == w as usize * h as usize * 3);
    let mut out: *mut u8 = std::ptr::null_mut();
    // SAFETY: `rgb` holds `h` rows of `stride` bytes and outlives the call; libwebp only reads it. On success it
    // hands back a buffer of `n` bytes that it allocated; the bytes are copied and the buffer freed right here.
    let bytes = unsafe {
        let n = libwebp_sys::WebPEncodeRGB(rgb.as_ptr(), wi, hi, stride, f32::from(quality.clamp(1, 100)), &mut out);
        if n == 0 || out.is_null() {
            None
        } else {
            let copy = std::slice::from_raw_parts(out, n).to_vec();
            libwebp_sys::WebPFree(out.cast());
            Some(copy)
        }
    };
    bytes.ok_or_else(|| format!("Could not encode the page as WebP ({w} x {h} pixels)."))
}
