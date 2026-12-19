//! Copies pages of a source PDF into the PDF being written (html `copyPages`).
//! One `Copier` per source file: objects are copied once and shared by every page that uses them, so a page
//! used twice (or two pages with the same font) costs no extra bytes. Only what the page draws is copied:
//! content, resources, `Group`, `UserUnit`, and the `Link` annotations (I2, see `links`). Forms, notes and tags are not
//! carried (html does the same).

use std::collections::HashMap;

use hayro_syntax::object::{Array, Dict, MaybeRef, Name as SrcName, Number, Object, ObjectIdentifier, ObjRef, Stream, String as SrcString};
use hayro_syntax::page::{Page, Rotation};
use hayro_syntax::Pdf;
use pdf_writer::{Name, Null, Obj, Rect, Ref, Str};

use super::links::{dest_of, write_dest, Dest, Names, Targets};
use super::outline;
use super::sink::Sink;

/// Deepest direct nesting copied (the parser itself stops at 512); deeper is written as null.
/// 256 levels use well under 1 MB of the 2 MB worker stack.
const MAX_DEPTH: usize = 256;

/// Annotations of one page looked at (a hostile page can list millions).
const MAX_ANNOTS: usize = 10_000;

/// Keys of a link annotation that are copied as they are.
const LINK_KEYS: [&[u8]; 9] = [b"Rect", b"Border", b"BS", b"C", b"F", b"H", b"QuadPoints", b"Contents", b"AP"];

/// What a link does, after the safety filter.
enum Go<'b> {
    Page(Dest),
    Uri(Vec<u8>),
    /// `GoToR`: kept as it is (a place in another file).
    Remote(Dict<'b>),
}

pub struct Copier<'a> {
    pdf: &'a Pdf,
    /// Id of the source in the app (key of `Targets`).
    source_id: u64,
    names: Names<'a>,
    /// Source object -> object number in the output.
    map: HashMap<(u32, i32), Ref>,
    /// Source objects seen but not written yet.
    queue: Vec<(ObjRef, Ref)>,
    /// Streams copied empty although the file says they hold data: hayro gives no bytes when decrypting fails (R10).
    unreadable: usize,
}

/// Hands out object numbers of the output file.
pub struct Alloc(i32);

impl Alloc {
    pub fn new() -> Self {
        Self(1)
    }

    pub fn next(&mut self) -> Ref {
        let id = Ref::new(self.0);
        self.0 += 1;
        id
    }
}

fn degrees(r: Rotation) -> i32 {
    match r {
        Rotation::None => 0,
        Rotation::Horizontal => 90,
        Rotation::Flipped => 180,
        Rotation::FlippedHorizontal => 270,
    }
}

impl<'a> Copier<'a> {
    pub fn new(pdf: &'a Pdf, source_id: u64) -> Self {
        Self { pdf, source_id, names: Names::new(pdf), map: HashMap::new(), queue: Vec::new(), unreadable: 0 }
    }

