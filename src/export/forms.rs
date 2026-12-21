//! The form of the output file (R81): the fields of the source PDFs that have a widget on an output page. A field is
//! written apart from its widgets, so a page used twice gives one field with two widgets. Root names are unique: a name
//! used by two source files gets `+1` on the later one (as qpdf does). Scripts and actions are not carried.

use std::collections::{HashMap, HashSet};

use hayro_syntax::object::{Array, Dict, MaybeRef, Object, ObjectIdentifier, String as SrcString};
use hayro_syntax::Pdf;
use pdf_writer::{Name, Ref, Str};

use super::copier::{Alloc, Copier};
use super::sink::Sink;

/// Deepest field tree followed (a hostile file can make a loop).
const MAX_DEPTH: usize = 32;

/// Entries of a field that are carried.
const FIELD_KEYS: [&[u8]; 14] = [b"FT", b"T", b"TU", b"TM", b"Ff", b"V", b"DV", b"Opt", b"MaxLen", b"TI", b"I", b"DA", b"Q", b"DS"];

type Key = (u32, i32);

struct Node {
    sid: u64,
    src: Key,
    id: Ref,
    parent: Option<Ref>,
    /// Kid objects with the source object each came from (for the source order).
    kids: Vec<(Option<Key>, Ref)>,
    /// A root name changed because another file uses it.
    name: Option<Vec<u8>>,
}

#[derive(Default)]
pub struct Forms {
    nodes: Vec<Node>,
    index: HashMap<(u64, Key), usize>,
    /// Root names taken, with the source that took each.
    names: HashMap<String, u64>,
    /// `DR` fonts of the output: (name in the output, source, name in the source).
    fonts: Vec<(Vec<u8>, u64, Vec<u8>)>,
    /// Font names that had to change, per source.
    renamed: HashMap<u64, Vec<(Vec<u8>, Vec<u8>)>>,
    sources: HashSet<u64>,
    need_appearances: bool,
}

pub fn dict_of(pdf: &Pdf, key: Key) -> Option<Dict<'_>> {
    pdf.xref().get::<Dict<'_>>(ObjectIdentifier::new(key.0, key.1))
}

pub fn ref_of(d: &Dict<'_>, key: &[u8]) -> Option<Key> {
    match d.get_raw::<Object<'_>>(key)? {
        MaybeRef::Ref(r) => Some((r.obj_number, r.gen_number)),
        MaybeRef::NotRef(_) => None,
    }
}

fn acro_form(pdf: &Pdf) -> Option<Dict<'_>> {
    pdf.xref().get::<Dict<'_>>(pdf.xref().root_id())?.get::<Dict<'_>>(b"AcroForm")
}

