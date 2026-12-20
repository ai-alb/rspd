//! I2: destinations of links and bookmarks. A destination is read from a source PDF (explicit array or named),
//! kept as (source page object number, arguments) and written again with the output page it now points to.
//! Every walk has a budget and a visited set: a hostile file cannot loop or run for long.

use std::collections::{HashMap, HashSet};

use hayro_syntax::object::{Array, Dict, MaybeRef, Object, ObjectIdentifier};
use hayro_syntax::xref::XRef;
use hayro_syntax::Pdf;
use pdf_writer::{Name, Null, Obj, Ref};

/// Name tree entries read, per source.
const MAX_NAMES: usize = 100_000;
/// Deepest name tree followed.
const MAX_DEPTH: u8 = 64;
/// Arguments kept after the page of a destination (`/XYZ left top zoom` has 3).
const MAX_ARGS: usize = 8;

/// One argument of a destination after its page.
#[derive(Clone, Debug, PartialEq)]
pub enum Arg {
    Null,
    Num(f32),
    Name(Vec<u8>),
}

/// An explicit destination: object number of the source page and the view arguments.
#[derive(Clone, Debug, PartialEq)]
pub struct Dest {
    pub page: u32,
    pub args: Vec<Arg>,
}

/// (source id, source page object number) -> the first output page that is that page.
#[derive(Default)]
pub struct Targets(HashMap<(u64, u32), Ref>, HashSet<(u64, u32)>);

impl Targets {
    pub fn new() -> Self {
        Self::default()
    }

    /// Notes output page `out` for the source page; the first one wins.
    pub fn add(&mut self, source: u64, page: u32, out: Ref) {
        self.0.entry((source, page)).or_insert(out);
    }

    pub fn get(&self, source: u64, page: u32) -> Option<Ref> {
        self.0.get(&(source, page)).copied()
    }

    /// Notes that the source page has a black box (R6a: a bookmark to it is left out, its title may quote the cut words).
    pub fn cover(&mut self, source: u64, page: u32) {
        self.1.insert((source, page));
    }

    pub fn covered(&self, source: u64, page: u32) -> bool {
        self.1.contains(&(source, page))
    }
}

/// Named destinations of one source, read on first use.
pub struct Names<'a> {
    pdf: &'a Pdf,
    map: Option<HashMap<Vec<u8>, Dest>>,
}

impl<'a> Names<'a> {
    pub fn new(pdf: &'a Pdf) -> Self {
        Self { pdf, map: None }
    }

    pub fn get(&mut self, key: &[u8]) -> Option<Dest> {
        if self.map.is_none() {
            self.map = Some(load(self.pdf));
        }
        self.map.as_ref().and_then(|m| m.get(key).cloned())
    }
}

fn resolve<'a>(xref: &'a XRef, m: MaybeRef<Object<'a>>) -> Option<Object<'a>> {
    match m {
        MaybeRef::NotRef(o) => Some(o),
        MaybeRef::Ref(r) => xref.get::<Object<'_>>(ObjectIdentifier::from(r)),
    }
}

/// `[page /Fit ...]`: the page must be an indirect reference (a number is a page of another file).
fn dest_array(a: &Array<'_>) -> Option<Dest> {
    let mut it = a.raw_iter();
    let MaybeRef::Ref(r) = it.next()? else { return None };
    let mut args = Vec::new();
    for item in it.take(MAX_ARGS) {
        args.push(match item {
            // a number that is not finite would be written as text into the PDF (R42)
            MaybeRef::NotRef(Object::Number(n)) if n.as_f32().is_finite() => Arg::Num(n.as_f32()),
            MaybeRef::NotRef(Object::Name(n)) => {
                let bytes: &[u8] = &n;
                Arg::Name(bytes.to_vec())
            }
            _ => Arg::Null,
        });
    }
    Some(Dest { page: r.obj_number, args })
}

/// An array, or a dictionary with `/D` (the value of a named destination).
fn value_dest(o: &Object<'_>) -> Option<Dest> {
    match o {
        Object::Array(a) => dest_array(a),
        Object::Dict(d) => d.get::<Array<'_>>(b"D").and_then(|a| dest_array(&a)),
        _ => None,
    }
}

/// The destination an object stands for: explicit, or a name looked up in `names`.
pub fn dest_of(o: Object<'_>, names: &mut Names<'_>) -> Option<Dest> {
    match &o {
        Object::Name(n) => {
            let key: &[u8] = n;
            names.get(key)
        }
        Object::String(s) => names.get(s.as_bytes()),
        other => value_dest(other),
    }
}

fn load(pdf: &Pdf) -> HashMap<Vec<u8>, Dest> {
    let mut map = HashMap::new();
    let xref = pdf.xref();
    let Some(cat) = xref.get::<Dict<'_>>(xref.root_id()) else { return map };
    // PDF 1.1: a dictionary of name -> destination in the catalog
    if let Some(d) = cat.get::<Dict<'_>>(b"Dests") {
        for (key, value) in d.entries().take(MAX_NAMES) {
            let bytes: &[u8] = &key;
            if let Some(dest) = resolve(xref, value).and_then(|o| value_dest(&o)) {
                map.entry(bytes.to_vec()).or_insert(dest);
            }
        }
    }
    // PDF 1.2: a name tree under /Names /Dests
    let Some(root) = cat.get::<Dict<'_>>(b"Names").and_then(|n| n.get::<Dict<'_>>(b"Dests")) else { return map };
    let mut stack = vec![(root, 0u8)];
    let mut seen: HashSet<ObjectIdentifier> = HashSet::new();
    while let Some((node, depth)) = stack.pop() {
        if let Some(id) = node.obj_id() {
            if !seen.insert(id) {
                continue;
            }
        }
        if let Some(arr) = node.get::<Array<'_>>(b"Names") {
            let mut it = arr.raw_iter();
            while let (Some(k), Some(v)) = (it.next(), it.next()) {
                if map.len() >= MAX_NAMES {
                    return map;
                }
                let Some(Object::String(key)) = resolve(xref, k) else { continue };
                if let Some(dest) = resolve(xref, v).and_then(|o| value_dest(&o)) {
                    map.entry(key.as_bytes().to_vec()).or_insert(dest);
                }
            }
        }
        if depth < MAX_DEPTH {
            if let Some(kids) = node.get::<Array<'_>>(b"Kids") {
                for kid in kids.iter::<Dict<'_>>().take(MAX_NAMES) {
                    stack.push((kid, depth + 1));
                }
            }
        }
    }
    map
}

/// Writes `[page args...]`.
pub fn write_dest(obj: Obj<'_>, page: Ref, args: &[Arg]) {
    let mut arr = obj.array();
    arr.item(page);
    for a in args {
        match a {
            Arg::Null => {
                arr.item(Null);
            }
            Arg::Num(n) => {
                arr.item(*n);
            }
            Arg::Name(b) => {
                arr.item(Name(b));
            }
        }
    }
}
