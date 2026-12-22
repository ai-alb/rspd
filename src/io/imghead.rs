//! Image type, size and EXIF turn from the first bytes of a file, without decoding it.
//! The size is the size as shown: a JPEG with an EXIF turn of 90 or 270 degrees swaps width and height
//! (the html gets this from the browser, which shows such a picture turned).

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ImgKind {
    Jpeg,
    Png,
    Webp,
    Gif,
    Bmp,
    Avif,
}

impl ImgKind {
    /// The name shown on a card badge.
    pub fn label(self) -> &'static str {
        match self {
            Self::Jpeg => "JPEG",
            Self::Png => "PNG",
            Self::Webp => "WebP",
            Self::Gif => "GIF",
            Self::Bmp => "BMP",
            Self::Avif => "AVIF",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ImgInfo {
    pub kind: ImgKind,
    /// Width and height as shown (EXIF turn applied).
    pub w: u32,
    pub h: u32,
    /// EXIF orientation 1 to 8, 1 when none.
    pub orient: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Probe {
    /// A picture type we know, with its size.
    Image(ImgInfo),
    /// Looks like a PDF (starts with `%PDF` within the first 1024 bytes).
    Pdf,
    /// Not a file type this app opens.
    Unknown,
    /// A known picture type whose header is cut or broken.
    Damaged,
}

pub fn probe(d: &[u8]) -> Probe {
    let parsed = if super::avif::sniff(d) {
        super::avif::size(d).map(|(w, h)| ImgInfo { kind: ImgKind::Avif, w, h, orient: 1 })
    } else if d.starts_with(&[0xFF, 0xD8]) {
        jpeg(d)
    } else if d.starts_with(b"\x89PNG\r\n\x1a\n") {
        png(d)
    } else if d.starts_with(b"GIF87a") || d.starts_with(b"GIF89a") {
        gif(d)
    } else if d.starts_with(b"BM") {
        bmp(d)
    } else if d.len() >= 12 && &d[..4] == b"RIFF" && &d[8..12] == b"WEBP" {
        webp(d)
    } else if d.windows(4).take(1021).any(|w| w == b"%PDF") {
        return Probe::Pdf;
    } else {
        return Probe::Unknown;
    };
    match parsed {
        Some(info) if info.w > 0 && info.h > 0 => Probe::Image(info),
        _ => Probe::Damaged,
    }
}

fn be16(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes([*d.get(at)?, *d.get(at + 1)?])))
}

fn le16(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes([*d.get(at)?, *d.get(at + 1)?])))
}

fn le32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes([*d.get(at)?, *d.get(at + 1)?, *d.get(at + 2)?, *d.get(at + 3)?]))
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*d.get(at)?, *d.get(at + 1)?, *d.get(at + 2)?, *d.get(at + 3)?]))
}

fn jpeg(d: &[u8]) -> Option<ImgInfo> {
    let mut at = 2;
    let mut orient = 1;
    loop {
        // a marker is 0xFF, then a code; fill bytes 0xFF may repeat
        while *d.get(at)? != 0xFF {
            at += 1;
        }
        while *d.get(at)? == 0xFF {
            at += 1;
        }
        let code = *d.get(at)?;
        at += 1;
        match code {
            0x00 | 0x01 | 0xD0..=0xD8 => continue,
            // end of image or start of scan before any frame header
            0xD9 | 0xDA => return None,
            _ => {}
        }
        let len = be16(d, at)? as usize;
        if len < 2 {
            return None;
        }
        let body = at + 2;
        if code == 0xE1 && d.get(body..body + 6) == Some(b"Exif\0\0") {
            // a segment too short for its own Exif header just has no orientation (R30)
            if let Some(o) = d.get(body + 6..at + len).and_then(exif_orientation) {
                orient = o;
            }
        }
        // SOF0-3, 5-7, 9-11, 13-15: precision, height, width
        if matches!(code, 0xC0..=0xCF) && !matches!(code, 0xC4 | 0xC8 | 0xCC) {
            let h = be16(d, body + 1)?;
            let w = be16(d, body + 3)?;
            let (w, h) = if orient >= 5 { (h, w) } else { (w, h) };
            return Some(ImgInfo { kind: ImgKind::Jpeg, w, h, orient });
        }
        at += len;
    }
}

