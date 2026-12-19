//! File names for the output (html `fileName`, 1429-1457).

/// Name typed in the file name box, cleaned: a known extension cut, characters Windows refuses removed,
/// trailing dots and spaces cut, reserved device names get a `_` in front, empty becomes `combined`.
pub fn file_name(input: &str) -> String {
    let mut name = input.trim_end().to_owned();
    let lower = name.to_ascii_lowercase();
    for ext in [".pdf", ".png", ".jpg", ".jpeg", ".webp", ".zip"] {
        if lower.ends_with(ext) {
            name.truncate(name.len() - ext.len());
            break;
        }
    }
    let kept: String = name.chars().filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && (*c as u32) >= 0x20).collect();
    let mut name = kept.trim().trim_end_matches(['.', ' ']).to_owned();
    if is_reserved(&name) {
        name.insert(0, '_');
    }
    if name.is_empty() {
        "combined".to_owned()
    } else {
        name
    }
}

pub(super) fn is_reserved(name: &str) -> bool {
    // Windows reserves the device name with any extension too (`nul.txt`): test the part before the first dot
    let stem = name.split('.').next().unwrap_or("").trim_end();
    let n = stem.to_ascii_lowercase();
    if matches!(n.as_str(), "con" | "prn" | "aux" | "nul") {
        return true;
    }
    // com0-9 and lpt0-9
    (n.starts_with("com") || n.starts_with("lpt")) && n.len() == 4 && n.as_bytes()[3].is_ascii_digit()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans() {
        assert_eq!(file_name("report.PDF"), "report");
        assert_eq!(file_name("a/b:c*d?.pdf"), "abcd");
        assert_eq!(file_name("  "), "combined");
        assert_eq!(file_name("nul"), "_nul");
        assert_eq!(file_name("COM3"), "_COM3");
        assert_eq!(file_name("com10"), "com10");
        assert_eq!(file_name("name. . "), "name");
        assert_eq!(file_name("x.pdf.pdf"), "x.pdf");
        assert_eq!(file_name("con.report"), "_con.report");
        assert_eq!(file_name("com1.a.b"), "_com1.a.b");
        assert_eq!(file_name("console.x"), "console.x");
    }
}
