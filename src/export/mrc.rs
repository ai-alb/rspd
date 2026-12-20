//! I14 S2 (design.md I14): "Text scan", a mixed raster page. The text becomes a 1 bit mask saved as CCITT G4 (very small), the
//! rest a low resolution JPEG background with the text taken out. The page draws the background, then the mask painted
//! in the text colour. Pure functions on pixel buffers; the PDF part is in `copier.rs`.

use super::{jpegenc, mrcpic, shrink};
use fax::encoder::Encoder;
use fax::{Color, VecWriter};

/// Text mask of a grey picture (`true` = ink), local threshold of Sauvola: pixel < mean * (1 + k * (sd / 128 - 1)) in a square
/// window of `win` pixels (made odd). Fast with integral images.
pub fn sauvola(gray: &[u8], w: usize, h: usize, win: usize, k: f64) -> Option<Vec<bool>> {
    // the sums are u32 / u64 over the whole picture: 100 MP is the limit (R64)
    if w == 0 || h == 0 || w > 65535 || h > 65535 || w * h > 100_000_000 || gray.len() != w * h {
        return None;
    }
    let r = (win.max(3) | 1) / 2;
    let sw = w + 1;
    // sums over the rectangle (0,0)-(x,y) exclusive
    let mut s1 = vec![0_u64; sw * (h + 1)];
    let mut s2 = vec![0_u64; sw * (h + 1)];
    for y in 0..h {
        let (mut row1, mut row2) = (0_u64, 0_u64);
        for x in 0..w {
            let v = u64::from(gray[y * w + x]);
            row1 += v;
            row2 += v * v;
            s1[(y + 1) * sw + x + 1] = s1[y * sw + x + 1] + row1;
            s2[(y + 1) * sw + x + 1] = s2[y * sw + x + 1] + row2;
        }
    }
    let mut mask = vec![false; w * h];
    for y in 0..h {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(h));
        for x in 0..w {
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(w));
            let n = ((x1 - x0) * (y1 - y0)) as f64;
            let sum = (s1[y1 * sw + x1] + s1[y0 * sw + x0]) as f64 - s1[y0 * sw + x1] as f64 - s1[y1 * sw + x0] as f64;
            let sq = (s2[y1 * sw + x1] + s2[y0 * sw + x0]) as f64 - s2[y0 * sw + x1] as f64 - s2[y1 * sw + x0] as f64;
            let mean = sum / n;
            let sd = (sq / n - mean * mean).max(0.0).sqrt();
            let t = mean * (1.0 + k * (sd / 128.0 - 1.0));
            // a flat window (paper, no text) is never ink
            mask[y * w + x] = f64::from(gray[y * w + x]) < t && sd > 8.0;
        }
    }
    Some(mask)
}

/// CCITT G4 of the mask (`true` = black), rows packed as the PDF `CCITTFaxDecode` filter (`/K -1`) wants them.
pub fn g4(mask: &[bool], w: usize, h: usize) -> Option<Vec<u8>> {
    if w == 0 || h == 0 || mask.len() != w * h || w > 65535 {
        return None;
    }
    let mut enc = Encoder::new(VecWriter::with_capacity(w * h / 8));
    for row in mask.chunks_exact(w) {
        enc.encode_line(row.iter().map(|&b| if b { Color::Black } else { Color::White }), w as u16).ok()?;
    }
    Some(enc.finish().ok()?.finish())
}

/// The text colour: the median of every channel over the ink pixels (`rgb` 3 bytes a pixel). Black when there is no ink.
pub fn ink_colour(rgb: &[u8], mask: &[bool]) -> [u8; 3] {
    let mut hist = [[0_u32; 256]; 3];
    let mut n = 0_u32;
    for (px, &ink) in rgb.chunks_exact(3).zip(mask) {
        if ink {
            for c in 0..3 {
                hist[c][usize::from(px[c])] += 1;
            }
            n += 1;
        }
    }
    let mut out = [0_u8; 3];
    if n == 0 {
        return out;
    }
    for c in 0..3 {
        let (mut acc, half) = (0_u32, n.div_ceil(2));
        for (v, &cnt) in hist[c].iter().enumerate() {
            acc += cnt;
            if acc >= half {
                out[c] = v as u8;
                break;
            }
        }
    }
    out
}

