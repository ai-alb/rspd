//! Every font on this PC (v9.61): Windows, the user's own folder and the fonts Adobe Fonts activated. Read once per run.
//! A font family is named by an id (0 = auto), a face in it by the key `family x 4 + bold + 2 x italic`.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use skrifa::prelude::{FontRef, MetadataProvider};
use skrifa::string::StringId;

/// Larger files are skipped (huge CJK collections).
const MAX_FILE: u64 = 40 << 20;
/// Faces read from one collection at most.
const MAX_FACES: u32 = 64;
/// Folders deeper than this below a font folder are not read.
const MAX_DEPTH: u8 = 3;

/// One face of one font file.
#[derive(Clone, Debug)]
pub struct Face {
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    /// PostScript name and full name: what a PDF calls the font.
    pub postscript: String,
    pub full: String,
    pub path: PathBuf,
    pub index: u32,
}

/// All faces, and the family names in order (family id = place + 1).
#[derive(Default)]
pub struct Catalog {
    pub faces: Vec<Face>,
    pub families: Vec<String>,
}

/// A font a PDF names, found on this PC.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Match {
    pub family: u16,
    pub bold: bool,
    pub italic: bool,
}

/// Letters and digits only, lower case.
fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// `norm` without the foundry endings PDF names carry (`ArialMT`, `TimesNewRomanPSMT`).
fn bare(s: &str) -> String {
    let n = norm(s);
    ["psmt", "mt", "ps"].iter().find_map(|e| n.strip_suffix(e).filter(|r| !r.is_empty()).map(str::to_owned)).unwrap_or(n)
}

impl Catalog {
    pub fn new(faces: Vec<Face>) -> Self {
        let mut families: Vec<String> = faces.iter().map(|f| f.family.clone()).collect();
        families.sort_by_key(|f| f.to_lowercase());
        families.dedup();
        families.truncate(usize::from(u16::MAX) - 1);
        Self { faces, families }
    }

    pub fn family_id(&self, name: &str) -> Option<u16> {
        self.families.iter().position(|f| f.eq_ignore_ascii_case(name)).and_then(|k| u16::try_from(k + 1).ok())
    }

    pub fn family_name(&self, id: u16) -> Option<&str> {
        self.families.get(usize::from(id).checked_sub(1)?).map(String::as_str)
    }

    /// The face of family `id` in the asked style, `None` = the family has no such style (nothing is faked).
    pub fn face(&self, id: u16, bold: bool, italic: bool) -> Option<&Face> {
        let name = self.family_name(id)?;
        self.faces.iter().find(|f| f.bold == bold && f.italic == italic && f.family == name)
    }

    /// The installed font a PDF's `BaseFont` name means. `None` = not installed.
    pub fn matching(&self, base: &str) -> Option<Match> {
        let name = base.split_once('+').map_or(base, |p| p.1);
        let whole = bare(name);
        if whole.is_empty() {
            return None;
        }
        let of = |f: &Face| self.family_id(&f.family).map(|family| Match { family, bold: f.bold, italic: f.italic });
        let exact = self.faces.iter().find(|f| norm(&f.postscript) == norm(name) || norm(&f.full) == norm(name));
        if let Some(m) = exact.or_else(|| self.faces.iter().find(|f| bare(&f.postscript) == whole || bare(&f.full) == whole)).and_then(of) {
            return Some(m);
        }
        // `Family-BoldItalic` or `Family,Bold`
        let (head, tail) = name.split_once(['-', ',']).unwrap_or((name, ""));
        let tail = tail.to_ascii_lowercase();
        let lower = name.to_ascii_lowercase();
        let bold = tail.contains("bold") || lower.ends_with("bold");
        let italic = tail.contains("italic") || tail.contains("oblique");
        let mut wanted = bare(head);
        // the standard PDF names Windows has under another name
        for (pdf, windows) in [("helvetica", "arial"), ("times", "timesnewroman"), ("courier", "couriernew")] {
            if wanted == pdf && !self.families.iter().any(|f| bare(f) == pdf) {
                wanted = windows.to_owned();
            }
        }
        let family = self.families.iter().position(|f| bare(f) == wanted)?;
        Some(Match { family: u16::try_from(family + 1).ok()?, bold, italic })
    }
}

