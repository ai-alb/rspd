//! Split rules (html `splitWith`, 1618-1643): every N pages, one PDF per source file, or page ranges.
//! Pure: works on page positions, so it is tested without the window.

use std::ops::Range;

/// What the person typed, understood.
#[derive(Debug, PartialEq, Eq)]
pub enum How {
    /// A new PDF every N pages.
    Every(usize),
    /// One PDF per source file.
    PerFile,
    /// One PDF per range; positions 0 based, end excluded.
    Ranges(Vec<Range<usize>>),
}

/// One output PDF: pages `at` of the list, and for `PerFile` the source it comes from (`None` = only blank pages so far).
#[derive(Debug, PartialEq, Eq)]
pub struct Group {
    pub at: Range<usize>,
    pub source: Option<u64>,
}

/// The text of the Split window. `Err` is the sentence to show (html texts).
pub fn parse(text: &str, total: usize) -> Result<How, String> {
    let a = text.trim().to_lowercase();
    if a == "file" {
        return Ok(How::PerFile);
    }
    if a.contains(['-', ',']) {
        let bad = || format!("Page ranges must look like 1-3, 5, 8-10 (pages 1 to {total}).");
        let mut ranges = Vec::new();
        for part in a.split(',') {
            let part = part.trim();
            let (x, y) = match part.split_once('-') {
                Some((x, y)) => (x.trim(), y.trim()),
                None => (part, part),
            };
            let num = |s: &str| (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<usize>().ok()).flatten();
            let (Some(x), Some(y)) = (num(x), num(y)) else { return Err(bad()) };
            if x < 1 || y < x || y > total {
                return Err(bad());
            }
            ranges.push(x - 1..y);
        }
        return Ok(How::Ranges(ranges));
    }
    // html parseInt: leading digits count, the rest is ignored
    let digits: String = a.chars().take_while(char::is_ascii_digit).collect();
    match digits.parse::<usize>() {
        Ok(n) if n >= 1 => Ok(How::Every(n)),
        _ => Err("Enter a number of 1 or more, or \"file\".".into()),
    }
}

/// The groups for a list of `sources` (id of the file of each page, `None` for a blank page).
pub fn groups(how: &How, sources: &[Option<u64>]) -> Vec<Group> {
    let total = sources.len();
    match how {
        How::Every(n) => (0..total).step_by(*n).map(|i| Group { at: i..(i + n).min(total), source: None }).collect(),
        How::Ranges(r) => r.iter().map(|at| Group { at: at.clone(), source: None }).collect(),
        How::PerFile => {
            // a blank page has no file: it stays with the pages around it
            let mut out: Vec<Group> = Vec::new();
            for (i, src) in sources.iter().enumerate() {
                match out.last_mut() {
                    Some(g) if src.is_none() || g.source.is_none() || g.source == *src => {
                        if g.source.is_none() {
                            g.source = *src;
                        }
                        g.at.end = i + 1;
                    }
                    _ => out.push(Group { at: i..i + 1, source: *src }),
                }
            }
            out
        }
    }
}

/// File name of part `k` (0 based) of `count`: `base-001[-src].pdf` (html `splitWith`). `src` = name of the source file, `per_file` only.
pub fn part_name(base: &str, k: usize, count: usize, src: Option<&str>) -> String {
    let width = count.to_string().len();
    let tail = src
        .map(|s| {
            let stem = s.rfind('.').map_or(s, |i| &s[..i]);
            let clean: String = stem.chars().filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && (*c as u32) >= 0x20).collect();
            format!("-{clean}")
        })
        .unwrap_or_default();
    format!("{base}-{:0width$}{tail}.pdf", k + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        assert_eq!(parse("10", 25), Ok(How::Every(10)));
        assert_eq!(parse(" 3abc ", 25), Ok(How::Every(3)));
        assert!(parse("0", 25).is_err() && parse("", 25).is_err() && parse("x", 25).is_err());
        assert_eq!(parse("FILE", 5), Ok(How::PerFile));
        assert_eq!(parse("1-3, 5 ,8-10", 10), Ok(How::Ranges(vec![0..3, 4..5, 7..10])));
        assert!(parse("1-11", 10).is_err() && parse("3-2", 10).is_err() && parse("1,,2", 10).is_err() && parse("-5", 10).is_err() && parse("0-2", 10).is_err());
    }

    #[test]
    fn splits() {
        let none = vec![None; 5];
        let g = groups(&How::Every(2), &none);
        assert_eq!(g.iter().map(|g| g.at.clone()).collect::<Vec<_>>(), vec![0..2, 2..4, 4..5]);
        // files: a a (blank) b b, blank first, blank last
        let s = [None, Some(1), Some(1), None, Some(2), Some(2), None];
        let g = groups(&How::PerFile, &s);
        assert_eq!(g, vec![Group { at: 0..4, source: Some(1) }, Group { at: 4..7, source: Some(2) }]);
        // a file coming back is a new group (html compares with the last group only)
        let g = groups(&How::PerFile, &[Some(1), Some(2), Some(1)]);
        assert_eq!(g.len(), 3);
    }

    #[test]
    fn names() {
        assert_eq!(part_name("doc", 0, 12, None), "doc-01.pdf");
        assert_eq!(part_name("doc", 11, 12, Some("a:b.scan.pdf")), "doc-12-ab.scan.pdf");
        assert_eq!(part_name("doc", 0, 3, Some("x")), "doc-1-x.pdf");
    }
}
