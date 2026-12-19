//! Reads one file into a `Source`. The reason text of an error finishes the sentence `"name": <reason>`.

use std::path::Path;
use std::sync::Arc;

use hayro_syntax::{DecryptionError, LoadPdfError, Pdf};

use super::imghead::{self, Probe};
use crate::model::source::{Source, SourceKind};

/// Asks the person for a password: the file name, and whether the last one was wrong. `None` = cancelled.
pub type AskPassword<'a> = &'a mut dyn FnMut(&str, bool) -> Option<String>;

pub fn open(path: &Path, id: u64, ask: AskPassword) -> Result<Source, String> {
    let name = path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
    let meta = std::fs::metadata(path).map_err(|_| "the file could not be read.".to_string())?;
    let data = std::fs::read(path).map_err(|_| "the file could not be read.".to_string())?;
    if data.is_empty() {
        return Err("the file is empty.".into());
    }
    let is_pdf_name = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
    let kind = if is_pdf_name {
        open_pdf(data, &name, ask)?
    } else {
        match imghead::probe(&data) {
            Probe::Image(info) => SourceKind::Image { data, info },
            Probe::Pdf => open_pdf(data, &name, ask)?,
            Probe::Avif => return Err("AVIF is not supported yet.".into()),
            Probe::Damaged => return Err("the image could not be decoded.".into()),
            Probe::Unknown => return Err("unsupported file type (use PDF, JPG, PNG, WebP, GIF or BMP).".into()),
        }
    };
    Ok(Source { id, name, path: path.to_path_buf(), bytes: meta.len(), time: meta.modified().ok(), kind })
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
    Ok(SourceKind::Pdf { pdf, pages })
}