/// A signature field that was signed (`FT` can sit on a parent).
pub fn signed(pdf: &Pdf, widget: &Dict<'_>) -> bool {
    let mut d = widget.clone();
    let (mut kind, mut value) = (None, false);
    for _ in 0..MAX_DEPTH {
        kind = kind.or_else(|| d.get::<hayro_syntax::object::Name<'_>>(b"FT").map(|n| n.to_vec()));
        value |= d.contains_key(b"V");
        let Some(up) = ref_of(&d, b"Parent").and_then(|k| dict_of(pdf, k)) else { break };
        d = up;
    }
    value && kind.as_deref() == Some(b"Sig".as_slice())
}

impl Forms {
    /// Notes the widget `from` (written as `id`) of source `sid` and returns its field's number in the output.
    pub fn attach(&mut self, sid: u64, pdf: &Pdf, from: Key, widget: &Dict<'_>, id: Ref, alloc: &mut Alloc) -> Option<Ref> {
        self.source(sid, pdf);
        // a widget with a name is its own field; a bare one belongs to its parent
        let field = match ref_of(widget, b"Parent") {
            Some(up) if !widget.contains_key(b"T") => up,
            _ => from,
        };
        let at = self.node(sid, pdf, field, alloc, 0)?;
        self.nodes[at].kids.push((Some(from), id));
        Some(self.nodes[at].id)
    }

    fn node(&mut self, sid: u64, pdf: &Pdf, key: Key, alloc: &mut Alloc, depth: usize) -> Option<usize> {
        if let Some(&at) = self.index.get(&(sid, key)) {
            return Some(at);
        }
        if depth > MAX_DEPTH {
            return None;
        }
        let d = dict_of(pdf, key)?;
        let up = ref_of(&d, b"Parent").and_then(|k| self.node(sid, pdf, k, alloc, depth + 1));
        // a loop of parents can come back to this field
        if let Some(&at) = self.index.get(&(sid, key)) {
            return Some(at);
        }
        let id = alloc.next();
        let mut name = None;
        let parent = match up {
            Some(p) => {
                self.nodes[p].kids.push((Some(key), id));
                Some(self.nodes[p].id)
            }
            None => {
                if let Some(t) = d.get::<SrcString<'_>>(b"T") {
                    name = self.claim(sid, t.as_bytes());
                }
                None
            }
        };
        self.nodes.push(Node { sid, src: key, id, parent, kids: Vec::new(), name });
        self.index.insert((sid, key), self.nodes.len() - 1);
        Some(self.nodes.len() - 1)
    }

    /// Takes the root name `t` for source `sid`: `Some` = the new name when another source has it.
    fn claim(&mut self, sid: u64, t: &[u8]) -> Option<Vec<u8>> {
        let text = decode(t);
        match self.names.get(&text) {
            None => {
                self.names.insert(text, sid);
                None
            }
            // the same file may hold two roots of one name: left as the file has it
            Some(&owner) if owner == sid => None,
            Some(_) => {
                let n = (1..).find(|n| self.names.get(&format!("{text}+{n}")).is_none_or(|&o| o == sid))?;
                self.names.insert(format!("{text}+{n}"), sid);
                Some(suffixed(t, n))
            }
        }
    }

    /// Reads the form settings of a source once: its `DR` fonts and `NeedAppearances`.
    fn source(&mut self, sid: u64, pdf: &Pdf) {
        if !self.sources.insert(sid) {
            return;
        }
        let Some(form) = acro_form(pdf) else { return };
        self.need_appearances |= form.get::<bool>(b"NeedAppearances") == Some(true);
        let Some(fonts) = form.get::<Dict<'_>>(b"DR").and_then(|r| r.get::<Dict<'_>>(b"Font")) else { return };
        for (name, _) in fonts.entries() {
            let old = name.to_vec();
            let mut new = old.clone();
            let mut n = 0;
            while self.fonts.iter().any(|(taken, ..)| *taken == new) {
                n += 1;
                new = suffixed(&old, n);
            }
            if new != old {
                self.renamed.entry(sid).or_default().push((old.clone(), new.clone()));
            }
            self.fonts.push((new, sid, old));
        }
    }

    /// `DA` of source `sid` with the font names that changed.
    pub fn appearance(&self, sid: u64, da: &[u8]) -> Vec<u8> {
        match self.renamed.get(&sid) {
            Some(map) => rename_fonts(da, map),
            None => da.to_vec(),
        }
    }

    /// Writes the fields and the form dictionary; `None` = no fields. Must run BEFORE the copiers' `finish`.
    pub fn write(&self, out: &mut Sink<'_>, alloc: &mut Alloc, copiers: &mut HashMap<u64, Copier<'_>>) -> Option<Ref> {
        if self.nodes.is_empty() {
            return None;
        }
        for node in &self.nodes {
            let Some(copier) = copiers.get_mut(&node.sid) else { continue };
            let pdf = copier.pdf();
            let Some(d) = dict_of(pdf, node.src) else { continue };
            let form = acro_form(pdf);
            let order: Vec<Key> = d.get::<Array<'_>>(b"Kids").map(|a| a.raw_iter().filter_map(|k| match k {
                MaybeRef::Ref(r) => Some((r.obj_number, r.gen_number)),
                MaybeRef::NotRef(_) => None,
            }).collect()).unwrap_or_default();
            let at: HashMap<Key, usize> = order.iter().enumerate().map(|(i, k)| (*k, i)).collect();
            let mut kids = node.kids.clone();
            kids.sort_by_key(|(from, _)| from.and_then(|f| at.get(&f).copied()).unwrap_or(usize::MAX));
            let mut w = out.indirect(node.id).dict();
            if let Some(p) = node.parent {
                w.pair(Name(b"Parent"), p);
            }
            for key in FIELD_KEYS {
                if key == b"T" {
                    if let Some(n) = &node.name {
                        w.pair(Name(key), Str(n));
                        continue;
                    }
                }
                // the settings of the source form go onto its root fields (the output form is shared by all files)
                let own = d.get_raw::<Object<'_>>(key);
                let inherited = || form.as_ref().filter(|_| node.parent.is_none() && (key == b"DA" || key == b"Q"));
                if key == b"DA" {
                    let da = d.get::<SrcString<'_>>(key).or_else(|| inherited().and_then(|f| f.get::<SrcString<'_>>(key)));
                    if let Some(da) = da {
                        w.pair(Name(key), Str(&self.appearance(node.sid, da.as_bytes())));
                    }
                    continue;
                }
                if let Some(v) = own.or_else(|| inherited().and_then(|f| f.get_raw::<Object<'_>>(key))) {
                    copier.value(v, w.insert(Name(key)), alloc, 1);
                }
            }
            w.insert(Name(b"Kids")).array().items(kids.iter().map(|k| k.1));
        }
        let id = alloc.next();
        let mut w = out.indirect(id).dict();
        w.insert(Name(b"Fields")).array().items(self.nodes.iter().filter(|n| n.parent.is_none()).map(|n| n.id));
        if self.need_appearances {
            w.pair(Name(b"NeedAppearances"), true);
        }
        if !self.fonts.is_empty() {
            let mut dr = w.insert(Name(b"DR")).dict();
            let mut group = dr.insert(Name(b"Font")).dict();
            for (new, sid, old) in &self.fonts {
                let Some(copier) = copiers.get_mut(sid) else { continue };
                let fonts = acro_form(copier.pdf()).and_then(|f| f.get::<Dict<'_>>(b"DR")).and_then(|r| r.get::<Dict<'_>>(b"Font"));
                if let Some(v) = fonts.as_ref().and_then(|f| f.get_raw::<Object<'_>>(old.as_slice())) {
                    copier.value(v, group.insert(Name(new)), alloc, 1);
                }
            }
        }
        Some(id)
    }
}

