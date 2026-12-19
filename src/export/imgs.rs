//! Rules of the image export that need no PDF and no picture: formats, sizes, file names (html 1459-1575).

/// What the pages are saved as.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Png,
    Jpeg,
    /// Lossy WebP (libwebp).
    Webp,
    /// Pictures as they are; a PDF page that is one plain JPEG gives that JPEG, other pages are rendered as JPEG.
    Originals,
}

impl Format {
    /// Extension of a rendered page.
    pub fn ext(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Webp => "webp",
            Self::Jpeg | Self::Originals => "jpg",
        }
    }
}

/// How sharp the pages are rendered (html `dpi`, 1459-1575).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Dpi {
    /// The sharpest picture on the page keeps its own pixel size.
    Full,
    /// The long side is about `AUTO_PX` pixels.
    Auto,
    At(u32),
}

/// Long side of an `Auto` page in pixels.
pub const AUTO_PX: f64 = 2000.0;
const A4_LONG_IN: f64 = 11.7;
/// Largest side and pixel count of a rendered page. The html has 16000 px and 80 MP (browser limits); here the
/// limit is memory (RGBA of 120 MP = 480 MB), decided 2026-12-19 (lean).
pub const MAX_SIDE: f64 = 16000.0;
pub const MAX_PIXELS: f64 = 120e6;
/// What `Full size` uses for a page without a picture (html 150 / 72).
const FULL_FALLBACK: f64 = 150.0 / 72.0;

impl Dpi {
    /// Longest side in pixels of a picture page (html `longSideCap`).
    pub fn long_side_cap(self) -> f64 {
        match self {
            Self::Full => f64::INFINITY,
            Self::Auto => AUTO_PX,
            Self::At(d) => (A4_LONG_IN * f64::from(d)).round(),
        }
    }
}

/// Scale kept inside the size limits (html `fitScale`).
pub fn fit_scale(scale: f64, w: f64, h: f64) -> f64 {
    scale.min((MAX_PIXELS / (w * h)).sqrt()).min(MAX_SIDE / w.max(h))
}

/// Pixels per point for a page of `w` x `h` points (turn applied). `native` = pixels per point of the sharpest
/// picture on the page, for `Full`.
pub fn pdf_scale(dpi: Dpi, w: f64, h: f64, native: Option<f64>) -> f64 {
    let sc = match dpi {
        Dpi::Auto => AUTO_PX / w.max(h),
        Dpi::Full => native.filter(|n| *n > 0.0 && n.is_finite()).unwrap_or(FULL_FALLBACK),
        Dpi::At(d) => f64::from(d) / 72.0,
    };
    fit_scale(sc, w, h)
}

/// Factor for a picture page `w` x `h` pixels (turn applied): shrunk to the limit, never enlarged.
pub fn pic_scale(dpi: Dpi, w: f64, h: f64) -> f64 {
    fit_scale(1.0, w, h).min(dpi.long_side_cap() / w.max(h)).min(1.0)
}

/// A picture file in the wanted format, not turned and not above the size limit is saved as it is.
pub fn pic_as_is(dpi: Dpi, w: u32, h: u32) -> bool {
    f64::from(w.max(h)) <= dpi.long_side_cap()
}