    pub fn pdf(&self) -> &'a Pdf {
        self.pdf
    }

    /// Adds the bookmarks of this source that survive to `into`.
    pub fn outline(&mut self, targets: &Targets, into: &mut outline::Out) {
        outline::collect(self.pdf, &mut self.names, self.source_id, targets, into);
    }

    /// What a link annotation does: `None` when it does nothing or is not allowed (Launch, JavaScript, SubmitForm,
    /// ...). The second value tells that the link was refused, not just empty.
    fn go_of<'b>(&mut self, annot: &Dict<'b>) -> Option<Result<Go<'b>, ()>> {
        if let Some(o) = annot.get::<Object<'_>>(b"Dest") {
            return Some(dest_of(o, &mut self.names).map(Go::Page).ok_or(()));
        }
        let a = annot.get::<Dict<'b>>(b"A")?;
        let Some(s) = a.get::<SrcName<'_>>(b"S") else { return Some(Err(())) };
        Some(match &*s {
            b"URI" => a.get::<SrcString<'_>>(b"URI").map(|u| Go::Uri(u.as_bytes().to_vec())).ok_or(()),
            b"GoTo" => a.get::<Object<'_>>(b"D").and_then(|o| dest_of(o, &mut self.names)).map(Go::Page).ok_or(()),
            b"GoToR" => Ok(Go::Remote(a)),
            _ => Err(()),
        })
    }

    /// Writes the `Link` annotations of `page` (I2) and returns their object numbers; the page lists them.
    /// Must run BEFORE `page` (the page writer holds `out`). A link is left out when its action is not allowed or its
    /// page is not in the output; each one left out adds 1 to `dropped`.
    pub fn links(&mut self, out: &mut Sink<'_>, alloc: &mut Alloc, page: &Page<'_>, targets: &Targets, dropped: &mut usize) -> Vec<Ref> {
        let mut refs = Vec::new();
        let Some(annots) = page.raw().get::<Array<'_>>(b"Annots") else { return refs };
        for annot in annots.iter::<Dict<'_>>().take(MAX_ANNOTS) {
            if !annot.get::<SrcName<'_>>(b"Subtype").is_some_and(|s| &*s == b"Link") {
                continue;
            }
            let go = match self.go_of(&annot) {
                None => continue,
                Some(Ok(go)) => go,
                Some(Err(())) => {
                    *dropped += 1;
                    continue;
                }
            };
            let to_page = match &go {
                Go::Page(d) => match targets.get(self.source_id, d.page) {
                    Some(r) => Some(r),
                    None => {
                        *dropped += 1;
                        continue;
                    }
                },
                _ => None,
            };
            let id = alloc.next();
            let mut a = out.indirect(id).dict();
            a.pair(Name(b"Type"), Name(b"Annot"));
            a.pair(Name(b"Subtype"), Name(b"Link"));
            for key in LINK_KEYS {
                if let Some(v) = annot.get_raw::<Object<'_>>(key) {
                    self.value(v, a.insert(Name(key)), alloc, 0);
                }
            }
            match (&go, to_page) {
                // a link with a `Dest` key stays one; a `GoTo` action stays an action
                (Go::Page(d), Some(r)) => {
                    if annot.contains_key(b"Dest") {
                        write_dest(a.insert(Name(b"Dest")), r, &d.args);
                    } else {
                        let mut act = a.insert(Name(b"A")).dict();
                        act.pair(Name(b"S"), Name(b"GoTo"));
                        write_dest(act.insert(Name(b"D")), r, &d.args);
                    }
                }
                (Go::Uri(u), _) => {
                    let mut act = a.insert(Name(b"A")).dict();
                    act.pair(Name(b"S"), Name(b"URI"));
                    act.pair(Name(b"URI"), Str(u));
                }
                (Go::Remote(src), _) => {
                    let mut act = a.insert(Name(b"A")).dict();
                    for key in [&b"S"[..], b"F", b"D", b"NewWindow"] {
                        if let Some(v) = src.get_raw::<Object<'_>>(key) {
                            self.value(v, act.insert(Name(key)), alloc, 0);
                        }
                    }
                }
                _ => {}
            }
            drop(a);
            refs.push(id);
        }
        refs
    }

    /// Writes page `page` as page object `id` under `parent`, turned by `own` degrees on top of its own rotation
    /// (html: base rotation + own turn). The objects it needs are written by `finish`.
    pub fn page(&mut self, out: &mut Sink<'_>, alloc: &mut Alloc, page: &Page<'_>, id: Ref, parent: Ref, own: u16, annots: &[Ref]) {
        let media = page.media_box();
        let crop = page.crop_box();
        let raw = page.raw();
        let mut w = out.page(id);
        w.parent(parent);
        w.media_box(Rect::new(media.x0 as f32, media.y0 as f32, media.x1 as f32, media.y1 as f32));
        if (crop.x0, crop.y0, crop.x1, crop.y1) != (media.x0, media.y0, media.x1, media.y1) {
            w.crop_box(Rect::new(crop.x0 as f32, crop.y0 as f32, crop.x1 as f32, crop.y1 as f32));
        }
        let turn = (degrees(page.rotation()) + i32::from(own)).rem_euclid(360);
        if turn != 0 {
            w.rotate(turn);
        }
        if !annots.is_empty() {
            w.annotations(annots.iter().copied());
        }
        for key in [&b"Contents"[..], b"Group", b"UserUnit"] {
            if let Some(value) = raw.get_raw::<Object<'_>>(key) {
                self.value(value, w.insert(Name(key)), alloc, 0);
            }
        }
        // `Resources` can be inherited: the own entry is copied as it is (shared when it is an indirect object),
        // else the inherited groups are rebuilt from the page
        match raw.get_raw::<Object<'_>>(b"Resources") {
            Some(value) => self.value(value, w.insert(Name(b"Resources")), alloc, 0),
            None => {
                let res = page.resources();
                let mut d = w.insert(Name(b"Resources")).dict();
                for (key, dict) in [
                    (&b"ExtGState"[..], &res.ext_g_states),
                    (b"Font", &res.fonts),
                    (b"ColorSpace", &res.color_spaces),
                    (b"XObject", &res.x_objects),
                    (b"Pattern", &res.patterns),
                    (b"Shading", &res.shadings),
                    (b"Properties", &res.properties),
                ] {
                    if !dict.is_empty() {
                        self.dict(dict, d.insert(Name(key)), alloc, 0, false);
                    }
                }
            }
        }
    }

    /// Streams that came out empty although the source says they hold data (decryption failed).
    pub fn unreadable(&self) -> usize {
        self.unreadable
    }

    /// Writes every object the pages written so far point to (and the objects those point to).
    pub fn finish(&mut self, out: &mut Sink<'_>, alloc: &mut Alloc) -> Result<(), String> {
        while let Some((src, dst)) = self.queue.pop() {
            out.ok()?;
            let id = ObjectIdentifier::new(src.obj_number, src.gen_number);
            match self.pdf.xref().get::<Object<'_>>(id) {
                Some(Object::Stream(stream)) => self.stream(out, alloc, &stream, dst),
                Some(obj) => self.value(MaybeRef::NotRef(obj), out.indirect(dst), alloc, 0),
                // a dangling reference is null, as every reader treats it
                None => out.indirect(dst).primitive(Null),
            }
        }
        Ok(())
    }

    fn map_ref(&mut self, r: ObjRef, alloc: &mut Alloc) -> Ref {
        if let Some(&to) = self.map.get(&(r.obj_number, r.gen_number)) {
            return to;
        }
        let to = alloc.next();
        self.map.insert((r.obj_number, r.gen_number), to);
        self.queue.push((r, to));
        to
    }

    fn value(&mut self, value: MaybeRef<Object<'_>>, obj: Obj<'_>, alloc: &mut Alloc, depth: usize) {
        match value {
            MaybeRef::Ref(r) => {
                let to = self.map_ref(r, alloc);
                obj.primitive(to);
            }
            MaybeRef::NotRef(o) => self.object(&o, obj, alloc, depth),
        }
    }

    fn object(&mut self, o: &Object<'_>, obj: Obj<'_>, alloc: &mut Alloc, depth: usize) {
        if depth > MAX_DEPTH {
            obj.primitive(Null);
            return;
        }
        match o {
            Object::Null(_) => obj.primitive(Null),
            Object::Boolean(b) => obj.primitive(*b),
            Object::Number(n) => number(n, obj),
            Object::String(s) => obj.primitive(Str(s.as_bytes())),
            Object::Name(n) => obj.primitive(Name(n)),
            Object::Dict(d) => self.dict(d, obj, alloc, depth + 1, false),
            Object::Array(a) => self.array(a, obj, alloc, depth + 1),
            // a stream is always an indirect object; this one sits where only a value is allowed
            Object::Stream(_) => obj.primitive(Null),
        }
    }

    fn array(&mut self, a: &Array<'_>, obj: Obj<'_>, alloc: &mut Alloc, depth: usize) {
        let mut w = obj.array();
        for item in a.raw_iter() {
            self.value(item, w.push(), alloc, depth);
        }
    }

    /// `skip_len`: leave out `/Length` (the writer sets it for a stream).
    fn dict(&mut self, d: &Dict<'_>, obj: Obj<'_>, alloc: &mut Alloc, depth: usize, skip_len: bool) {
        let mut w = obj.dict();
        for (key, value) in d.entries() {
            // `Parent` would pull the whole page tree of the source into the output
            if &*key == b"Parent" || (skip_len && &*key == b"Length") {
                continue;
            }
            self.value(value, w.insert(Name(&key)), alloc, depth);
        }
    }

    fn stream(&mut self, out: &mut Sink<'_>, alloc: &mut Alloc, s: &Stream<'_>, id: Ref) {
        let data = s.raw_data();
        // an empty stream with a declared length above 32 bytes (an AES stream with no content is 32) did not decrypt
        if data.is_empty() && s.dict().get::<u32>(b"Length").is_some_and(|n| n > 32) {
            self.unreadable += 1;
        }
        // the dict is written first, so the references inside it are known before the stream body goes out
        let mut w = out.stream(id, &data);
        for (key, value) in s.dict().entries() {
            if &*key == b"Length" || &*key == b"Parent" {
                continue;
            }
            self.value(value, w.insert(Name(&key)), alloc, 1);
        }
    }
}

fn number(n: &Number, obj: Obj<'_>) {
    let f = n.as_f64();
    if f.fract() == 0.0 && f.abs() < 2_147_483_000.0 {
        obj.primitive(f as i32);
    } else if (f as f32).is_finite() {
        obj.primitive(f as f32);
    } else {
        // NaN or beyond f32: pdf-writer would write `inf` / `NaN` as text (R42)
        obj.primitive(0_i32);
    }
}
