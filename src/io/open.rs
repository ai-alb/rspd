//! Reads one file into a `Source`. The reason text of an error finishes the sentence `"name": <reason>`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use hayro_syntax::{DecryptionError, LoadPdfError, Pdf};

use super::imghead::{self, Probe};
use crate::model::source::{Source, SourceKind};

/// Asks the person for a password: the file name, and whether the last one was wrong. `None` = cancelled.
pub type AskPassword<'a> = &'a mut dyn FnMut(&str, bool) -> Option<String>;

/// A file is read whole and kept for the session; above this size it is refused with a line (R27).
const MAX_FILE: u64 = 2 << 30;

pub fn open(path: &Path, id: u64, ask: AskPassword) -> Result<Source, String> {
    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let meta = std::fs::metadata(path).map_err(|_| "the file could not be read.".to_string())?;
    if meta.len() > MAX_FILE {
        return Err("the file is bigger than 2 GB.".into());
    }
    let data = std::fs::read(path).map_err(|_| "the file could not be read.".to_string())?;
    from_bytes(data, name, path.to_path_buf(), meta.modified().ok(), id, ask)
}

/// A file that is already in memory (the file read above, or a picture pasted from the clipboard, which has no path).
pub fn from_bytes(data: Vec<u8>, name: String, path: PathBuf, time: Option<SystemTime>, id: u64, ask: AskPassword) -> Result<Source, String> {
    crate::guard::run(|| read_bytes(data, name, path, time, id, ask)).unwrap_or_else(|_| Err("the file could not be read (internal error).".to_owned()))
}

fn read_bytes(data: Vec<u8>, name: String, path: PathBuf, time: Option<SystemTime>, id: u64, ask: AskPassword) -> Result<Source, String> {
    if data.is_empty() {
        return Err("the file is empty.".into());
    }
    let bytes = data.len() as u64;
    let is_pdf_name = Path::new(&name).extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    // the first bytes decide (R28: a picture saved as `x.pdf` is a picture); a `.pdf` name still takes every other
    // file, so a damaged PDF gets the PDF line
    let kind = match imghead::probe(&data) {
        Probe::Image(info) => SourceKind::Image { data, info },
        Probe::Pdf => open_pdf(data, &name, ask)?,
        _ if is_pdf_name => open_pdf(data, &name, ask)?,
        Probe::Avif => return Err("AVIF is not supported yet.".into()),
        Probe::Damaged => return Err("the image could not be decoded.".into()),
        Probe::Unknown => return Err("unsupported file type (use PDF, JPG, PNG, WebP, GIF or BMP).".into()),
    };
    Ok(Source { id, name, path, bytes, time, kind })
}

fn open_pdf(data: Vec<u8>, name: &str, ask: AskPassword) -> Result<SourceKind, String> {
    let data = Arc::new(data);
    let mut password = String::new();
    let mut wrong = false;
    let pdf = loop {
        match Pdf::new_with_password(data.clone(), &password) {
            Ok(pdf) => break pdf,
            Err(LoadPdfError::Decryption(DecryptionError::PasswordProtected)) => match ask(name, wrong) {
                Some(p) => {
                    password = p;
                    wrong = true;
                }
                None => return Err("the PDF is password-protected and no password was given.".into()),
            },
            Err(LoadPdfError::Decryption(_)) => return Err("this PDF uses an encryption that is not supported.".into()),
            Err(LoadPdfError::Invalid) => return Err("the file looks damaged or is not a valid PDF.".into()),
        }
    };
    let pages: Vec<(f32, f32)> = pdf.pages().iter().map(|p| p.render_dimensions()).collect();
    if pages.is_empty() {
        return Err("the PDF has no pages.".into());
    }
    // `wrong` is set once a password was asked for; the loop only ends with a password that worked
    Ok(SourceKind::Pdf { pdf, pages, locked: wrong })
}
