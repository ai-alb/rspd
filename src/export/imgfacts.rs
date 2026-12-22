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
                What::Picture { file: info.kind, bytes: data.len() as u64 }
            }
            SourceKind::Pdf { .. } => What::Blank,
        },
        PageSrc::Pdf { source, index } => match &source.kind {
            SourceKind::Pdf { pdf, .. } => {
                let pages = pdf.pages();
                match pages.get(*index) {
                    Some(p) => {
                        let (pic, native) = orig::picture_facts(p);
                        let raw = orig::raw_jpeg(p).map(|bytes| bytes.len() as u64);
                        What::Pdf { pic, native, raw }
                    }
                    None => What::Pdf { pic: None, native: None, raw: None },
                }
            }
            SourceKind::Image { .. } => What::Blank,
        },
    };
    // a turned picture is saved as the file it is only by the lossless turn (R58)
    Facts { what, w, h, turned: own % 360 != 0 }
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
