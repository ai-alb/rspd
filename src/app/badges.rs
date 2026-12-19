//! Card badge of PDF pages (html `origOf` of a PDF page, 1171): the biggest picture the page draws, read once per page on
//! one thread so the frame never waits for a content walk. The text lands in `Page.badge`.

use std::sync::Arc;
use std::thread;

use eframe::egui;

use super::App;
use crate::export::orig;
use crate::model::page::{Page, PageSrc};
use crate::model::source::SourceKind;
use crate::ui::grid::fmt_size;

/// Badge text (`JPEG \u{b7} 1.2 MB`) and tooltip (html 958) for the biggest picture of the page, `None` for a page without pictures.
fn badge_of(page: &Page) -> Option<(String, String)> {
    crate::guard::run(|| badge_page(page)).ok().flatten()
}

fn badge_page(page: &Page) -> Option<(String, String)> {
    let PageSrc::Pdf { source, index } = &page.src else { return None };
    let SourceKind::Pdf { pdf, .. } = &source.kind else { return None };
    let pages = pdf.pages();
    let (pic, _) = orig::picture_facts(pages.get(*index)?);
    let pic = pic?;
    let text = if pic.bytes > 0 { format!("{} \u{b7} {}", pic.codec, fmt_size(pic.bytes)) } else { pic.codec.to_owned() };
    let mut tip = format!("Original picture: {}", pic.codec);
    if pic.w > 0.0 && pic.h > 0.0 {
        tip.push_str(&format!(" \u{b7} {} \u{d7} {} px", pic.w.round(), pic.h.round()));
    }
    if pic.bytes > 0 {
        tip.push_str(&format!(" \u{b7} {}", fmt_size(pic.bytes)));
    }
    Some((text, tip))
}

impl App {
    /// Once a frame: PDF pages that have no badge yet go to the thread, once each.
    pub(super) fn update_badges(&mut self, ctx: &egui::Context) {
        let todo: Vec<Arc<Page>> = self.items.iter().filter(|item| item.page.pdf_page_no().is_some() && item.page.ask_badge()).map(|item| item.page.clone()).collect();
        if todo.is_empty() {
            return;
        }
        let ctx = ctx.clone();
        thread::spawn(move || {
            for page in todo {
                let _ = page.badge.set(badge_of(&page));
                ctx.request_repaint();
            }
        });
    }
}
