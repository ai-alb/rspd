//! Comments and drawings of a source page (R81): every annotation that is not a link (`Copier::links` has those) is
//! carried to the output page. On a page that is resized it moves with the page. What cannot be carried is left out and counted.
//! Media annotations (sound, film, 3D) are not carried and are counted. Form widgets go to `forms`; a signed signature
//! stays as a picture (`Stamp`), because a rewritten file cannot keep it valid.

use std::collections::{HashMap, HashSet};

use hayro_syntax::object::{Array, Dict, MaybeRef, Name as SrcName, Object, ObjectIdentifier, Stream};
use hayro_syntax::page::Page;
use pdf_writer::{Name, Ref};

use super::{Copier, MAX_ANNOTS, MAX_QUADS};
use crate::export::forms::{self, Forms};
use crate::export::inspect;
use crate::export::pdf::Left;
use crate::export::place::Place;
use crate::export::sink::Sink;

/// Annotation types that are carried.
const NOTES: [&[u8]; 18] = [
    b"Text", b"FreeText", b"Line", b"Square", b"Circle", b"Polygon", b"PolyLine", b"Highlight", b"Underline", b"Squiggly",
    b"StrikeOut", b"Stamp", b"Caret", b"Ink", b"Popup", b"FileAttachment", b"Watermark", b"Redact",
];

/// Entries of a form widget that are carried. The first `SHARED` are the only ones when the widget's dictionary is
/// also the field: the rest is then written with the field.
const WIDGET: [&[u8]; 12] = [b"Type", b"Subtype", b"Rect", b"F", b"AP", b"AS", b"MK", b"BS", b"Border", b"H", b"OC", b"Contents"];

/// What a signed signature keeps.
const SIGNED: [&[u8]; 6] = [b"Type", b"Rect", b"F", b"AP", b"AS", b"OC"];

/// Entries of an annotation that are lists of points.
const POINTS: [&[u8]; 4] = [b"QuadPoints", b"Vertices", b"L", b"CL"];

/// The appearance streams of one annotation written again: (`N` / `R` / `D`, one stream or one per state).
type Looks = Vec<(Vec<u8>, Look)>;

enum Look {
    One(Ref),
    States(Vec<(Vec<u8>, Ref)>),
}

struct Note<'d> {
    from: Option<(u32, i32)>,
    dict: Dict<'d>,
    popup: bool,
}

