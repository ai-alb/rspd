//! The words of a PDF page (`find`: glyph boxes grouped into lines and boxes, for Select and copy text in the preview).

mod find;
mod group;

pub use find::{find, CallGlyphs, Found};
