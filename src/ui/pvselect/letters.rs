//! The letters of the page open in the preview: from the finder or from the OCR lines, and the word / line around one
//! (moved out of `pvselect.rs`).

use crate::export::textlayer::PageText;
use crate::textfind::{CallGlyphs, Found};

/// Letters kept from one page at most (a hostile page).
const MAX_CHARS: usize = 200_000;
/// A gap wider than this share of the letter height is a space between two letters.
const SPACE_GAP: f64 = 0.2;

/// What goes between a letter and the one before it when the text is copied.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Sep {
    None,
    Space,
    Line,
}

/// One letter: its box as fractions of the page as stored (left, top, right, bottom), its text, its separator.
pub(super) struct Ch {
    pub(super) r: [f32; 4],
    pub(super) t: String,
    pub(super) sep: Sep,
}

fn blank(c: &Ch) -> bool {
    c.t.chars().all(char::is_whitespace)
}

/// The word around letter `k`.
pub(super) fn word_range(chs: &[Ch], k: usize) -> (usize, usize) {
    if blank(&chs[k]) {
        return (k, k);
    }
    let mut lo = k;
    while lo > 0 && chs[lo].sep == Sep::None && !blank(&chs[lo - 1]) {
        lo -= 1;
    }
    let mut hi = k;
    while hi + 1 < chs.len() && chs[hi + 1].sep == Sep::None && !blank(&chs[hi + 1]) {
        hi += 1;
    }
    (lo, hi)
}

/// The line around letter `k`.
pub(super) fn line_range(chs: &[Ch], k: usize) -> (usize, usize) {
    let mut lo = k;
    while lo > 0 && chs[lo].sep != Sep::Line {
        lo -= 1;
    }
    let mut hi = k;
    while hi + 1 < chs.len() && chs[hi + 1].sep != Sep::Line {
        hi += 1;
    }
    (lo, hi)
}

/// The invisible runs that are not just a second copy of visible text: a run is one when the centre of its first letter
/// lies in a visible letter of about the same height (a large watermark does not hide the words under it).
fn uncovered<'a>(seen: &[CallGlyphs], hidden: &'a [CallGlyphs]) -> Vec<&'a CallGlyphs> {
    let mid = |r: &[f64; 4]| (r[1] + r[3]) * 0.5;
    let mut rects: Vec<[f64; 4]> = seen.iter().flat_map(|c| &c.glyphs).filter(|g| !g.text.trim().is_empty()).map(|g| g.rect).collect();
    rects.sort_by(|a, b| mid(a).total_cmp(&mid(b)));
    hidden
        .iter()
        .filter(|call| {
            let Some(g) = call.glyphs.iter().find(|g| !g.text.trim().is_empty()) else { return false };
            let (x, y, high) = ((g.rect[0] + g.rect[2]) * 0.5, mid(&g.rect), g.rect[3] - g.rect[1]);
            let from = rects.partition_point(|r| mid(r) < y - high);
            !rects[from..].iter().take_while(|r| mid(r) <= y + high).any(|r| {
                let other = r[3] - r[1];
                x >= r[0] && x <= r[2] && y >= r[1] && y <= r[3] && other <= 2.0 * high && high <= 2.0 * other
            })
        })
        .collect()
}

