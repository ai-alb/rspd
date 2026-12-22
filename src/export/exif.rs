//! What the Exif block of a picture says about who took it, where and when (read only).

/// The TIFF block inside a JPEG, PNG or WebP file.
fn tiff_of(d: &[u8]) -> Option<&[u8]> {
    if d.starts_with(&[0xFF, 0xD8]) {
        let mut i = 2;
        while let Some(&[0xFF, m, a, b]) = d.get(i..i + 4) {
            let len = usize::from(u16::from_be_bytes([a, b]));
            if len < 2 || m == 0xDA {
                return None;
            }
            let body = d.get(i + 4..i + 2 + len)?;
            if m == 0xE1 && body.starts_with(b"Exif\0\0") {
                return body.get(6..);
            }
            i += 2 + len;
        }
        return None;
    }
    let (mut i, png) = if d.starts_with(b"\x89PNG") {
        (8, true)
    } else if d.starts_with(b"RIFF") {
        (12, false)
    } else {
        return None;
    };
    while let Some(head) = d.get(i..i + 8) {
        let (size, kind) = if png { (&head[..4], &head[4..]) } else { (&head[4..], &head[..4]) };
        let size = <[u8; 4]>::try_from(size).ok()?;
        let len = if png { u32::from_be_bytes(size) } else { u32::from_le_bytes(size) } as usize;
        let body = d.get(i + 8..(i + 8).checked_add(len)?)?;
        if kind == b"eXIf" || kind == b"EXIF" {
            return Some(body.strip_prefix(b"Exif\0\0").unwrap_or(body));
        }
        i += 8 + len + if png { 4 } else { len & 1 };
    }
    None
}

struct Tiff<'a> {
    d: &'a [u8],
    big: bool,
}

impl<'a> Tiff<'a> {
    fn u16(&self, at: usize) -> Option<u16> {
        let b = <[u8; 2]>::try_from(self.d.get(at..at.checked_add(2)?)?).ok()?;
        Some(if self.big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let b = <[u8; 4]>::try_from(self.d.get(at..at.checked_add(4)?)?).ok()?;
        Some(if self.big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
    }

    /// `(tag, where its 12 byte entry starts)` of the directory at `at`.
    fn dir(&self, at: usize) -> Vec<(u16, usize)> {
        let n = self.u16(at).unwrap_or(0).min(200);
        (0..usize::from(n)).filter_map(|k| {
            let e = at.checked_add(2 + k * 12)?;
            Some((self.u16(e)?, e))
        }).collect()
    }

    fn text(&self, e: usize) -> Option<String> {
        let n = self.u32(e + 4)? as usize;
        let at = if n <= 4 { e + 8 } else { self.u32(e + 8)? as usize };
        let bytes: &'a [u8] = self.d.get(at..at.checked_add(n.min(200))?)?;
        let s = String::from_utf8_lossy(bytes).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_owned();
        (!s.is_empty()).then_some(s)
    }

    /// Degrees, minutes, seconds as one number.
    fn degrees(&self, e: usize) -> Option<f64> {
        let at = self.u32(e + 8)? as usize;
        let mut sum = 0.0;
        for (k, scale) in [1.0, 60.0, 3600.0].into_iter().enumerate() {
            let p = at.checked_add(k * 8)?;
            sum += f64::from(self.u32(p)?) / f64::from(self.u32(p + 4)?.max(1)) / scale;
        }
        Some(sum)
    }
}

/// `(what, value)` for every identifying entry.
pub fn facts(d: &[u8]) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let Some(t) = tiff_of(d) else { return out };
    let big = t.starts_with(b"MM");
    let t = Tiff { d: t, big };
    let Some(first) = t.u32(4) else { return out };
    let mut entries = t.dir(first as usize);
    let sub = entries.iter().find(|(tag, _)| *tag == 0x8769).and_then(|(_, e)| t.u32(e + 8));
    if let Some(sub) = sub {
        entries.extend(t.dir(sub as usize));
    }
    for (tag, e) in &entries {
        let what = match tag {
            0x010F => "Camera make",
            0x0110 => "Camera model",
            0x0131 => "Software",
            0x0132 | 0x9003 => "Date",
            0x013B => "Artist",
            0x8298 => "Copyright",
            0xA430 => "Camera owner",
            0xA431 => "Camera serial number",
            _ => continue,
        };
        if let Some(v) = t.text(*e) {
            out.push((what, v));
        }
    }
    if let Some(at) = entries.iter().find(|(tag, _)| *tag == 0x8825).and_then(|(_, e)| t.u32(e + 8)) {
        let gps = t.dir(at as usize);
        let entry = |tag: u16| gps.iter().find(|(g, _)| *g == tag).map(|(_, e)| *e);
        let side = |tag: u16, value: u16| {
            let letter = entry(tag).and_then(|e| t.text(e)).unwrap_or_default();
            entry(value).and_then(|e| t.degrees(e)).map(|v| format!("{v:.5} {letter}"))
        };
        if let (Some(lat), Some(lon)) = (side(1, 2), side(3, 4)) {
            out.push(("GPS location", format!("{lat}, {lon}")));
        }
    }
    out
}