fn read_face(font: &FontRef<'_>, path: &Path, index: u32) -> Option<Face> {
    let get = |id| font.localized_strings(id).english_or_first().map(|s| s.chars().collect::<String>()).unwrap_or_default();
    let family = get(StringId::FAMILY_NAME);
    if family.is_empty() {
        return None;
    }
    let style = get(StringId::SUBFAMILY_NAME).to_ascii_lowercase();
    Some(Face {
        family,
        bold: style.contains("bold"),
        italic: style.contains("italic") || style.contains("oblique"),
        postscript: get(StringId::POSTSCRIPT_NAME),
        full: get(StringId::FULL_NAME),
        path: path.to_owned(),
        index,
    })
}

/// A TrueType, OpenType or collection file by its first bytes (Adobe's activated fonts have no extension).
fn is_font(path: &Path) -> bool {
    use std::io::Read as _;
    let mut head = [0u8; 4];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && (head == [0, 1, 0, 0] || &head == b"OTTO" || &head == b"true" || &head == b"ttcf")
}

fn walk_dir(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    for entry in list.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            if depth < MAX_DEPTH {
                walk_dir(&path, depth + 1, out);
            }
        } else if entry.metadata().is_ok_and(|m| m.len() <= MAX_FILE) && is_font(&path) {
            out.push(path);
        }
    }
}

/// Every font file of this PC.
pub fn files() -> Vec<PathBuf> {
    let var = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let dirs = [
        Some(var("WINDIR").unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join("Fonts")),
        var("LOCALAPPDATA").map(|d| d.join(r"Microsoft\Windows\Fonts")),
        var("APPDATA").map(|d| d.join(r"Adobe\CoreSync\plugins\livetype")),
    ];
    let mut out = Vec::new();
    for dir in dirs.into_iter().flatten() {
        walk_dir(&dir, 0, &mut out);
    }
    out
}

/// The fonts of this PC, read on the first call (slow: call it off the UI thread first).
pub fn get() -> &'static Catalog {
    static ALL: OnceLock<Catalog> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut faces = Vec::new();
        for path in files() {
            let Ok(data) = std::fs::read(&path) else { continue };
            // a plain font file has face 0 only; a collection ends at the first index it lacks
            for index in 0..MAX_FACES {
                let Ok(font) = FontRef::from_index(&data, index) else { break };
                faces.extend(read_face(&font, &path, index));
                if !data.starts_with(b"ttcf") {
                    break;
                }
            }
        }
        Catalog::new(faces)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(family: &str, bold: bool, italic: bool, postscript: &str) -> Face {
        Face { family: family.to_owned(), bold, italic, postscript: postscript.to_owned(), full: String::new(), path: PathBuf::new(), index: 0 }
    }

    fn cat() -> Catalog {
        Catalog::new(vec![
            face("Arial", false, false, "ArialMT"),
            face("Arial", true, false, "Arial-BoldMT"),
            face("Myriad Pro", false, false, "MyriadPro-Regular"),
            face("Myriad Pro", false, true, "MyriadPro-It"),
            face("Times New Roman", false, false, "TimesNewRomanPSMT"),
        ])
    }

    #[test]
    fn postscript_name_with_subset_tag() {
        let c = cat();
        assert_eq!(c.matching("ABCDEF+MyriadPro-It"), Some(Match { family: 2, bold: false, italic: true }));
        assert_eq!(c.matching("ArialMT"), Some(Match { family: 1, bold: false, italic: false }));
    }

    #[test]
    fn family_and_style_words_and_stand_ins() {
        let c = cat();
        assert_eq!(c.matching("Arial,Bold"), Some(Match { family: 1, bold: true, italic: false }));
        assert_eq!(c.matching("Helvetica-BoldOblique"), Some(Match { family: 1, bold: true, italic: true }));
        assert_eq!(c.matching("Times-Roman"), Some(Match { family: 3, bold: false, italic: false }));
        assert_eq!(c.matching("QWERTY+Garamond"), None);
    }

    #[test]
    fn faces_by_style() {
        let c = cat();
        assert_eq!(c.family_id("arial"), Some(1));
        assert!(c.face(1, true, false).is_some());
        assert!(c.face(1, false, true).is_none());
        assert!(c.face(0, false, false).is_none());
    }
}
