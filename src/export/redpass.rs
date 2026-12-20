//! The content stream of a page with text edits and black boxes (redaction R2b, design.md "R2"). The edits go in first
//! (`textedit::edited_content`); the page that results is written as a one-page file in memory and read again, so the
//! glyphs are found where the page really draws them, moved and new text included; then the text under the boxes is cut.

use std::sync::Arc;

use hayro_syntax::Pdf;

use crate::model::page::Page;
use crate::textedit::{self, Edited, TextEdits};

/// `page` is the page of the model, `src` the same page in its file, `e` its edits. `Err` = why the page cannot be
/// written: the export stops and says so (nothing is dropped silently).
pub fn content(page: &Page, src: &hayro_syntax::page::Page<'_>, e: &TextEdits) -> Result<Edited, String> {
    if e.redact.is_empty() {
        return textedit::edited_content(src, e);
    }
    let first = TextEdits { boxes: e.boxes.clone(), added: e.added.clone(), redact: Vec::new() };
    if first.boxes.is_empty() && first.added.is_empty() {
        let content = textedit::remove_under(src, &e.redact)?;
        return Ok(Edited { content, fonts: Vec::new() });
    }
    let edited = textedit::edited_content(src, &first)?;
    let mut one = Page::new(0, page.src.clone(), page.w, page.h);
    one.edits = Some(Arc::new(first));
    let bytes = super::onepage::bytes(&one)?;
    let pdf = Pdf::new_with_password(Arc::new(bytes), "").map_err(|_| "The page with its edits could not be read again.".to_owned())?;
    let pages = pdf.pages();
    let again = pages.get(0).ok_or("The page with its edits could not be read again.")?;
    let content = textedit::remove_under(again, &e.redact)?;
    Ok(Edited { content, fonts: edited.fonts })
}