/// The text colour of a grey picture: the median grey value over the ink pixels. Black when there is no ink.
pub fn ink_grey(gray: &[u8], mask: &[bool]) -> [u8; 3] {
    let (mut hist, mut n) = ([0_u32; 256], 0_u32);
    for (&v, &ink) in gray.iter().zip(mask) {
        if ink {
            hist[usize::from(v)] += 1;
            n += 1;
        }
    }
    let (mut acc, half) = (0_u32, n.div_ceil(2));
    for (v, &cnt) in hist.iter().enumerate() {
        acc += cnt;
        if n > 0 && acc >= half {
            return [v as u8; 3];
        }
    }
    [0; 3]
}

/// The picture without its text at `nw` x `nh` pixels (`comps` 1 or 3, `w` x `h`): every new pixel is the average of the
/// non-ink pixels of the area it covers; an area that is all ink takes the pixel to its left (or above, or the page average),
/// so the JPEG has no dark spots where text was.
pub fn background(px: &[u8], comps: usize, w: usize, h: usize, mask: &[bool], nw: usize, nh: usize) -> Option<Vec<u8>> {
    if comps == 0 || w == 0 || h == 0 || nw == 0 || nh == 0 || nw > w || nh > h || px.len() != w * h * comps || mask.len() != w * h {
        return None;
    }
    let mut sum = vec![0_u64; nw * nh * comps];
    let mut cnt = vec![0_u32; nw * nh];
    let mut total = vec![0_u64; comps];
    let mut all = 0_u64;
    for y in 0..h {
        let cy = y * nh / h;
        for x in 0..w {
            if mask[y * w + x] {
                continue;
            }
            let cell = cy * nw + x * nw / w;
            cnt[cell] += 1;
            all += 1;
            for c in 0..comps {
                let v = u64::from(px[(y * w + x) * comps + c]);
                sum[cell * comps + c] += v;
                total[c] += v;
            }
        }
    }
    let mean: Vec<u8> = total.iter().map(|&t| if all > 0 { (t / all) as u8 } else { 255 }).collect();
    let mut out = vec![0_u8; nw * nh * comps];
    for cy in 0..nh {
        for cx in 0..nw {
            let cell = cy * nw + cx;
            for c in 0..comps {
                out[cell * comps + c] = if cnt[cell] > 0 {
                    (sum[cell * comps + c] / u64::from(cnt[cell])) as u8
                } else if cx > 0 {
                    out[(cell - 1) * comps + c]
                } else if cy > 0 {
                    out[(cell - nw) * comps + c]
                } else {
                    mean[c]
                };
            }
        }
    }
    Some(out)
}

/// A page split in text and background.
pub struct Parts {
    /// Background JPEG with its size and components.
    pub bg: Vec<u8>,
    pub bw: u32,
    pub bh: u32,
    pub comps: usize,
    /// Text mask, G4, with its size.
    pub mask: Vec<u8>,
    pub mw: u32,
    pub mh: u32,
    /// Text colour.
    pub ink: [u8; 3],
}

/// More ink than this share of the pixels: a photo or a dark page, not a text scan.
const MAX_INK: f64 = 0.35;

/// More than this share of the page in picture blocks: not a text scan, the page keeps the plain shrink (R70).
const MAX_PICTURE: f64 = 0.25;

/// Splits the picture `px` (`comps` 1 or 3, 8 bit, `w` x `h`, drawn `w_pt` x `h_pt` points big). The mask has up to 300 dpi,
/// the background `bg_dpi` (never more than the mask). `None` = not a text scan or not possible: the caller falls back.
pub fn split(px: &[u8], comps: usize, w: u32, h: u32, w_pt: f64, h_pt: f64, bg_dpi: u32, quality: u8) -> Option<Parts> {
    if comps != 1 && comps != 3 {
        return None;
    }
    let (w, h) = (w as usize, h as usize);
    let (mw, mh) = shrink::target(w as u32, h as u32, w_pt, h_pt, 300).map_or((w, h), |(a, b)| (a as usize, b as usize));
    let work: std::borrow::Cow<'_, [u8]> = if (mw, mh) == (w, h) { px.into() } else { shrink::area_down(px, comps, w, h, mw, mh)?.into() };
    let gray: std::borrow::Cow<'_, [u8]> = if comps == 1 {
        std::borrow::Cow::Borrowed(&work[..])
    } else {
        work.chunks_exact(3).map(|p| ((u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114) / 1000) as u8).collect::<Vec<u8>>().into()
    };
    let dpi = mw as f64 / (w_pt / 72.0);
    let win = ((dpi / 12.0) as usize).clamp(15, 51);
    let mut mask = sauvola(&gray, mw, mh, win, 0.34)?;
    // R70: photo or figure blocks stay out of the mask (they stay whole in the background); mostly picture = plain shrink
    let (bs, gw, _, grid) = mrcpic::picture_blocks(&gray, mw, mh, dpi)?;
    if mrcpic::clear_pictures(&mut mask, mw, mh, bs, gw, &grid) > MAX_PICTURE {
        return None;
    }
    let ink_px = mask.iter().filter(|&&b| b).count();
    if ink_px == 0 || ink_px as f64 > MAX_INK * (mw * mh) as f64 {
        return None;
    }
    let ink = if comps == 3 {
        ink_colour(&work, &mask)
    } else {
        ink_grey(&gray, &mask)
    };
    let bw = ((w_pt / 72.0 * f64::from(bg_dpi)).ceil() as usize).clamp(1, mw);
    let bh = ((h_pt / 72.0 * f64::from(bg_dpi)).ceil() as usize).clamp(1, mh);
    // R71: the soft edge pixels of the letters are not in the mask; grown by 1 px for the background average only
    let bgpx = background(&work, comps, mw, mh, &mrcpic::grow(&mask, mw, mh), bw, bh)?;
    let bg = if comps == 3 { jpegenc::encode_rgb(&bgpx, bw as u32, bh as u32, quality).ok()? } else { jpegenc::encode_gray(&bgpx, bw as u32, bh as u32, quality).ok()? };
    Some(Parts { bg, bw: bw as u32, bh: bh as u32, comps, mask: g4(&mask, mw, mh)?, mw: mw as u32, mh: mh as u32, ink })
}

