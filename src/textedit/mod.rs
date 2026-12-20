//! Text editing of PDF pages (design.md, "text edit plan"). E1: find the text boxes of a page, read only.

mod find;
mod group;

pub use find::{find, Found};
