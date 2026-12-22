//! Layers (optional content). Without the catalog's `OCProperties` a viewer ignores the layer marks and shows
//! everything, also what was switched off (ISO 32000 8.11.4.2). Written for the layers the copied pages use, from each
//! file's default view. Layer names, order and print settings are kept.

use std::collections::{HashMap, HashSet};

use hayro_syntax::object::{Array, Dict, MaybeRef, Name as SrcName, Object, ObjectIdentifier};
use hayro_syntax::Pdf;
use pdf_writer::{Name, Ref, Str};

use super::super::sink::Sink;
use super::{Alloc, Copier};

/// Entries of one layer list looked at, nesting of the order tree and entries of all order trees (a hostile file can
/// point an array at itself).
const MAX_LAYERS: usize = 10_000;
const MAX_NEST: usize = 16;
const MAX_ORDER: usize = 100_000;

type Key = (u32, i32);

/// The layers of one source that are in the output.
struct Used<'a> {
    pdf: &'a Pdf,
    /// Source layer -> object in the output.
    map: HashMap<Key, Ref>,
    /// In the source's order, so the same list gives the same file.
    all: Vec<Key>,
    off: HashSet<Key>,
    config: Option<Dict<'a>>,
}

fn keys(a: Option<Array<'_>>) -> Vec<Key> {
    a.map_or_else(Vec::new, |a| {
        a.raw_iter()
            .take(MAX_LAYERS)
            .filter_map(|item| match item {
                MaybeRef::Ref(r) => Some((r.obj_number, r.gen_number)),
                MaybeRef::NotRef(_) => None,
            })
            .collect()
    })
}

impl Used<'_> {
    /// The layers of `a` that are in the output.
    fn mapped(&self, a: Option<Array<'_>>) -> Vec<Ref> {
        keys(a).iter().filter_map(|k| self.map.get(k).copied()).collect()
    }

    /// Whether an `Order` group has a layer that is in the output, at any depth.
    fn holds(&self, a: &Array<'_>, depth: usize, budget: &mut usize) -> bool {
        for item in a.raw_iter() {
            if *budget == 0 {
                return false;
            }
            *budget -= 1;
            let nested = match item {
                MaybeRef::Ref(r) => {
                    if self.map.contains_key(&(r.obj_number, r.gen_number)) {
                        return true;
                    }
                    self.pdf.xref().get::<Array<'_>>(ObjectIdentifier::new(r.obj_number, r.gen_number))
                }
                MaybeRef::NotRef(Object::Array(a)) => Some(a),
                MaybeRef::NotRef(_) => None,
            };
            if let Some(n) = nested {
                if depth < MAX_NEST && self.holds(&n, depth + 1, budget) {
                    return true;
                }
            }
        }
        false
    }

    /// Adds the entries of an `Order` array: layers, labels and nested groups. A group with no layer in the
    /// output is left out.
    fn order(&self, a: &Array<'_>, out: &mut pdf_writer::Array<'_>, depth: usize, budget: &mut usize) {
        for item in a.raw_iter() {
            if *budget == 0 {
                return;
            }
            *budget -= 1;
            let nested = match item {
                MaybeRef::Ref(r) => {
                    if let Some(&to) = self.map.get(&(r.obj_number, r.gen_number)) {
                        out.item(to);
                        continue;
                    }
                    self.pdf.xref().get::<Array<'_>>(ObjectIdentifier::new(r.obj_number, r.gen_number))
                }
                MaybeRef::NotRef(Object::String(s)) => {
                    out.item(Str(s.as_bytes()));
                    continue;
                }
                MaybeRef::NotRef(Object::Array(a)) => Some(a),
                MaybeRef::NotRef(_) => None,
            };
            if let Some(n) = nested {
                if depth < MAX_NEST && self.holds(&n, depth + 1, budget) {
                    self.order(&n, &mut out.push().array(), depth + 1, budget);
                }
            }
        }
    }
}

