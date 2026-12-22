//! What a picture file says about its colours: the ICC profile (R94) and the Adobe marker of a CMYK JPEG (R93).

use image::ImageDecoder;
use pdf_writer::writers::ImageXObject;
use pdf_writer::{Filter, Finish, Ref};

use super::copier::Alloc;
use super::sink::Sink;

/// Writes the profile of the picture file `data` as an object, when it has one made for `comps` colour values a pixel
/// (1 grey, 3 RGB, 4 CMYK). A profile for another colour space (a CMYK picture stored as RGB) is left out.
pub fn write(out: &mut Sink<'_>, alloc: &mut Alloc, data: &[u8], comps: u8) -> Option<Ref> {
    let mut decoder = crate::io::decode::reader(data).ok()?.into_decoder().ok()?;
    let profile = decoder.icc_profile().ok()??;
    let space: &[u8] = match comps {
        1 => b"GRAY",
        3 => b"RGB ",
        4 => b"CMYK",
        _ => return None,
    };
    // bytes 16 to 19 of the profile header name its colour space
    if profile.get(16..20)? != space {
        return None;
    }
    let id = alloc.next();
    let body = super::imgpage::flate(&profile);
    let mut icc = out.icc_profile(id, &body);
    icc.n(i32::from(comps));
    icc.filter(Filter::FlateDecode);
    icc.finish();
    Some(id)
}

/// The colour space of an image object: the profile when there is one, else the device space of `comps`.
pub fn set_space(x: &mut ImageXObject<'_>, comps: u8, icc: Option<Ref>) {
    match (icc, comps) {
        (Some(profile), _) => x.color_space().icc_based(profile),
        (None, 1) => x.color_space().device_gray(),
        (None, 4) => x.color_space().device_cmyk(),
        (None, _) => x.color_space().device_rgb(),
    }
}

/// True when the JPEG has the `Adobe` APP14 segment: its writer stores CMYK values inverted.
pub fn adobe_marker(d: &[u8]) -> bool {
    let mut at = 2;
    loop {
        let Some(&[0xFF, code]) = d.get(at..at + 2) else { return false };
        match code {
            // fill byte
            0xFF => at += 1,
            0x01 | 0xD0..=0xD8 => at += 2,
            0xD9 | 0xDA => return false,
            _ => {
                let Some(&[a, b]) = d.get(at + 2..at + 4) else { return false };
                if code == 0xEE && d.get(at + 4..at + 9) == Some(b"Adobe") {
                    return true;
                }
                at += 2 + usize::from(u16::from_be_bytes([a, b]));
            }
        }
    }
}