/// The letters the finder saw, in reading order.
/// `w`, `h` = the page size the glyph boxes are in.
pub(super) fn from_found(found: &Found, w: f32, h: f32) -> Vec<Ch> {
    let (w, h) = (f64::from(w.max(1.0)), f64::from(h.max(1.0)));
    let mut groups: Vec<Vec<&CallGlyphs>> = found.boxes.iter().map(|b| b.calls.iter().filter_map(|c| found.calls.get(*c)).collect()).collect();
    // invisible text (an OCR layer) counts too, also beside visible letters such as a stamp (R105); it goes after the
    // visible boxes that start above it
    let hidden = uncovered(&found.calls, &found.hidden_calls);
    if let Some(top) = hidden.iter().filter_map(|c| c.glyphs.first()).map(|g| g.rect[1]).reduce(f64::min) {
        let at = groups.iter().position(|g| g.first().and_then(|c| c.glyphs.first()).is_some_and(|g| g.rect[1] > top)).unwrap_or(groups.len());
        groups.insert(at, hidden);
    }
    let mut out: Vec<Ch> = Vec::new();
    let mut prev: Option<([f64; 4], bool)> = None;
    for group in groups {
        let mut first = true;
        let mut again: Option<([f64; 4], &str)> = None;
        for call in group {
            let Some(g0) = call.glyphs.first() else { continue };
            // a run drawn twice (fill and stroke) has its letters once
            if again.is_some_and(|(r, t)| r == g0.rect && t == g0.text.as_str()) {
                continue;
            }
            again = Some((g0.rect, g0.text.as_str()));
            for g in &call.glyphs {
                if g.text.is_empty() || out.len() >= MAX_CHARS {
                    continue;
                }
                let ws = g.text.chars().all(char::is_whitespace);
                let sep = match (prev, first) {
                    (None, _) => Sep::None,
                    (Some(_), true) => Sep::Line,
                    (Some((p, pws)), false) => {
                        let ph = (p[3] - p[1]).max(1e-6);
                        if ((g.rect[1] + g.rect[3]) - (p[1] + p[3])).abs() * 0.5 > 0.5 * ph {
                            Sep::Line
                        } else if !ws && !pws && g.rect[0] - p[2] > SPACE_GAP * ph {
                            Sep::Space
                        } else {
                            Sep::None
                        }
                    }
                };
                first = false;
                prev = Some((g.rect, ws));
                out.push(Ch { r: [(g.rect[0] / w) as f32, (g.rect[1] / h) as f32, (g.rect[2] / w) as f32, (g.rect[3] / h) as f32], t: g.text.clone(), sep });
            }
        }
    }
    out
}

/// The width a letter takes in a line, relative (the reader gives no letter boxes).
fn weight(c: char) -> f64 {
    match c {
        ' ' | 'i' | 'l' | 'j' | 't' | 'f' | 'r' | '.' | ',' | ';' | ':' | '!' | '|' | '\'' | '`' | 'I' => 0.55,
        'm' | 'w' | 'M' | 'W' => 1.5,
        c if c.is_uppercase() || c.is_ascii_digit() => 1.1,
        _ => 1.0,
    }
}

/// The point (`x`, `y`) of the page as shown at the turn `turn`, as fractions of the page as stored.
fn unturn(turn: u16, x: f32, y: f32) -> (f32, f32) {
    match turn % 360 {
        90 => (y, 1.0 - x),
        180 => (1.0 - x, 1.0 - y),
        270 => (1.0 - y, x),
        _ => (x, y),
    }
}

/// The OCR lines of a page, read at the turn `turn`, as letters: each line cut by the widths of its letters.
pub(super) fn from_lines(text: Option<&PageText>, turn: u16) -> Vec<Ch> {
    let Some(page) = text else { return Vec::new() };
    let (w, h) = (f64::from(page.px_w.max(1.0)), f64::from(page.px_h.max(1.0)));
    let mut out: Vec<Ch> = Vec::new();
    for l in page.lines.iter().filter(|l| !l.text.trim().is_empty()) {
        let weights: Vec<f64> = l.text.chars().map(weight).collect();
        let total: f64 = weights.iter().sum();
        if total <= 0.0 || out.len() >= MAX_CHARS {
            continue;
        }
        let first = out.is_empty();
        let mut x = f64::from(l.x0);
        for (k, (c, wt)) in l.text.chars().zip(weights).enumerate() {
            let dx = f64::from(l.x1 - l.x0) * wt / total;
            let a = unturn(turn, (x / w) as f32, (f64::from(l.y0) / h) as f32);
            let b = unturn(turn, ((x + dx) / w) as f32, (f64::from(l.y1) / h) as f32);
            let r = [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)];
            out.push(Ch { r, t: c.to_string(), sep: if k == 0 && !first { Sep::Line } else { Sep::None } });
            x += dx;
        }
    }
    out
}