#[cfg(test)]
mod tests {
    use super::{background, g4, ink_colour, ink_grey, sauvola, split};

    /// 40 x 40 white page, a dark 6 x 6 square.
    fn page() -> Vec<u8> {
        let mut g = vec![230_u8; 40 * 40];
        for y in 10..16 {
            for x in 10..16 {
                g[y * 40 + x] = 20;
            }
        }
        g
    }

    #[test]
    fn sauvola_finds_the_square_only() {
        let m = sauvola(&page(), 40, 40, 15, 0.34).unwrap();
        assert!(m[12 * 40 + 12]);
        assert!(!m[30 * 40 + 30]);
        assert_eq!(m.iter().filter(|&&b| b).count() > 20, true);
    }

    #[test]
    fn blank_page_has_no_ink() {
        let m = sauvola(&vec![200; 30 * 30], 30, 30, 15, 0.34).unwrap();
        assert!(m.iter().all(|&b| !b));
    }

    #[test]
    fn g4_round_trips() {
        let m = sauvola(&page(), 40, 40, 15, 0.34).unwrap();
        let data = g4(&m, 40, 40).unwrap();
        let mut back = Vec::new();
        fax::decoder::decode_g4(data.iter().copied(), 40, Some(40), |t| {
            let mut row = vec![false; 40];
            let mut x = 0;
            let mut black = false;
            for run in t.iter().copied().chain(std::iter::once(40)) {
                if black {
                    for v in &mut row[x as usize..run as usize] {
                        *v = true;
                    }
                }
                x = run;
                black = !black;
            }
            back.extend(row);
        });
        assert_eq!(back, m);
    }

    #[test]
    fn colour_and_background() {
        let g = page();
        let rgb: Vec<u8> = g.iter().flat_map(|&v| [v, v, v]).collect();
        let m = sauvola(&g, 40, 40, 15, 0.34).unwrap();
        assert_eq!(ink_colour(&rgb, &m), [20, 20, 20]);
        let bg = background(&rgb, 3, 40, 40, &m, 10, 10).unwrap();
        assert!(bg.iter().all(|&v| v == 230));
        assert_eq!(ink_colour(&rgb, &vec![false; 1600]), [0, 0, 0]);
    }

    #[test]
    fn grey_ink_is_the_median() {
        let g = [10_u8, 20, 30, 200, 250];
        assert_eq!(ink_grey(&g, &[true, true, true, false, false]), [20, 20, 20]);
        assert_eq!(ink_grey(&g, &[false; 5]), [0, 0, 0]);
    }

    #[test]
    fn split_makes_mask_and_background() {
        let mut px = vec![230_u8; 200 * 200 * 3];
        for y in 50..60 {
            for x in 50..120 {
                px[(y * 200 + x) * 3..(y * 200 + x) * 3 + 3].copy_from_slice(&[15, 15, 15]);
            }
        }
        let p = split(&px, 3, 200, 200, 144.0, 144.0, 50, 80).unwrap();
        assert_eq!(p.ink, [15, 15, 15]);
        assert_eq!((p.mw, p.mh), (200, 200));
        // a blank page is no text scan
        assert!(split(&vec![230_u8; 200 * 200], 1, 200, 200, 144.0, 144.0, 50, 80).is_none());
    }
}
