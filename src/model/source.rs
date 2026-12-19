//! A file the pages come from. Never changes after it is read; pages share it through `Arc`.

use std::path::PathBuf;
use std::time::SystemTime;

use hayro_syntax::Pdf;

use crate::io::imghead::ImgInfo;

pub enum SourceKind {
    /// A PDF: parsed once (decrypted when it was protected), pages read lazily. `pages` holds the size of each page in points.
    Pdf {
        pdf: Pdf,
        pages: Vec<(f32, f32)>,
        /// A password was asked for when the file was added: an export is not encrypted.
        locked: bool,
    },
    /// A picture: the file bytes stay in memory (decoded later, for thumbnails and export).
    Image {
        data: Vec<u8>,
        info: ImgInfo,
    },
}

pub struct Source {
    pub id: u64,
    /// File name without folder.
    pub name: String,
    pub path: PathBuf,
    /// Size of the file in bytes.
    pub bytes: u64,
    /// Last change of the file, for the sort by file time.
    pub time: Option<SystemTime>,
    pub kind: SourceKind,
}