impl<'a> Copier<'a> {
    /// Writes the comments and drawings of `page` (output page `page_id`) and returns their object numbers. Each one left
    /// out adds 1 to `left.notes`. Form widgets are written too and noted in `form`. Must run BEFORE the page is written (the page writer holds `out`).
    pub fn notes(&mut self, out: &mut Sink<'_>, alloc: &mut super::Alloc, page: &Page<'_>, page_id: Ref, place: Option<&Place>, form: &mut Forms, left: &mut Left) -> Vec<Ref> {
        let Some(annots) = page.raw().get::<Array<'_>>(b"Annots") else { return Vec::new() };
        let mut notes: Vec<Note<'_>> = Vec::new();
        let mut widgets: Vec<((u32, i32), Dict<'_>)> = Vec::new();
        let mut seen: HashSet<(u32, i32)> = HashSet::new();
        for item in annots.raw_iter().take(MAX_ANNOTS) {
            let (from, dict) = match item {
                MaybeRef::Ref(r) => {
                    let key = (r.obj_number, r.gen_number);
                    if !seen.insert(key) {
                        continue;
                    }
                    let Some(d) = self.pdf.xref().get::<Dict<'_>>(ObjectIdentifier::new(r.obj_number, r.gen_number)) else { continue };
                    (Some(key), d)
                }
                MaybeRef::NotRef(Object::Dict(d)) => (None, d),
                MaybeRef::NotRef(_) => continue,
            };
            let Some(kind) = dict.get::<SrcName<'_>>(b"Subtype") else { continue };
            if &*kind == b"Link" {
                continue;
            }
            if &*kind == b"Widget" {
                let which = if forms::signed(self.pdf, &dict) { inspect::SIGNATURE } else { inspect::FORM };
                if self.removes(which) {
                    continue;
                }
                match from {
                    Some(f) => widgets.push((f, dict)),
                    // a widget that is no object of its own cannot be part of a field
                    None => left.notes += 1,
                }
                continue;
            }
            if !NOTES.iter().any(|n| *n == &*kind) {
                left.notes += 1;
                continue;
            }
            if self.removes(if &*kind == b"FileAttachment" { inspect::ATTACHED } else { inspect::COMMENT }) {
                continue;
            }
            let popup = &*kind == b"Popup";
            notes.push(Note { from, dict, popup });
        }
        // a popup window belongs to its note: without the note it is not carried (and not counted on its own)
        let owners: HashSet<(u32, i32)> = notes.iter().filter(|n| !n.popup).filter_map(|n| n.from).collect();
        notes.retain(|n| !n.popup || target(&n.dict, b"Parent").map_or(!n.dict.contains_key(b"Parent"), |p| owners.contains(&p)));
        // every note has its number first: they point to each other (`Popup`, `Parent`, `IRT`)
        let ids: Vec<Ref> = notes.iter().map(|_| alloc.next()).collect();
        let new: HashMap<(u32, i32), Ref> = notes.iter().zip(&ids).filter_map(|(n, id)| n.from.map(|f| (f, *id))).collect();
        for (note, &id) in notes.iter().zip(&ids) {
            self.note(out, alloc, &note.dict, id, page_id, &new, place);
        }
        let mut ids = ids;
        for (from, dict) in &widgets {
            let id = alloc.next();
            if forms::signed(self.pdf, dict) {
                left.signs += 1;
                self.widget(out, alloc, dict, id, page_id, None, form, place);
            } else {
                match form.attach(self.source_id, self.pdf, *from, dict, id, alloc) {
                    Some(field) => self.widget(out, alloc, dict, id, page_id, Some(field), form, place),
                    None => {
                        left.notes += 1;
                        continue;
                    }
                }
            }
            ids.push(id);
        }
        ids
    }

    /// Writes one widget of the field `field`; `None` = a signed signature, written as a picture of itself.
    #[allow(clippy::too_many_arguments)]
    fn widget(&mut self, out: &mut Sink<'_>, alloc: &mut super::Alloc, d: &Dict<'_>, id: Ref, page_id: Ref, field: Option<Ref>, form: &Forms, place: Option<&Place>) {
        let looks = place.filter(|pl| turned(&pl.m)).and_then(|pl| d.get::<Dict<'_>>(b"AP").map(|ap| self.looks(out, alloc, &ap, &pl.m)));
        let hide = place.is_some_and(|pl| outside(d, pl.bx));
        // quarter turns of the page: a viewer that draws the widget again must turn it too
        let quarter = place.map_or(0, |pl| quarter_turn(&pl.m));
        let mut w = out.indirect(id).dict();
        w.pair(Name(b"P"), page_id);
        match field {
            Some(f) => {
                w.pair(Name(b"Parent"), f);
            }
            None => {
                w.pair(Name(b"Subtype"), Name(b"Stamp"));
            }
        }
        let keys: &[&[u8]] = if field.is_some() { &WIDGET } else { &SIGNED };
        for &k in keys {
            if k == b"F" && hide {
                continue;
            }
            if k == b"AP" {
                if let Some(looks) = &looks {
                    write_looks(w.insert(Name(k)).dict(), looks);
                    continue;
                }
            }
            if let Some(pl) = place.filter(|_| k == b"Rect") {
                if let Some(nums) = super::moved(d, k, pl) {
                    w.insert(Name(k)).array().items(nums);
                }
                continue;
            }
            if k == b"MK" && quarter != 0 {
                let mk = d.get::<Dict<'_>>(b"MK");
                let old = mk.as_ref().and_then(|m| m.get::<i32>(b"R")).unwrap_or(0);
                let mut new = w.insert(Name(k)).dict();
                if let Some(mk) = &mk {
                    for (key, value) in mk.entries() {
                        if &*key != b"R" {
                            self.value(value, new.insert(Name(&key)), alloc, 1);
                        }
                    }
                }
                // `R` counts against the clock, the page turn with it
                new.pair(Name(b"R"), (i64::from(old) - i64::from(quarter)).rem_euclid(360) as i32);
                continue;
            }
            if let Some(value) = d.get_raw::<Object<'_>>(k) {
                self.value(value, w.insert(Name(k)), alloc, 1);
            }
        }
        // a widget under a parent field may have its own text settings
        if field.is_some() && !d.contains_key(b"T") && d.contains_key(b"Parent") {
            if let Some(da) = d.get::<hayro_syntax::object::String<'_>>(b"DA") {
                w.pair(Name(b"DA"), pdf_writer::Str(&form.appearance(self.source_id, da.as_bytes())));
            }
            if let Some(q) = d.get::<i32>(b"Q") {
                w.pair(Name(b"Q"), q);
            }
        }
        if hide {
            w.pair(Name(b"F"), (d.get::<u32>(b"F").unwrap_or(0) | 2) as i32);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn note(&mut self, out: &mut Sink<'_>, alloc: &mut super::Alloc, d: &Dict<'_>, id: Ref, page_id: Ref, new: &HashMap<(u32, i32), Ref>, place: Option<&Place>) {
        // a turned page: the looks are turned too (written before the note itself, which holds `out`)
        let looks = place.filter(|pl| turned(&pl.m)).and_then(|pl| d.get::<Dict<'_>>(b"AP").map(|ap| self.looks(out, alloc, &ap, &pl.m)));
        // a note that lies wholly outside the part of the page that is shown would land in the margin: kept, but hidden
        let hide = place.is_some_and(|pl| outside(d, pl.bx));
        let reply = target(d, b"IRT").is_some_and(|t| new.contains_key(&t));
        let mut w = out.indirect(id).dict();
        for (key, value) in d.entries() {
            let k: &[u8] = &key;
            match k {
                b"P" => {
                    w.pair(Name(b"P"), page_id);
                    continue;
                }
                b"Popup" | b"Parent" | b"IRT" => {
                    if let Some(to) = target(d, k).and_then(|t| new.get(&t)) {
                        w.pair(Name(k), *to);
                    }
                    continue;
                }
                b"RT" if !reply => continue,
                b"StructParent" | b"A" | b"AA" | b"PA" | b"Dest" => continue,
                b"F" if hide => continue,
                _ => {}
            }
            if let Some(looks) = looks.as_ref().filter(|_| k == b"AP") {
                write_looks(w.insert(Name(b"AP")).dict(), looks);
                continue;
            }
            if let Some(pl) = place {
                if k == b"Rect" || POINTS.contains(&k) {
                    if let Some(nums) = super::moved(d, k, pl) {
                        w.insert(Name(k)).array().items(nums);
                    }
                    continue;
                }
                if k == b"InkList" {
                    if let Some(strokes) = d.get::<Array<'_>>(b"InkList") {
                        let mut list = w.insert(Name(k)).array();
                        for stroke in strokes.iter::<Array<'_>>().take(MAX_QUADS) {
                            let v: Vec<f64> = stroke.iter::<f64>().take(MAX_QUADS * 8).collect();
                            list.push().array().items(v.chunks_exact(2).flat_map(|p| {
                                let (x, y) = pl.point(p[0], p[1]);
                                [x as f32, y as f32]
                            }));
                        }
                    }
                    continue;
                }
                if k == b"RD" {
                    let v: Vec<f64> = d.get::<Array<'_>>(b"RD").map(|a| a.iter::<f64>().take(5).collect()).unwrap_or_default();
                    if let [l, t, r, b] = v[..] {
                        w.insert(Name(k)).array().items(insets([l, t, r, b], &pl.m));
                    }
                    continue;
                }
            }
            self.value(value, w.insert(Name(k)), alloc, 1);
        }
        if hide {
            // 2 = Hidden
            w.pair(Name(b"F"), (d.get::<u32>(b"F").unwrap_or(0) | 2) as i32);
        }
    }

    /// The appearance streams of `ap` written again with the page's turn `m` behind their own `Matrix`: a viewer fits the
    /// box round the matrix result into the note's `Rect`, so the look turns with the page.
    fn looks(&mut self, out: &mut Sink<'_>, alloc: &mut super::Alloc, ap: &Dict<'_>, m: &[f64; 6]) -> Looks {
        let mut all = Vec::new();
        for key in [&b"N"[..], b"R", b"D"] {
            let Some(value) = ap.get_raw::<Object<'_>>(key) else { continue };
            let object = match value {
                MaybeRef::Ref(r) => self.pdf.xref().get::<Object<'_>>(ObjectIdentifier::new(r.obj_number, r.gen_number)),
                MaybeRef::NotRef(o) => Some(o),
            };
            match object {
                Some(Object::Stream(s)) => all.push((key.to_vec(), Look::One(self.look(out, alloc, &s, m)))),
                Some(Object::Dict(states)) => {
                    let mut made = Vec::new();
                    for (state, _) in states.entries() {
                        if let Some(s) = states.get::<Stream<'_>>(&*state) {
                            made.push((state.to_vec(), self.look(out, alloc, &s, m)));
                        }
                    }
                    all.push((key.to_vec(), Look::States(made)));
                }
                _ => {}
            }
        }
        all
    }

