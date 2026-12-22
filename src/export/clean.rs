//! Private data taken out of picture files that go into an export: JPEG (PDF and image export), PNG, WebP and GIF
//! (image export). No pixel is re-encoded. A picture keeps what it needs to look right (colour profile and the like);
//! a JPEG also keeps its turn, as a minimal Exif block that holds nothing else.

/// An Exif (TIFF) block with one entry: the orientation.
fn turn_tiff(orient: u8) -> [u8; 26] {
    [b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, orient, 0, 0, 0, 0, 0, 0]
}

/// A JPEG without Exif (GPS, camera, dates, thumbnail), XMP, IPTC, comments, other app blocks and anything after its
/// end (second pictures, appended video). `orient` above 1 = written back as the only Exif entry.
/// Data that is no JPEG comes back unchanged.
pub fn jpeg(d: &[u8], orient: u8) -> Vec<u8> {
    if !d.starts_with(&[0xFF, 0xD8]) {
        return d.to_vec();
    }
    let n = d.len();
    let mut out = Vec::with_capacity(n + 40);
    out.extend_from_slice(&[0xFF, 0xD8]);
    if (2..=8).contains(&orient) {
        out.extend_from_slice(&[0xFF, 0xE1, 0, 34]);
        out.extend_from_slice(b"Exif\0\0");
        out.extend_from_slice(&turn_tiff(orient));
    }
    let mut i = 2;
    while i < n {
        if d[i] != 0xFF {
            i += 1;
            continue;
        }
        while i < n && d[i] == 0xFF {
            i += 1;
        }
        let Some(&m) = d.get(i) else { break };
        i += 1;
        match m {
            0xD9 => {
                out.extend_from_slice(&[0xFF, 0xD9]);
                break;
            }
            0x00 => continue,
            0x01 | 0xD0..=0xD7 => {
                out.extend_from_slice(&[0xFF, m]);
                continue;
            }
            _ => {}
        }
        let len = match d.get(i..i + 2) {
            Some(b) => usize::from(u16::from_be_bytes([b[0], b[1]])),
            None => 0,
        };
        if len < 2 || i + len > n {
            // cut off: nothing more can be told apart
            break;
        }
        let body = &d[i + 2..i + len];
        let keep = match m {
            0xE0 => body.starts_with(b"JFIF\0"),
            0xE2 => body.starts_with(b"ICC_PROFILE\0"),
            0xEE => body.starts_with(b"Adobe"),
            0xE1..=0xEF | 0xFE => false,
            _ => true,
        };
        if keep {
            if m == 0xE0 && body.len() >= 12 {
                // the JFIF header without its small preview picture
                out.extend_from_slice(&[0xFF, 0xE0, 0, 16]);
                out.extend_from_slice(&body[..12]);
                out.extend_from_slice(&[0, 0]);
            } else {
                out.extend_from_slice(&[0xFF, m]);
                out.extend_from_slice(&d[i..i + len]);
            }
        }
        i += len;
        if m == 0xDA {
            // the coded data runs to the next real marker (FF 00 and restart marks belong to it)
            let mut j = i;
            while j + 1 < n && !(d[j] == 0xFF && !matches!(d[j + 1], 0x00 | 0xD0..=0xD7 | 0xFF)) {
                j += 1;
            }
            if j + 1 >= n {
                j = n;
            }
            out.extend_from_slice(&d[i..j]);
            i = j;
        }
    }
    out
}

/// PNG chunks besides the critical ones that decide how the picture looks or moves.
const PNG_KEEP: [&[u8]; 12] = [b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"iCCP", b"cICP", b"sBIT", b"bKGD", b"pHYs", b"acTL", b"fcTL", b"fdAT"];

/// A PNG without text, dates, Exif, private chunks and anything after its end. Other data comes back unchanged.
pub fn png(d: &[u8]) -> Vec<u8> {
    if !d.starts_with(b"\x89PNG\r\n\x1a\n") {
        return d.to_vec();
    }
    let mut out = d[..8].to_vec();
    let mut i = 8;
    while let Some(head) = d.get(i..i + 8) {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let kind = &head[4..];
        // length, name, data, checksum: kept or dropped whole
        let Some(chunk) = len.checked_add(12).and_then(|n| i.checked_add(n)).and_then(|end| d.get(i..end)) else { break };
        // a capital first letter = needed to read the picture
        if kind[0].is_ascii_uppercase() || PNG_KEEP.contains(&kind) {
            out.extend_from_slice(chunk);
        }
        if kind == b"IEND" {
            break;
        }
        i += chunk.len();
    }
    out
}

/// A WebP without Exif, XMP, unknown chunks and anything after its end. Other data comes back unchanged.
pub fn webp(d: &[u8]) -> Vec<u8> {
    if d.len() < 12 || !d.starts_with(b"RIFF") || &d[8..12] != b"WEBP" {
        return d.to_vec();
    }
    let size = u32::from_le_bytes([d[4], d[5], d[6], d[7]]) as usize;
    let end = size.saturating_add(8).min(d.len());
    let mut out = d[..12].to_vec();
    let mut i = 12;
    while i + 8 <= end {
        let kind = &d[i..i + 4];
        let len = u32::from_le_bytes([d[i + 4], d[i + 5], d[i + 6], d[i + 7]]) as usize;
        let Some(stop) = (i + 8).checked_add(len).filter(|&s| s <= end) else { break };
        // chunks start on even places
        let next = (stop + (len & 1)).min(end);
        if matches!(kind, b"VP8 " | b"VP8L" | b"VP8X" | b"ALPH" | b"ANIM" | b"ANMF" | b"ICCP") {
            let at = out.len();
            out.extend_from_slice(&d[i..next]);
            if kind == b"VP8X" && len > 0 {
                // the header says which blocks follow: no Exif (8), no XMP (4) now
                out[at + 8] &= !0x0C;
            }
        }
        i = next;
    }
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    out
}