/// Orientation (tag 0x0112) of the first IFD of a TIFF block.
fn exif_orientation(t: &[u8]) -> Option<u8> {
    let little = match t.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_at = |at: usize| -> Option<u32> { if little { le16(t, at) } else { be16(t, at) } };
    let u32_at = |at: usize| -> Option<u32> { if little { le32(t, at) } else { be32(t, at) } };
    if u16_at(2)? != 42 {
        return None;
    }
    let ifd = u32_at(4)? as usize;
    let count = u16_at(ifd)? as usize;
    for i in 0..count {
        let e = ifd.checked_add(2 + 12 * i)?;
        if u16_at(e)? == 0x0112 {
            let v = u16_at(e + 8)?;
            return u8::try_from(v).ok().filter(|v| (1..=8).contains(v));
        }
    }
    None
}

fn png(d: &[u8]) -> Option<ImgInfo> {
    if d.get(12..16)? != b"IHDR" {
        return None;
    }
    let (w, h) = (be32(d, 16)?, be32(d, 20)?);
    let orient = png_orientation(d).unwrap_or(1);
    let (w, h) = if orient >= 5 { (h, w) } else { (w, h) };
    Some(ImgInfo { kind: ImgKind::Png, w, h, orient })
}

/// The `eXIf` chunk in front of the picture data (a TIFF block).
fn png_orientation(d: &[u8]) -> Option<u8> {
    let mut at = 8_usize;
    loop {
        let len = be32(d, at)? as usize;
        let start = at.checked_add(8)?;
        match d.get(at + 4..start)? {
            b"IDAT" | b"IEND" => return None,
            b"eXIf" => return exif_orientation(d.get(start..start.checked_add(len)?)?),
            _ => {}
        }
        // data, then 4 bytes of checksum
        at = start.checked_add(len)?.checked_add(4)?;
    }
}

fn gif(d: &[u8]) -> Option<ImgInfo> {
    Some(ImgInfo { kind: ImgKind::Gif, w: le16(d, 6)?, h: le16(d, 8)?, orient: 1 })
}

fn bmp(d: &[u8]) -> Option<ImgInfo> {
    let (w, h) = match le32(d, 14)? {
        // old core header: 16 bit sizes
        12 => (le16(d, 18)?, le16(d, 20)?),
        // info header and later: signed 32 bit, height negative for a top-down file
        n if n >= 40 => {
            let w = i64::from(le32(d, 18)? as i32);
            let h = i64::from(le32(d, 22)? as i32).abs();
            (u32::try_from(w).ok()?, u32::try_from(h).ok()?)
        }
        _ => return None,
    };
    Some(ImgInfo { kind: ImgKind::Bmp, w, h, orient: 1 })
}

fn webp(d: &[u8]) -> Option<ImgInfo> {
    let (w, h) = match d.get(12..16)? {
        // lossy: frame tag (3 bytes), start code 9D 01 2A, then 14 bit width and height
        b"VP8 " => {
            if d.get(23..26)? != [0x9D, 0x01, 0x2A] {
                return None;
            }
            (le16(d, 26)? & 0x3FFF, le16(d, 28)? & 0x3FFF)
        }
        // lossless: signature 0x2F, then 14 bit width - 1 and height - 1
        b"VP8L" => {
            if *d.get(20)? != 0x2F {
                return None;
            }
            let bits = le32(d, 21)?;
            ((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1)
        }
        // extended: 24 bit width - 1 and height - 1
        b"VP8X" => {
            let w = u32::from_le_bytes([*d.get(24)?, *d.get(25)?, *d.get(26)?, 0]) + 1;
            let h = u32::from_le_bytes([*d.get(27)?, *d.get(28)?, *d.get(29)?, 0]) + 1;
            (w, h)
        }
        _ => return None,
    };
    let orient = webp_orientation(d).unwrap_or(1);
    let (w, h) = if orient >= 5 { (h, w) } else { (w, h) };
    Some(ImgInfo { kind: ImgKind::Webp, w, h, orient })
}

/// The `EXIF` chunk of an extended WebP (a TIFF block, some writers put `Exif\0\0` in front).
fn webp_orientation(d: &[u8]) -> Option<u8> {
    if d.get(12..16)? != b"VP8X" {
        return None;
    }
    let mut at = 12_usize;
    loop {
        let start = at.checked_add(8)?;
        let len = le32(d, at + 4)? as usize;
        if d.get(at..at + 4)? == b"EXIF" {
            let t = d.get(start..start.checked_add(len)?)?;
            return exif_orientation(t.strip_prefix(b"Exif\0\0").unwrap_or(t));
        }
        // chunks are padded to an even length
        at = start.checked_add(len)?.checked_add(len & 1)?;
    }
}
