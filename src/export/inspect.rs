//! What the added files hold that can tell who they came from (design.md, identifying info). Read only.

use std::collections::HashSet;
use std::sync::Arc;

use hayro_syntax::object::{Array, Dict, MaybeRef, Name as SrcName, Object, ObjectIdentifier, Stream, String as SrcString};
use hayro_syntax::Pdf;

use crate::model::page::{Page, PageSrc};
use crate::model::source::SourceKind;

/// Rows kept at most, and letters of one value.
const MAX_ROWS: usize = 2000;
const MAX_TEXT: usize = 200;

/// The kinds, in the order they are shown.
pub const KINDS: [&str; 8] = ["Document info", "Picture data", "Comments", "Attached files", "Form answers", "Signatures", "Hidden layers", "File paths in links"];
pub const DOC: usize = 0;
pub const PICTURE: usize = 1;
pub const COMMENT: usize = 2;
pub const ATTACHED: usize = 3;
pub const FORM: usize = 4;
pub const SIGNATURE: usize = 5;
pub const LAYER: usize = 6;
pub const LINK: usize = 7;
/// Every kind a PDF export can leave out: all but hidden layers.
pub const EVERYTHING: u8 = !bit(LAYER);

/// The place of `kind` in a set of kinds to remove.
pub const fn bit(kind: usize) -> u8 {
    1 << kind
}

pub struct Row {
    /// Index into `KINDS`.
    pub kind: usize,
    pub file: String,
    pub value: String,
}

struct Scan {
    rows: Vec<Row>,
    seen: HashSet<(usize, String, String)>,
}

impl Scan {
    fn add(&mut self, kind: usize, file: &str, value: String) {
        let value: String = value.chars().take(MAX_TEXT).map(|c| if c.is_control() { ' ' } else { c }).collect();
        if self.rows.len() < MAX_ROWS && !value.trim().is_empty() && self.seen.insert((kind, file.to_owned(), value.clone())) {
            self.rows.push(Row { kind, file: file.to_owned(), value });
        }
    }
}

/// A PDF text string: UTF-16 with its mark, else one byte per letter.
fn text(b: &[u8]) -> String {
    match b {
        [0xFE, 0xFF, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => b.iter().map(|&c| char::from(c)).collect(),
    }
}

fn string(d: &Dict<'_>, key: &[u8]) -> Option<String> {
    d.get::<SrcString<'_>>(key).map(|s| text(s.as_bytes()))
}

fn name_is(d: &Dict<'_>, key: &[u8], want: &[u8]) -> bool {
    d.get::<SrcName<'_>>(key).is_some_and(|n| &*n == want)
}

/// The dictionaries of an array, direct or by reference; other entries are skipped.
fn dicts<'a>(pdf: &'a Pdf, a: &Array<'a>) -> Vec<Dict<'a>> {
    a.raw_iter()
        .take(MAX_ROWS * 2)
        .filter_map(|item| match item {
            MaybeRef::Ref(r) => pdf.xref().get::<Dict<'a>>(ObjectIdentifier::new(r.obj_number, r.gen_number)),
            MaybeRef::NotRef(Object::Dict(d)) => Some(d),
            MaybeRef::NotRef(_) => None,
        })
        .collect()
}

fn file_name(spec: &Dict<'_>) -> Option<String> {
    string(spec, b"UF").or_else(|| string(spec, b"F"))
}

/// Document info, attached files, form answers, signatures and layers of a whole PDF.
fn whole(s: &mut Scan, file: &str, pdf: &Pdf) {
    let m = pdf.metadata();
    for (what, v) in [("Title", &m.title), ("Author", &m.author), ("Subject", &m.subject), ("Keywords", &m.keywords), ("Made with", &m.creator), ("Saved with", &m.producer)] {
        if let Some(v) = v {
            let v = text(v);
            if !v.trim().is_empty() {
                s.add(DOC, file, format!("{what}: {v}"));
            }
        }
    }
    for (what, d) in [("Created", &m.creation_date), ("Changed", &m.modification_date)] {
        if let Some(d) = d {
            s.add(DOC, file, format!("{what}: {:04}-{:02}-{:02} {:02}:{:02}", d.year, d.month, d.day, d.hour, d.minute));
        }
    }
    let Some(cat) = pdf.xref().get::<Dict<'_>>(pdf.xref().root_id()) else { return };
    if cat.get::<Stream<'_>>(b"Metadata").is_some() {
        s.add(DOC, file, "Hidden XML description (XMP)".to_owned());
    }
    // the name tree of files attached to the document
    let mut nodes: Vec<Dict<'_>> = cat.get::<Dict<'_>>(b"Names").and_then(|n| n.get::<Dict<'_>>(b"EmbeddedFiles")).into_iter().collect();
    let mut budget = MAX_ROWS;
    while let Some(node) = nodes.pop() {
        if budget == 0 {
            break;
        }
        budget -= 1;
        if let Some(a) = node.get::<Array<'_>>(b"Names") {
            for spec in dicts(pdf, &a) {
                s.add(ATTACHED, file, file_name(&spec).unwrap_or_else(|| "Unnamed file".to_owned()));
            }
        }
        if let Some(a) = node.get::<Array<'_>>(b"Kids") {
            nodes.extend(dicts(pdf, &a));
        }
    }
    let mut fields = cat.get::<Dict<'_>>(b"AcroForm").and_then(|f| f.get::<Array<'_>>(b"Fields")).map_or_else(Vec::new, |a| dicts(pdf, &a));
    let mut budget = MAX_ROWS * 2;
    while let Some(f) = fields.pop() {
        if budget == 0 {
            break;
        }
        budget -= 1;
        let name = string(&f, b"T").unwrap_or_default();
        if let Some(sig) = f.get::<Dict<'_>>(b"V").filter(|_| name_is(&f, b"FT", b"Sig")) {
            s.add(SIGNATURE, file, string(&sig, b"Name").unwrap_or_else(|| format!("Signed, field {name}")));
        } else if let Some(v) = string(&f, b"V").filter(|v| !v.trim().is_empty()) {
            s.add(FORM, file, format!("{name}: {v}"));
        }
        if let Some(a) = f.get::<Array<'_>>(b"Kids") {
            fields.extend(dicts(pdf, &a));
        }
    }
    if let Some(a) = cat.get::<Dict<'_>>(b"OCProperties").and_then(|p| p.get::<Array<'_>>(b"OCGs")) {
        for layer in dicts(pdf, &a) {
            s.add(LAYER, file, string(&layer, b"Name").unwrap_or_else(|| "Unnamed layer".to_owned()));
        }
    }
}