/// A text string as text (UTF-16BE with a mark, else byte per letter).
fn decode(t: &[u8]) -> String {
    match t.strip_prefix(&[0xFE, 0xFF]) {
        Some(rest) => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
        None => t.iter().map(|&b| char::from(b)).collect(),
    }
}

/// `t` with `+n` behind it, in the same encoding.
fn suffixed(t: &[u8], n: u32) -> Vec<u8> {
    let mut out = t.to_vec();
    let wide = t.starts_with(&[0xFE, 0xFF]);
    for b in format!("+{n}").bytes() {
        if wide {
            out.push(0);
        }
        out.push(b);
    }
    out
}

/// The font names (`/Name`) of a `DA` string changed by `map`.
fn rename_fonts(da: &[u8], map: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    let parts: Vec<Vec<u8>> = da
        .split(|b| b.is_ascii_whitespace())
        .filter(|p| !p.is_empty())
        .map(|p| match p.strip_prefix(b"/").and_then(|name| map.iter().find(|(old, _)| old == name)) {
            Some((_, new)) => [b"/".as_slice(), new].concat(),
            None => p.to_vec(),
        })
        .collect();
    parts.join(&b' ')
}

#[cfg(test)]
mod tests {
    use super::{decode, rename_fonts, suffixed};

    #[test]
    fn names_keep_their_encoding() {
        assert_eq!(suffixed(b"name", 1), b"name+1");
        assert_eq!(decode(&suffixed(&[0xFE, 0xFF, 0, b'a'], 2)), "a+2");
    }

    #[test]
    fn only_the_changed_font_is_renamed() {
        let map = vec![(b"F1".to_vec(), b"F1+1".to_vec())];
        assert_eq!(rename_fonts(b"/F1 12 Tf 0 g", &map), b"/F1+1 12 Tf 0 g");
        assert_eq!(rename_fonts(b"/F10 12 Tf", &map), b"/F10 12 Tf");
    }
}
