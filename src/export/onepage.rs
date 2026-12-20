//! One page with text edits as a PDF of its own, in memory: what the thumbnail draws (the picture of an edited page comes
//! from the same export code that writes the file, so the card shows what the file will hold).

use std::sync::Arc;

use super::pdf::{self, Options};
use crate::model::page::Page;

/// The page alone, edits applied, no straightening (the caller turns the picture). `Err` = why the edits do not apply.
pub fn bytes(page: &Page) -> Result<Vec<u8>, String> {
    let mut one = Page::new(0, page.src.clone(), page.w, page.h);
    one.edits = page.edits.clone();
    let mut out = Vec::new();
    pdf::build(&[(Arc::new(one), 0)], &Options::default(), &mut out, &mut Default::default(), &mut |_, _| true)?;
    Ok(out)
}
