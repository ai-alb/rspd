//! Retyped text keeps the look of the old: the installed font of the PDF's font name (v9.55, any font v9.61), colours (v9.57).

use hayro_syntax::object::{Dict, Name};

use super::apply::{self, Job};
use super::redapply::CallGlyphs;
use super::{catalog, embedded, tint, walk, BoxEdit, TextBox};

/// `BaseFont` of the first operator that draws a part of the box with `calls`.
fn base_of(shows: &[walk::Show], fonts: &Dict<'_>, calls: &[usize]) -> Option<String> {
    let mut at = 0usize;
    let show = shows.iter().find(|s| {
        let range = at..at + s.runs;
        at = range.end;
        calls.iter().any(|c| range.contains(c))
    })?;
    let base = show.font.as_deref().and_then(|f| fonts.get::<Dict<'_>>(f))?.get::<Name<'_>>(&b"BaseFont"[..])?;
    let base = String::from_utf8_lossy(&base);
    Some(base.split_once('+').map_or(&*base, |p| p.1).to_owned())
}

/// Gives every box the font name the PDF has for it and its colour, for the words field (v9.61).
pub fn label(content: &[u8], fonts: &Dict<'_>, boxes: &mut [TextBox]) {
    let shows = walk::walk(content).shows;
    for b in boxes {
        b.font = base_of(&shows, fonts, &b.calls).unwrap_or_default();
        let mut at = 0usize;
        let show = shows.iter().find(|s| {
            let range = at..at + s.runs;
            at = range.end;
            b.calls.iter().any(|c| range.contains(c))
        });
        b.emb = show.and_then(|s| s.font.as_deref()).and_then(|f| fonts.get::<Dict<'_>>(f)).map_or(0, |f| embedded::register(&f));
        b.rgb = show.and_then(|s| apply::fill_of(content, s)).and_then(|c| tint::rgb(&c));
    }
}

/// `edits` with the installed font of the PDF's name on every retyped box left on family 0. Not installed = stays 0
/// (the panel says so). Bold and italic are those of the edit: the words field starts them from the PDF's name.
pub fn keep_look(content: &[u8], fonts: &Dict<'_>, edits: &[BoxEdit]) -> Vec<BoxEdit> {
    let shows = walk::walk(content).shows;
    let mut out = edits.to_vec();
    for e in out.iter_mut().filter(|e| e.text.is_some() && e.family == 0) {
        if let Some(m) = base_of(&shows, fonts, &e.calls).and_then(|b| catalog::get().matching(&b)) {
            e.family = m.family;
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
        let (old, colours) = letters(content, &shows, calls, &e.calls);
        if colours.len() > 1 {
            job.tints = tint::spread(&old, &job.text).into_iter().filter_map(|k| colours.get(k).cloned()).collect();
        }
    }
}

/// The letters of the runs `picked` (no white space), each with an index into the fill colours returned beside them.
fn letters(content: &[u8], shows: &[walk::Show], calls: &[CallGlyphs], picked: &[usize]) -> (Vec<(char, usize)>, Vec<Vec<u8>>) {
    let (mut old, mut colours): (Vec<(char, usize)>, Vec<Vec<u8>>) = (Vec::new(), Vec::new());
    let mut at = 0usize;
    for s in shows {
        let range = at..at + s.runs;
        at = range.end;
        if !picked.iter().any(|c| range.contains(c)) {
            continue;
        }
        let Some(colour) = apply::fill_of(content, s) else { continue };
        let k = colours.iter().position(|c| *c == colour).unwrap_or_else(|| {
            colours.push(colour);
            colours.len() - 1
        });
        // a run drawn twice (fill and stroke) has its letters once
        let glyphs = calls.get(range.start).into_iter().flat_map(|c| &c.glyphs).flat_map(|g| g.text.chars());
        old.extend(glyphs.filter(|c| !c.is_whitespace()).map(|c| (c, k)));
    }
    (old, colours)
}

/// Gives every box of several colours its letters' colours, for the words field (v9.65).
pub fn label_colours(content: &[u8], calls: &[CallGlyphs], boxes: &mut [TextBox]) {
    let shows = walk::walk(content).shows;
    for b in boxes {
        let (old, colours) = letters(content, &shows, calls, &b.calls);
        let shown: Vec<[u8; 3]> = colours.iter().filter_map(|c| tint::rgb(c)).collect();
        // a colour the screen cannot tell (a pattern) leaves the box in one colour
        if colours.len() > 1 && shown.len() == colours.len() {
            (b.tints, b.colours) = (old, shown);
        }
    }
}