impl<'a> Copier<'a> {
    /// `None` = no layer of this file is in the output. Call after `finish`, which reaches the last of them.
    fn layers(&self) -> Option<Used<'a>> {
        let cat = self.pdf.xref().get::<Dict<'a>>(self.pdf.xref().root_id())?;
        let props = cat.get::<Dict<'a>>(b"OCProperties")?;
        let mut all = keys(props.get::<Array<'a>>(b"OCGs"));
        let map: HashMap<Key, Ref> = all.iter().filter_map(|k| self.map.get(k).map(|&to| (*k, to))).collect();
        if map.is_empty() {
            return None;
        }
        let mut seen = HashSet::new();
        all.retain(|k| map.contains_key(k) && seen.insert(*k));
        let config = props.get::<Dict<'a>>(b"D");
        // the state as the preview draws it: the base state, then `ON`, then `OFF`
        let mut off = HashSet::new();
        if let Some(c) = &config {
            if c.get::<SrcName<'_>>(b"BaseState").is_some_and(|n| &*n == b"OFF") {
                off.extend(all.iter().copied());
            }
            for k in keys(c.get::<Array<'_>>(b"ON")) {
                off.remove(&k);
            }
            off.extend(keys(c.get::<Array<'_>>(b"OFF")));
        }
        Some(Used { pdf: self.pdf, map, all, off, config })
    }
}

/// Writes the layer settings of all sources and returns the object for the catalog; `None` = no layers.
pub fn write(out: &mut Sink<'_>, alloc: &mut Alloc, copiers: &HashMap<u64, Copier<'_>>, order: &[u64]) -> Option<Ref> {
    let used: Vec<Used<'_>> = order.iter().filter_map(|s| copiers.get(s)).filter_map(Copier::layers).collect();
    if used.is_empty() {
        return None;
    }
    let id = alloc.next();
    let mut props = out.indirect(id).dict();
    props.insert(Name(b"OCGs")).array().items(used.iter().flat_map(|u| u.all.iter().filter_map(|k| u.map.get(k).copied())));
    let mut d = props.insert(Name(b"D")).dict();
    d.insert(Name(b"OFF")).array().items(used.iter().flat_map(|u| u.all.iter().filter(|k| u.off.contains(*k)).filter_map(|k| u.map.get(k).copied())));
    {
        // the layer list of the viewer
        let mut list = d.insert(Name(b"Order")).array();
        let mut budget = MAX_ORDER;
        for u in &used {
            if let Some(a) = u.config.as_ref().and_then(|c| c.get::<Array<'_>>(b"Order")) {
                u.order(&a, &mut list, 0, &mut budget);
            }
        }
    }
    d.insert(Name(b"Locked")).array().items(used.iter().flat_map(|u| u.mapped(u.config.as_ref().and_then(|c| c.get::<Array<'_>>(b"Locked")))));
    {
        // groups of which only one layer may be on
        let mut groups = d.insert(Name(b"RBGroups")).array();
        for u in &used {
            let Some(a) = u.config.as_ref().and_then(|c| c.get::<Array<'_>>(b"RBGroups")) else { continue };
            for group in a.iter::<Array<'_>>().take(MAX_LAYERS) {
                let refs = u.mapped(Some(group));
                if !refs.is_empty() {
                    groups.push().array().items(refs);
                }
            }
        }
    }
    {
        // layers that switch by themselves for printing or export
        let mut auto = d.insert(Name(b"AS")).array();
        for u in &used {
            let Some(a) = u.config.as_ref().and_then(|c| c.get::<Array<'_>>(b"AS")) else { continue };
            for rule in a.iter::<Dict<'_>>().take(MAX_LAYERS) {
                let refs = u.mapped(rule.get::<Array<'_>>(b"OCGs"));
                let (Some(event), false) = (rule.get::<SrcName<'_>>(b"Event"), refs.is_empty()) else { continue };
                let mut w = auto.push().dict();
                w.pair(Name(b"Event"), Name(&event));
                w.insert(Name(b"OCGs")).array().items(refs);
                if let Some(cats) = rule.get::<Array<'_>>(b"Category") {
                    w.insert(Name(b"Category")).array().items(cats.iter::<SrcName<'_>>().take(16).map(|n| n.to_vec()).collect::<Vec<_>>().iter().map(|n| Name(n)));
                }
            }
        }
    }
    drop(d);
    drop(props);
    Some(id)
}
