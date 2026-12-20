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
#[allow(dead_code)] // used by the OCR boxes of the tool (E6b2)
mod ocrbox;
#[allow(dead_code)]
mod typeset;
mod xform;

pub use apply::{BoxEdit, Mat, NewBox, TextEdits};
pub use fontembed::{EditFont, FAMILY_NAMES};
pub use typeset::Align;
pub use find::{find, Found};
pub use group::TextBox;
pub use xform::{is_identity, map, matrix, pose, unmap, Pose, IDENTITY};

/// A page's content with the edits applied, and the fonts its new texts need (one per style used).
pub struct Edited {
    pub content: Vec<u8>,
    pub fonts: Vec<EditFont>,
}

/// The content stream of `page` with `edits` applied (E2b, E3b). `Err` = why this page cannot be edited safely: the export
/// stops and says so, an edit is never dropped silently.
pub fn edited_content(page: &hayro_syntax::page::Page<'_>, edits: &TextEdits) -> Result<Edited, String> {
    let found = find(page).ok_or("The page has no usable size.")?;
    let content = page.page_stream().ok_or("The page has no content.")?;
    let mut done = apply::apply(content, &found.frames, &found.init, &edits.boxes)?;
    for n in &edits.added {
        if n.text.trim().is_empty() || !n.size.is_finite() || n.size <= 0.0 {
            continue;
        }
        done.jobs.push(apply::new_job(n, &found.init)?);
    }
    if done.jobs.is_empty() {
        return Ok(Edited { content: done.content, fonts: Vec::new() });
    }
    let (blocks, fonts) = fontembed::embed_all(&done.jobs)?;
    done.content.push(b'\n');
    done.content.extend_from_slice(&blocks);
    Ok(Edited { content: done.content, fonts })
}
