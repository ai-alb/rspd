//! A file the pages come from. Never changes after it is read; pages share it through `Arc`.

use std::path::PathBuf;
use std::time::SystemTime;

use hayro_syntax::Pdf;

use crate::io::imghead::ImgInfo;

pub enum SourceKind {
    /// A PDF: parsed once (decrypted when it was protected), pages read lazily. `pages` holds the size of each page in points.
    Pdf {
        #[allow(dead_code)] // read by the renderer (v0.3)
        pdf: Pdf,
        pages: Vec<(f32, f32)>,
    },
    /// A picture: the file bytes stay in memory (decoded later, for thumbnails and export).
    Image {
        #[allow(dead_code)] // read by the decoder (v0.3)
        data: Vec<u8>,
        info: ImgInfo,
    },
}

pub struct Source {
    #[allow(dead_code)] // read by the thumbnail cache (v0.3)
    pub id: u64,
    /// File name without folder.
    pub name: String,
    #[allow(dead_code)] // read by export names (v0.6)
    pub path: PathBuf,
    /// Size of the file in bytes.
    pub bytes: u64,
    /// Last change of the file, for the sort by file time.
    #[allow(dead_code)] // read by the sort by file time (v0.5)
    pub time: Option<SystemTime>,
    pub kind: SourceKind,
}
