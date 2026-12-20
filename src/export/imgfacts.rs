//! Reads what the size estimate needs from a page (html `analyzePdf`, 1090-1140): one content walk per PDF page.

use std::sync::Arc;

use super::imgest::{Facts, What};
use super::orig;
use crate::model::page::{Page, PageSrc};
use crate::model::source::SourceKind;

/// Facts of one page with its own turn.
pub fn facts(page: &Page, own: u16) -> Facts {
    let (w, h) = (f64::from(page.w), f64::from(page.h));
    let (w, h) = if own % 180 != 0 { (h, w) } else { (w, h) };
    let what = match &page.src {
        PageSrc::Blank { .. } => What::Blank,
        PageSrc::Image { source } => match &source.kind {
            SourceKind::Image { data, info } => {
                // a crop keeps its share of the pixels, so its share of the bytes (a guess for the scan model)
                let full = f64::from(info.w) * f64::from(info.h);
                let share = if page.crop.is_some() && full > 0.0 { (w * h / full).min(1.0) } else { 1.0 };
                What::Picture { file: info.kind, bytes: (data.len() as f64 * share).round() as u64 }
            }
            SourceKind::Pdf { .. } => What::Blank,
        },
        PageSrc::Pdf { source, index } => match &source.kind {
            SourceKind::Pdf { pdf, .. } => {
                let pages = pdf.pages();
                match pages.get(*index) {
                    Some(p) => {
                        let (pic, native) = orig::picture_facts(p);
                        // a straightened or cropped page is no longer the stored picture
                        let raw = if page.skew == 0 && page.keep.is_none() { orig::raw_jpeg(p).map(|bytes| bytes.len() as u64) } else { None };
                        What::Pdf { pic, native, raw }
                    }
                    None => What::Pdf { pic: None, native: None, raw: None },
                }
            }
            SourceKind::Image { .. } => What::Blank,
        },
    };
    // a cropped or straightened picture is never saved as the file it is; a turned one only by the lossless turn (R58)
    Facts { what, w, h, turned: own % 360 != 0, crop: page.crop.is_some() || page.keep.is_some() || page.skew != 0 }
}

/// Facts of every page, `None` when `stop` says so.
pub fn all(items: &[(Arc<Page>, u16)], stop: &dyn Fn() -> bool) -> Option<Vec<Facts>> {
    let mut out = Vec::with_capacity(items.len());
    for (page, own) in items {
        if stop() {
            return None;
        }
        out.push(facts(page, *own));
    }
    Some(out)
}
