//! The words of a PDF page (`find`: glyph boxes grouped into lines and boxes, for Select and copy text in the preview) and
//! the boxes of OCR lines in points (`ocrbox`).

mod find;
mod group;
mod ocrbox;

pub use find::{find, CallGlyphs, Found};
pub use ocrbox::{to_points, PxBox};