/// File name of page `i` of `n` from the name pattern (html `imgName`). Tokens `{name} {n} {page} {src}`, one pass,
/// so text inside a value is never replaced again. `src` = source file name without extension.
pub fn image_name(pattern: &str, base: &str, i: usize, n: usize, src: &str, page_no: usize, ext: &str) -> String {
    const DEFAULT: &str = "{name}-{n}";
    let pat = match pattern.trim() {
        "" => DEFAULT,
        p => p,
    };
    if n == 1 && pat == DEFAULT {
        return format!("{base}.{ext}");
    }
    let width = n.to_string().len();
    let number = format!("{:0width$}", i + 1);
    let page = page_no.to_string();
    let src = if src.is_empty() { "page" } else { src };
    let mut out = String::new();
    let mut rest = pat;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let token = [("{name}", base), ("{n}", number.as_str()), ("{page}", page.as_str()), ("{src}", src)].into_iter().find(|(t, _)| rest.starts_with(t));
        match token {
            Some((t, value)) => {
                out.push_str(value);
                rest = &rest[t.len()..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    let kept: String = out.chars().filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && (*c as u32) >= 0x20).collect();
    let mut stem = kept.trim().trim_end_matches(['.', ' ']).to_owned();
    if stem.is_empty() {
        stem = format!("{base}-{}", i + 1);
    }
    if super::names::is_reserved(&stem) {
        stem.insert(0, '_');
    }
    format!("{stem}.{ext}")
}

/// Makes the names unique, ignoring case (html `uniqNames`): a repeat gets `-2`, `-3` ... before the extension.
/// Returns how many names changed.
pub fn unique(names: &mut [String]) -> usize {
    let mut seen = std::collections::HashSet::new();
    // last suffix given to a repeated name: the next repeat goes on from there (R25: no O(N^2) probing)
    let mut last: std::collections::HashMap<String, u32> = std::collections::HashMap::new();
    let mut changed = 0;
    for name in names.iter_mut() {
        if seen.contains(&name.to_lowercase()) {
            let key = name.to_lowercase();
            let (stem, ext) = match name.rfind('.') {
                Some(at) if at > 0 => (name[..at].to_owned(), name[at..].to_owned()),
                _ => (name.clone(), String::new()),
            };
            let mut c = last.get(&key).copied().unwrap_or(1);
            loop {
                c += 1;
                let next = format!("{stem}-{c}{ext}");
                if !seen.contains(&next.to_lowercase()) {
                    *name = next;
                    break;
                }
            }
            last.insert(key, c);
            changed += 1;
        }
        seen.insert(name.to_lowercase());
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(image_name("", "scan", 0, 1, "a", 1, "png"), "scan.png");
        assert_eq!(image_name("", "scan", 0, 12, "a", 1, "png"), "scan-01.png");
        assert_eq!(image_name("", "scan", 11, 12, "a", 1, "jpg"), "scan-12.jpg");
        assert_eq!(image_name("{src}_p{page}", "scan", 0, 3, "doc", 7, "png"), "doc_p7.png");
        assert_eq!(image_name("{src}", "scan", 0, 3, "", 7, "png"), "page.png");
        assert_eq!(image_name("a/b:{n}", "scan", 0, 3, "x", 1, "png"), "ab1.png");
        assert_eq!(image_name("???", "scan", 1, 3, "x", 1, "png"), "scan-2.png");
        assert_eq!(image_name("{x}{n}", "scan", 0, 3, "x", 1, "png"), "{x}1.png");
        assert_eq!(image_name("{name}", "{n}", 0, 3, "x", 1, "png"), "{n}.png");
        assert_eq!(image_name("con", "scan", 0, 3, "x", 1, "png"), "_con.png");
        assert_eq!(image_name("x. ", "scan", 0, 3, "x", 1, "png"), "x.png");
    }

    #[test]
    fn uniq() {
        let mut v = vec!["a.png".to_owned(), "A.png".to_owned(), "a-2.png".to_owned(), "b".to_owned(), "b".to_owned()];
        assert_eq!(unique(&mut v), 3);
        assert_eq!(v, ["a.png", "A-2.png", "a-2-2.png", "b", "b-2"]);
    }

    #[test]
    fn scales() {
        assert!((pdf_scale(Dpi::At(144), 595.0, 842.0, None) - 2.0).abs() < 1e-9);
        assert!((pdf_scale(Dpi::Auto, 500.0, 1000.0, None) - 2.0).abs() < 1e-9);
        assert!((pdf_scale(Dpi::Full, 595.0, 842.0, Some(4.0)) - 4.0).abs() < 1e-9);
        assert!((pdf_scale(Dpi::Full, 595.0, 842.0, None) - 150.0 / 72.0).abs() < 1e-9);
        // 100000 pt page at 300 dpi: held at the side limit
        assert!(pdf_scale(Dpi::At(300), 100000.0, 100.0, None) * 100000.0 <= MAX_SIDE + 1e-6);
        assert!((pic_scale(Dpi::Auto, 4000.0, 3000.0) - 0.5).abs() < 1e-9);
        assert!((pic_scale(Dpi::Full, 4000.0, 3000.0) - 1.0).abs() < 1e-9);
        assert!(pic_scale(Dpi::At(300), 100.0, 100.0) <= 1.0);
        assert!(pic_as_is(Dpi::Full, 20000, 10));
        assert!(!pic_as_is(Dpi::Auto, 4000, 3000));
    }

    #[test]
    fn exts() {
        assert_eq!(Format::Webp.ext(), "webp");
        assert_eq!(Format::Originals.ext(), "jpg");
    }
}
