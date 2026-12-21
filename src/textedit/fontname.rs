//! Retyped text keeps the look of the old: family, weight and slant from the PDF's font name (v9.55), colours (v9.57).

use hayro_syntax::object::{Dict, Name};

use super::apply::{self, Job};
use super::redapply::CallGlyphs;
use super::{tint, walk, BoxEdit};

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

/// Gives every retyped box that had more than one colour its colours back, letter by letter. `jobs` = those of
/// `apply`, one per retyped box in the order of `edits`; `calls` = the finder's glyphs per run. A colour the person
/// chose wins.
pub fn keep_colours(content: &[u8], calls: &[CallGlyphs], edits: &[BoxEdit], jobs: &mut [Job]) {
    let shows = walk::walk(content).shows;
    let retyped = edits.iter().filter(|e| e.keep && e.text.is_some());
    for (e, job) in retyped.zip(jobs).filter(|(e, _)| e.rgb.is_none()) {
        let (mut old, mut colours): (Vec<(char, usize)>, Vec<Vec<u8>>) = (Vec::new(), Vec::new());
        let mut at = 0usize;
        for s in &shows {
            let range = at..at + s.runs;
            at = range.end;
            if !e.calls.iter().any(|c| range.contains(c)) {
                continue;
            }
            let Some(colour) = apply::fill_of(content, s) else { continue };
            let k = colours.iter().position(|c| *c == colour).unwrap_or_else(|| {
                colours.push(colour);
                colours.len() - 1
            });
            // a run drawn twice (fill and stroke) has its letters once
            let letters = calls.get(range.start).into_iter().flat_map(|c| &c.glyphs).flat_map(|g| g.text.chars());
            old.extend(letters.filter(|c| !c.is_whitespace()).map(|c| (c, k)));
        }
        if colours.len() > 1 {
            job.tints = tint::spread(&old, &job.text).into_iter().filter_map(|k| colours.get(k).cloned()).collect();
        }
    }
}
