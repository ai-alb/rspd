//! Size of the PDF the pages would give (html `estimate`, 1090-1266). Pages of PDFs and blank pages are counted
//! by really copying them (the same code as the export, so shared fonts and repeated pages cost what they cost);
//! pictures by the html figures: PNG and JPEG file size, GIF x 1.5, BMP x 0.4, the rest pixels x 0.4 bytes.

use std::collections::HashSet;
use std::sync::Arc;

use super::imgest::jpg_bpp;
use super::pdf::{self, Options};
use super::sink::Count;
use crate::io::imghead::ImgKind;
use crate::model::page::{Page, PageSrc};
use crate::model::source::SourceKind;

/// Bytes per pixel of a typical photo as JPEG at quality 0.92 (html `jpgBpp(.92)`, table value 0.4).
const PHOTO_BPP: f64 = 0.4;

/// The estimated size, `None` when stopped (`stop` returned true) or a page could not be copied. `jpeg` = the PDF option
/// `Compressed JPEG` with `quality` 50 to 100: every picture counts by pixels x bytes per pixel (html `O.mode === 'jpeg'`).
pub fn pdf_bytes(list: &[(Arc<Page>, u16)], jpeg: bool, quality: u8, stop: &dyn Fn() -> bool) -> Option<u64> {
    let copied: Vec<(Arc<Page>, u16)> = list.iter().filter(|(page, _)| !matches!(page.src, PageSrc::Image { .. })).cloned().collect();
    let mut total = 0.0_f64;
    if !copied.is_empty() {
        let mut size = Count(0);
        pdf::build(&copied, &Options::default(), &mut size, &mut 0, &mut |_, _| !stop()).ok()?;
        total += size.0 as f64;
    } else {
        // header, catalog and page tree of a file with only pictures
        total += 1500.0;
    }
    // a picture used twice is embedded once
    let mut seen = HashSet::new();
    for (page, _) in list {
        let PageSrc::Image { source } = &page.src else { continue };
        if !seen.insert((source.id, page.crop)) {
            continue;
        }
        let SourceKind::Image { data, info } = &source.kind else { continue };
        // a crop keeps its share of the pixels, so about its share of the bytes (`page.w * page.h` is the cropped size)
        let full = f64::from(info.w) * f64::from(info.h);
        let pixels = if page.crop.is_some() { f64::from(page.w) * f64::from(page.h) } else { full };
        let bytes = data.len() as f64 * if full > 0.0 { (pixels / full).min(1.0) } else { 1.0 };
        total += if jpeg {
            pixels * jpg_bpp(f64::from(quality) / 100.0)
        } else {
            match info.kind {
                ImgKind::Png | ImgKind::Jpeg => bytes,
                ImgKind::Gif => bytes * 1.5,
                ImgKind::Bmp => bytes * 0.4,
                ImgKind::Webp | ImgKind::Avif => pixels * PHOTO_BPP,
            }
        };
        // one page dictionary and content stream per picture page
        total += 700.0;
    }
    if stop() {
        return None;
    }
    Some(total.round() as u64)
}
