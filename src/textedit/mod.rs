//! Text editing of PDF pages (design.md, "text edit plan"). E1: find the text boxes of a page, read only.

#[allow(dead_code)]
mod apply;
mod find;
mod group;
#[allow(dead_code)]
mod lex;
#[allow(dead_code)]
mod walk;

pub use find::{find, Found};