    fn look(&mut self, out: &mut Sink<'_>, alloc: &mut super::Alloc, s: &Stream<'_>, m: &[f64; 6]) -> Ref {
        let id = alloc.next();
        let data = s.raw_data();
        let own: Vec<f64> = s.dict().get::<Array<'_>>(b"Matrix").map(|a| a.iter::<f64>().take(7).collect()).unwrap_or_default();
        let own: [f64; 6] = own.try_into().unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        let mut w = out.stream(id, &data);
        for (key, value) in s.dict().entries() {
            let k: &[u8] = &key;
            if k == b"Length" || k == b"Parent" || k == b"Matrix" {
                continue;
            }
            self.value(value, w.insert(Name(k)), alloc, 1);
        }
        w.insert(Name(b"Matrix")).array().items(behind(own, m).map(|n| n as f32));
        id
    }
}

/// The `AP` dictionary of looks that were written again.
fn write_looks(mut ap: pdf_writer::Dict<'_>, looks: &Looks) {
    for (name, look) in looks {
        match look {
            Look::One(r) => {
                ap.pair(Name(name), *r);
            }
            Look::States(states) => {
                let mut s = ap.insert(Name(name)).dict();
                for (state, r) in states {
                    s.pair(Name(state), *r);
                }
            }
        }
    }
}

