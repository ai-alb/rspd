//! "Remove all document info": private data taken out of the JPEG pictures that go into the PDF. No pixel is
//! re-encoded. A picture keeps what it needs to look right (colour profile, Adobe colour flag) and its turn, as a
//! minimal Exif block that holds nothing else.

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
