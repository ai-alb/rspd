//! Text editing of PDF pages (design.md, "text edit plan"). E1: find the text boxes of a page, read only. E2b: apply
//! the edits of a page to its content stream for the export.

#[allow(dead_code)]
mod apply;
#[allow(dead_code)]
mod fontembed;
mod find;
mod group;
#[allow(dead_code)]
mod lex;
#[allow(dead_code)]
mod walk;
#[allow(dead_code)]
mod typeset;
mod xform;

pub use apply::{BoxEdit, Mat, TextEdits};
pub use find::{find, Found};
pub use group::TextBox;
pub use xform::{is_identity, map, matrix, pose, unmap, Pose, IDENTITY};

/// The content stream of `page` with `edits` applied (E2b). `Err` = why this page cannot be edited safely: the export
/// stops and says so, an edit is never dropped silently.
pub fn edited_content(page: &hayro_syntax::page::Page<'_>, edits: &TextEdits) -> Result<Vec<u8>, &'static str> {
    let found = find(page).ok_or("The page has no usable size.")?;
    let content = page.page_stream().ok_or("The page has no content.")?;
    apply::apply(content, &found.frames, &found.init, &edits.boxes)
}