/// The clockwise turn of the page matrix to the nearest quarter (0, 90, 180, 270).
fn quarter_turn(m: &[f64; 6]) -> i32 {
    (((-m[1]).atan2(m[0]).to_degrees() / 90.0).round() as i32 * 90).rem_euclid(360)
}

/// The object `key` of `d` points to.
fn target(d: &Dict<'_>, key: &[u8]) -> Option<(u32, i32)> {
    match d.get_raw::<Object<'_>>(key)? {
        MaybeRef::Ref(r) => Some((r.obj_number, r.gen_number)),
        MaybeRef::NotRef(_) => None,
    }
}

/// Does the page matrix turn or mirror (more than move and scale)?
fn turned(m: &[f64; 6]) -> bool {
    m[1].abs() > 1e-9 || m[2].abs() > 1e-9 || m[0] < 0.0 || m[3] < 0.0
}

/// `own` followed by the turn and scale of `page` (PDF row vectors; the move does not matter, the `Rect` places it).
fn behind(own: [f64; 6], page: &[f64; 6]) -> [f64; 6] {
    let [a, b, c, d, e, f] = own;
    let [p, q, r, s, ..] = *page;
    [a * p + b * r, a * q + b * s, c * p + d * r, c * q + d * s, e * p + f * r, e * q + f * s]
}

/// `RD` (left, top, right, bottom insets) after the page matrix: each inset goes to the side its edge now faces.
fn insets(rd: [f64; 4], m: &[f64; 6]) -> [f32; 4] {
    let k = m[0].hypot(m[1]);
    let mut new = [0.0_f32; 4];
    // outward direction of left, top, right, bottom (y up)
    for (v, (x, y)) in rd.into_iter().zip([(-1.0, 0.0), (0.0, 1.0), (1.0, 0.0), (0.0, -1.0)]) {
        let (nx, ny) = (m[0] * x + m[2] * y, m[1] * x + m[3] * y);
        let side = if nx.abs() >= ny.abs() { if nx < 0.0 { 0 } else { 2 } } else if ny > 0.0 { 1 } else { 3 };
        new[side] = (v * k) as f32;
    }
    new
}

/// Does the `Rect` of `d` miss the box `bx` (x, y, width, height) altogether?
fn outside(d: &Dict<'_>, bx: [f64; 4]) -> bool {
    let v: Vec<f64> = d.get::<Array<'_>>(b"Rect").map(|a| a.iter::<f64>().take(5).collect()).unwrap_or_default();
    let [x0, y0, x1, y1] = v[..] else { return false };
    let [x, y, w, h] = bx;
    x0.max(x1) <= x || x0.min(x1) >= x + w || y0.max(y1) <= y || y0.min(y1) >= y + h
}

#[cfg(test)]
mod tests {
    use super::{behind, insets};

    #[test]
    fn quarter_turn_goes_behind_the_own_matrix() {
        // own matrix moves by (10, 0); the page turns 90 clockwise: x goes down
        let m = behind([1.0, 0.0, 0.0, 1.0, 10.0, 0.0], &[0.0, -1.0, 1.0, 0.0, 0.0, 0.0]);
        assert_eq!(m, [0.0, -1.0, 1.0, 0.0, 0.0, -10.0]);
    }

    #[test]
    fn insets_follow_their_edges() {
        // left, top, right, bottom = 1, 2, 3, 4; turned 90 clockwise the left edge is on top
        assert_eq!(insets([1.0, 2.0, 3.0, 4.0], &[0.0, -1.0, 1.0, 0.0, 0.0, 0.0]), [4.0, 1.0, 2.0, 3.0]);
    }
}