/// The place after the run of sub-blocks that starts at `i` (each: length, bytes; ends with length 0).
fn gif_blocks(d: &[u8], mut i: usize) -> Option<usize> {
    loop {
        let n = usize::from(*d.get(i)?);
        i += 1 + n;
        if n == 0 {
            return Some(i);
        }
    }
}

/// Bytes of a GIF colour table named by the flags byte `f`.
fn gif_table(f: u8) -> usize {
    if f & 0x80 != 0 {
        3 << ((f & 7) + 1)
    } else {
        0
    }
}

/// A GIF without comments, XMP, other application data and anything after its end. The frames, their timing and the
/// repeat count stay. Other data comes back unchanged.
pub fn gif(d: &[u8]) -> Vec<u8> {
    if d.len() < 13 || !d.starts_with(b"GIF8") {
        return d.to_vec();
    }
    let mut i = 13 + gif_table(d[10]);
    let Some(head) = d.get(..i) else { return d.to_vec() };
    let mut out = head.to_vec();
    while let Some(&mark) = d.get(i) {
        let (end, keep) = match mark {
            0x2C => {
                let Some(&flags) = d.get(i + 9) else { break };
                // descriptor, colour table, code size, data
                (gif_blocks(d, i + 11 + gif_table(flags)), true)
            }
            0x21 => {
                let Some(&label) = d.get(i + 1) else { break };
                let repeat = label == 0xFF && d.get(i + 3..i + 14).is_some_and(|a| a == b"NETSCAPE2.0" || a == b"ANIMEXTS1.0");
                (gif_blocks(d, i + 2), matches!(label, 0xF9 | 0x01) || repeat)
            }
            _ => break,
        };
        let Some(block) = end.and_then(|end| d.get(i..end)) else { break };
        if keep {
            out.extend_from_slice(block);
        }
        i += block.len();
    }
    out.push(0x3B);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
        let mut c = (data.len() as u32).to_be_bytes().to_vec();
        c.extend_from_slice(kind);
        c.extend_from_slice(data);
        c.extend_from_slice(&[0; 4]);
        c
    }

    #[test]
    fn png_text_goes_picture_stays() {
        let sig: &[u8] = b"\x89PNG\r\n\x1a\n";
        let kept = [png_chunk(b"IHDR", &[0; 13]), png_chunk(b"iCCP", b"p"), png_chunk(b"IDAT", b"abc"), png_chunk(b"IEND", b"")].concat();
        let mut d = [sig, &png_chunk(b"IHDR", &[0; 13]), &png_chunk(b"tEXt", b"Author\0me"), &png_chunk(b"iCCP", b"p"), &png_chunk(b"eXIf", b"gps"), &png_chunk(b"IDAT", b"abc"), &png_chunk(b"IEND", b"")].concat();
        d.extend_from_slice(b"appended");
        assert_eq!(png(&d), [sig, &kept].concat());
        assert_eq!(png(&d[..20]), sig);
        assert_eq!(png(b"no png"), b"no png");
    }

    fn riff(chunks: &[(&[u8], &[u8])]) -> Vec<u8> {
        let mut body = b"WEBP".to_vec();
        for (kind, data) in chunks {
            body.extend_from_slice(kind);
            body.extend_from_slice(&(data.len() as u32).to_le_bytes());
            body.extend_from_slice(data);
            if data.len() % 2 == 1 {
                body.push(0);
            }
        }
        [&b"RIFF"[..], &(body.len() as u32).to_le_bytes(), &body].concat()
    }

    #[test]
    fn webp_exif_and_xmp_go() {
        let d = riff(&[(b"VP8X", &[0x2C, 0, 0, 0, 0, 0, 0, 0, 0, 0]), (b"ICCP", b"abc"), (b"VP8 ", b"pix"), (b"EXIF", b"gps"), (b"XMP ", b"who")]);
        let want = riff(&[(b"VP8X", &[0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0]), (b"ICCP", b"abc"), (b"VP8 ", b"pix")]);
        assert_eq!(webp(&d), want);
        assert_eq!(webp(b"RIFF"), b"RIFF");
    }

    #[test]
    fn gif_comment_goes_repeat_stays() {
        let head: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff";
        let repeat: &[u8] = b"\x21\xff\x0bNETSCAPE2.0\x03\x01\x00\x00\x00";
        let comment: &[u8] = b"\x21\xfe\x02me\x00";
        let xmp: &[u8] = b"\x21\xff\x0bXMP DataXMP\x03who\x00";
        let picture: &[u8] = b"\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00";
        let d = [head, repeat, comment, xmp, picture, b"\x3bafter"].concat();
        assert_eq!(gif(&d), [head, repeat, picture, b"\x3b"].concat());
        assert_eq!(gif(b"GIF8"), b"GIF8");
    }

    #[test]
    fn jpeg_exif_goes_turn_stays() {
        let d = [&[0xFF, 0xD8, 0xFF, 0xE1, 0, 7][..], b"Exif\0", &[0xFF, 0xFE, 0, 4], b"me", &[0xFF, 0xD9], b"tail"].concat();
        assert_eq!(jpeg(&d, 0), [0xFF, 0xD8, 0xFF, 0xD9]);
        assert_eq!(jpeg(&d, 6).len(), 4 + 36);
    }
}
