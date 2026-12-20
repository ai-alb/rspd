//! I14 S1 (design.md I14): shrink the picture of a scan page. A page that is one picture (`q .. cm /Im Do Q`) is drawn
//! at some size; when the picture has more pixels per inch than the cap, it is scaled down (area average, never up)
//! and saved again as JPEG. The caller uses the new stream only when it is smaller than the old one.

use super::jpegenc;

/// The setting: pixels per inch cap (0 = off, byte copy as before) and JPEG quality 1 to 100.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shrink {
    pub dpi: u32,
    pub quality: u8,
    /// Text scan (I14 S2): text as a G4 mask over a low resolution background, when the page is text.
    pub text: bool,
}

/// A picture saved again: JPEG bytes, size in pixels, components (1 or 3).
pub struct Recoded {
    pub data: Vec<u8>,
    pub w: u32,
    pub h: u32,
}

/// Size in pixels the picture of `w` x `h` pixels gets when it is drawn `w_pt` x `h_pt` points big and capped at `cap` dpi.
/// `None` = no change (already at or under the cap, or the gain is under 2 %). A stretched picture keeps its finer side.
pub fn target(w: u32, h: u32, w_pt: f64, h_pt: f64, cap: u32) -> Option<(u32, u32)> {
    if w == 0 || h == 0 || cap == 0 || !(w_pt > 0.0 && h_pt > 0.0) || !w_pt.is_finite() || !h_pt.is_finite() {
        return None;
    }
    let need_w = w_pt / 72.0 * f64::from(cap);
    let need_h = h_pt / 72.0 * f64::from(cap);
    let s = (need_w / f64::from(w)).max(need_h / f64::from(h));
    if !(s < 0.98) {
        return None;
    }
    let nw = ((f64::from(w) * s).round() as u32).max(1);
    let nh = ((f64::from(h) * s).round() as u32).max(1);
    (nw < w || nh < h).then_some((nw.min(w), nh.min(h)))
}

/// `src` (`comps` bytes a pixel, `w` x `h`) as `nw` x `nh` pixels, every new pixel the average of the area it covers.
/// Works row by row: memory is about one row of floats, not the picture.
pub fn area_down(src: &[u8], comps: usize, w: usize, h: usize, nw: usize, nh: usize) -> Option<Vec<u8>> {
    if comps == 0 || w == 0 || h == 0 || nw == 0 || nh == 0 || nw > w || nh > h || src.len() != w * h * comps {
        return None;
    }
    let (kx, ky) = (w as f64 / nw as f64, h as f64 / nh as f64);
    let mut out = vec![0_u8; nw * nh * comps];
    let mut hrow = vec![0.0_f64; nw * comps];
    let mut acc = vec![0.0_f64; nw * comps];
    for oy in 0..nh {
        acc.iter_mut().for_each(|v| *v = 0.0);
        let (y0, y1) = (oy as f64 * ky, (oy + 1) as f64 * ky);
        let (first, last) = (y0.floor() as usize, (y1.ceil() as usize).min(h));
        for sy in first..last {
            let wy = y1.min((sy + 1) as f64) - y0.max(sy as f64);
            if wy <= 0.0 {
                continue;
            }
            let row = &src[sy * w * comps..(sy + 1) * w * comps];
            for ox in 0..nw {
                let (x0, x1) = (ox as f64 * kx, (ox + 1) as f64 * kx);
                let (fx, lx) = (x0.floor() as usize, (x1.ceil() as usize).min(w));
                for c in 0..comps {
                    let mut sum = 0.0;
                    for sx in fx..lx {
                        let wx = x1.min((sx + 1) as f64) - x0.max(sx as f64);
                        if wx > 0.0 {
                            sum += wx * f64::from(row[sx * comps + c]);
                        }
                    }
                    hrow[ox * comps + c] = sum;
                }
            }
            for (a, v) in acc.iter_mut().zip(&hrow) {
                *a += wy * v;
            }
        }
        let area = kx * ky;
        for (o, a) in out[oy * nw * comps..(oy + 1) * nw * comps].iter_mut().zip(&acc) {
            *o = (a / area).round().clamp(0.0, 255.0) as u8;
        }
    }
    Some(out)
}

/// Scales `pixels` (`comps` 1 or 3, 8 bit, `w` x `h`) to the cap for a picture drawn `w_pt` x `h_pt` points big and saves it
/// as JPEG. `None` = nothing to gain (under the cap) or the picture cannot be saved: the caller copies the old stream.
pub fn recode(pixels: &[u8], comps: usize, w: u32, h: u32, w_pt: f64, h_pt: f64, s: Shrink) -> Option<Recoded> {
    let (nw, nh) = target(w, h, w_pt, h_pt, s.dpi)?;
    let small = area_down(pixels, comps, w as usize, h as usize, nw as usize, nh as usize)?;
    let data = match comps {
        3 => jpegenc::encode_rgb(&small, nw, nh, s.quality).ok()?,
        1 => jpegenc::encode_gray(&small, nw, nh, s.quality).ok()?,
        _ => return None,
    };
    Some(Recoded { data, w: nw, h: nh })
}

#[cfg(test)]
mod tests {
    use super::{area_down, target};

    #[test]
    fn target_caps_and_never_grows() {
        // A4 at 300 ppi, drawn 595 x 842 pt: 150 dpi halves it
        assert_eq!(target(2480, 3508, 595.0, 842.0, 150), Some((1240, 1754)));
        assert_eq!(target(1240, 1754, 595.0, 842.0, 150), None);
        assert_eq!(target(1000, 1000, 595.0, 842.0, 300), None);
        assert_eq!(target(0, 10, 10.0, 10.0, 150), None);
        assert_eq!(target(100, 100, 0.0, 10.0, 150), None);
        assert_eq!(target(100, 100, 10.0, 10.0, 0), None);
    }

    #[test]
    fn area_average_of_blocks() {
        // 4 x 2 grey -> 2 x 1: each output = mean of a 2 x 2 block
        let src = [0, 10, 100, 200, 20, 30, 100, 0];
        assert_eq!(area_down(&src, 1, 4, 2, 2, 1), Some(vec![15, 100]));
    }

    #[test]
    fn area_down_refuses_bad_input() {
        assert_eq!(area_down(&[0; 5], 1, 2, 2, 1, 1), None);
        assert_eq!(area_down(&[0; 4], 1, 2, 2, 4, 4), None);
    }

    #[test]
    fn uneven_ratio_keeps_flat_colour() {
        let src = vec![77_u8; 7 * 5 * 3];
        let out = area_down(&src, 3, 7, 5, 3, 2).unwrap();
        assert!(out.iter().all(|&v| v == 77));
        assert_eq!(out.len(), 3 * 2 * 3);
    }
}
