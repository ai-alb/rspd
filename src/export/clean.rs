//! "Remove all metadata": private data taken out of picture files and copied PDF objects. No pixel is re-encoded.
//! A picture keeps what it needs to look right (colour profile, Adobe colour flag) and, for a file on its own, its
//! turn as a minimal Exif block that holds nothing else.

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

fn crc32(d: &[u8]) -> u32 {
    let mut c = u32::MAX;
    for &b in d {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 & 0_u32.wrapping_sub(c & 1));
        }
    }
    !c
}

/// A PNG without text blocks (XMP is one), time and Exif, and without anything after its end.
pub fn png(d: &[u8], orient: u8) -> Vec<u8> {
    if !d.starts_with(b"\x89PNG\r\n\x1a\n") {
        return d.to_vec();
    }
    let mut out = d[..8].to_vec();
    let mut i = 8;
    while i + 12 <= d.len() {
        let len = u32::from_be_bytes([d[i], d[i + 1], d[i + 2], d[i + 3]]) as usize;
        let Some(end) = len.checked_add(i + 12).filter(|e| *e <= d.len()) else { break };
        let kind = &d[i + 4..i + 8];
        if !matches!(kind, b"tEXt" | b"zTXt" | b"iTXt" | b"tIME" | b"eXIf") {
            out.extend_from_slice(&d[i..end]);
        }
        if kind == b"IHDR" && (2..=8).contains(&orient) {
            let mut chunk = b"eXIf".to_vec();
            chunk.extend_from_slice(&turn_tiff(orient));
            out.extend_from_slice(&26_u32.to_be_bytes());
            out.extend_from_slice(&chunk);
            out.extend_from_slice(&crc32(&chunk).to_be_bytes());
        }
        i = end;
        if kind == b"IEND" {
            return out;
        }
    }
    // a damaged file: the rest is kept, so the picture still opens as far as it did
    out.extend_from_slice(&d[i..]);
    out
}

/// A WebP without its Exif and XMP blocks.
pub fn webp(d: &[u8], orient: u8) -> Vec<u8> {
    if d.len() < 12 || &d[..4] != b"RIFF" || &d[8..12] != b"WEBP" {
        return d.to_vec();
    }
    let mut out = d[..12].to_vec();
    let mut i = 12;
    let mut extended = false;
    while i + 8 <= d.len() {
        let len = u32::from_le_bytes([d[i + 4], d[i + 5], d[i + 6], d[i + 7]]) as usize;
        let Some(end) = len.checked_add(i + 8).filter(|e| *e <= d.len()) else { break };
        // blocks are padded to an even length
        let next = (end + (len & 1)).min(d.len());
        let kind = &d[i..i + 4];
        if !matches!(kind, b"EXIF" | b"XMP ") {
            let at = out.len();
            out.extend_from_slice(&d[i..next]);
            if kind == b"VP8X" && len >= 1 {
                extended = true;
                out[at + 8] &= !0x0C;
                if (2..=8).contains(&orient) {
                    out[at + 8] |= 0x08;
                }
            }
        }
        i = next;
    }
    if extended && (2..=8).contains(&orient) {
        out.extend_from_slice(b"EXIF");
        out.extend_from_slice(&26_u32.to_le_bytes());
        out.extend_from_slice(&turn_tiff(orient));
    }
    let size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&size.to_le_bytes());
    out
}
