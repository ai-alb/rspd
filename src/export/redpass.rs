//! The content stream of a page with text edits and black boxes (redaction R2b + R2c, design.md "R2"). The edits go in
//! first (`textedit::edited_content`); the page that results is written as a one-page file in memory and read again, so
//! the glyphs are found where the page really draws them, moved and new text included; then the text under the boxes is
//! cut, and the cut page is written and read once more: the proof (`textedit::prove`) must find every other glyph where
//! it was. A page that fails the proof is refused.

use std::sync::Arc;

use hayro_syntax::Pdf;

use crate::model::page::Page;
use crate::textedit::{self, Edited, Raw, TextEdits};

const AGAIN: &str = "The page with its edits could not be read again.";

/// `one` as a file in memory, read again: runs `f` on its page.
fn with_page<T>(one: &Page, f: impl FnOnce(&hayro_syntax::page::Page<'_>) -> Result<T, String>) -> Result<T, String> {
    let bytes = super::onepage::bytes(one)?;
    let pdf = Pdf::new_with_password(Arc::new(bytes), "").map_err(|_| AGAIN.to_owned())?;
    let pages = pdf.pages();
    let page = pages.get(0).ok_or(AGAIN)?;
    f(page)
}

/// `page` is the page of the model, `src` the same page in its file, `e` its edits. `Err` = why the page cannot be
/// written: the export stops and says so (nothing is dropped silently).
pub fn content(page: &Page, src: &hayro_syntax::page::Page<'_>, e: &TextEdits) -> Result<Edited, String> {
    if let Some(raw) = &e.raw {
        return Ok(Edited { content: raw.content.to_vec(), fonts: raw.fonts.to_vec(), pics: Vec::new(), replaced: Vec::new(), cut_words: Vec::new(), font_cuts: Vec::new(), forms: raw.forms.to_vec() });
    }
    let erase = e.erase_rects();
    if e.redact.is_empty() {
        let done = textedit::edited_content(src, e)?;
        if erase.is_empty() {
            return Ok(done);
        }
        // the old picture of scanned lines (E6c): replaced by paper in the page picture, the new words stay on top
        let px = textedit::redo(src, &done.content, &[], &erase).map_err(|why| format!("The old picture of a line could not be filled with paper. {why}"))?;
        return Ok(Edited { content: px.content, pics: px.pics, replaced: px.replaced, ..done });
    }
    let first = TextEdits { boxes: e.boxes.clone(), added: e.added.clone(), redact: Vec::new(), pics: e.pics.clone(), raw: None };
    let (removed, fonts) = if first.boxes.is_empty() && first.added.is_empty() && first.pics.is_empty() {
        // a cropped page in remove mode: the rectangle it keeps (the bands round it are `e.redact`), so line art crossing its edge is cut
        let keep = page.keep.filter(|k| k.remove).map(|k| [f64::from(k.x), f64::from(k.y), f64::from(k.x + k.w), f64::from(k.y + k.h)]);
        (textedit::remove_under(src, &e.redact, keep)?, Vec::new())
    } else {
        let edited = textedit::edited_content(src, &first)?;
        let mut one = Page::new(0, page.src.clone(), page.w, page.h);
        one.edits = Some(Arc::new(first));
        (with_page(&one, |p| textedit::remove_under(p, &e.redact, None))?, edited.fonts)
    };
    let textedit::Removed { content, before, font_cuts, forms } = removed;
    // the proof: the cut page, written and read again
    let mut check = Page::new(0, page.src.clone(), page.w, page.h);
    check.edits = Some(Arc::new(TextEdits { raw: Some(Raw { content: Arc::new(content.clone()), fonts: Arc::new(fonts.clone()), forms: Arc::new(forms.clone()) }), ..TextEdits::default() }));
    let after = with_page(&check, textedit::glyphs)?;
    textedit::prove(&before, &after, &e.redact).map_err(|why| format!("The text under a black box could not be removed safely. {why}"))?;
    // pictures under the boxes (R3): painted out, drawn as new pictures; the page's pictures are read from `src`
    let px = textedit::redo(src, &content, &e.redact, &erase).map_err(|why| format!("A picture under a black box could not be painted out. {why}"))?;
    Ok(Edited { content: px.content, fonts, pics: px.pics, replaced: px.replaced, cut_words: textedit::cut_words(&before, &e.redact), font_cuts, forms })
}
