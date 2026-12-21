//! Retyped text keeps the family, weight and slant that the PDF's font name gives (v9.55).

use hayro_syntax::object::{Dict, Name};

use super::{walk, BoxEdit};

/// `ABCDEF+Arial-BoldItalicMT` -> (family of `fontembed`, bold, italic). Family 0 = a name the app does not know.
fn style(base: &str) -> (u8, bool, bool) {
    let name = base.split_once('+').map_or(base, |p| p.1).to_ascii_lowercase();
    let has = |s: &str| name.contains(s);
    let family = if has("arial") || has("helvetica") {
        1
    } else if has("segoe") {
        2
    } else if has("calibri") {
        3
    } else if has("times") {
        4
    } else if has("courier") {
        5
    } else {
        0
    };
    (family, has("bold"), has("italic") || has("oblique"))
}

/// `edits` with the look of the original font on every retyped box whose look the person left on Auto.
pub fn keep_look(content: &[u8], fonts: &Dict<'_>, edits: &[BoxEdit]) -> Vec<BoxEdit> {
    let shows = walk::walk(content).shows;
    let mut out = edits.to_vec();
    for e in out.iter_mut().filter(|e| e.text.is_some() && e.family == 0 && !e.bold && !e.italic) {
        let mut at = 0usize;
        // the first operator that draws a part of the box, as for its colour
        let show = shows.iter().find(|s| {
            let range = at..at + s.runs;
            at = range.end;
            e.calls.iter().any(|c| range.contains(c))
        });
        let base = show
            .and_then(|s| s.font.as_deref())
            .and_then(|f| fonts.get::<Dict<'_>>(f))
            .and_then(|d| d.get::<Name<'_>>(&b"BaseFont"[..]));
        if let Some(base) = base {
            (e.family, e.bold, e.italic) = style(&String::from_utf8_lossy(&base));
        }
    }
    out
}