/// Comments, paperclips, link paths and picture data of one listed page.
fn one_page(s: &mut Scan, file: &str, pdf: &Pdf, index: usize, pictures: &mut HashSet<(u32, i32)>) {
    let Some(page) = pdf.pages().get(index) else { return };
    let raw = page.raw();
    let notes = raw.get::<Array<'_>>(b"Annots").map_or_else(Vec::new, |a| dicts(pdf, &a));
    for note in notes {
        let Some(kind) = note.get::<SrcName<'_>>(b"Subtype") else { continue };
        match &*kind {
            b"Widget" | b"Popup" => {}
            b"Link" => {
                let Some(a) = note.get::<Dict<'_>>(b"A") else { continue };
                if let Some(u) = a.get::<SrcString<'_>>(b"URI").map(|u| text(u.as_bytes())).filter(|u| u.starts_with("file:")) {
                    s.add(LINK, file, u);
                } else if name_is(&a, b"S", b"GoToR") || name_is(&a, b"S", b"Launch") {
                    if let Some(path) = string(&a, b"F").or_else(|| a.get::<Dict<'_>>(b"F").and_then(|f| file_name(&f))) {
                        s.add(LINK, file, path);
                    }
                }
            }
            b"FileAttachment" => {
                let name = note.get::<Dict<'_>>(b"FS").and_then(|f| file_name(&f));
                s.add(ATTACHED, file, format!("Page {}: {}", index + 1, name.unwrap_or_else(|| "Unnamed file".to_owned())));
            }
            _ => {
                let who = string(&note, b"T").unwrap_or_else(|| "No name".to_owned());
                let said = string(&note, b"Contents").unwrap_or_default();
                s.add(COMMENT, file, format!("Page {}: {who}: {said}", index + 1));
            }
        }
    }
    for key in super::orig::picture_keys(&page).0 {
        if !pictures.insert(key) {
            continue;
        }
        if let Some(stream) = pdf.xref().get::<Stream<'_>>(ObjectIdentifier::new(key.0, key.1)) {
            for (what, v) in super::exif::facts(&stream.raw_data()) {
                s.add(PICTURE, file, format!("Page {}: {what}: {v}", index + 1));
            }
        }
    }
}

/// Everything found in the files behind `pages`.
pub fn scan(pages: &[Arc<Page>]) -> Vec<Row> {
    let mut s = Scan { rows: Vec::new(), seen: HashSet::new() };
    let mut files = HashSet::new();
    let mut pictures = std::collections::HashMap::<u64, HashSet<(u32, i32)>>::new();
    for page in pages {
        match &page.src {
            PageSrc::Pdf { source, index } => {
                if let SourceKind::Pdf { pdf, .. } = &source.kind {
                    // untrusted input: a panic in one file or page must not lose the rest
                    if files.insert(source.id) {
                        let _ = crate::guard::run(|| whole(&mut s, &source.name, pdf));
                    }
                    let seen = pictures.entry(source.id).or_default();
                    let _ = crate::guard::run(|| one_page(&mut s, &source.name, pdf, *index, seen));
                }
            }
            PageSrc::Image { source } => {
                if let SourceKind::Image { data, .. } = &source.kind {
                    if files.insert(source.id) {
                        for (what, v) in super::exif::facts(data) {
                            s.add(PICTURE, &source.name, format!("{what}: {v}"));
                        }
                    }
                }
            }
            PageSrc::Blank { .. } => {}
        }
    }
    s.rows.sort_by_key(|r| r.kind);
    s.rows
}
