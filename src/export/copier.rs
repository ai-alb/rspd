//! Copies pages of a source PDF into the PDF being written (html `copyPages`).
//! One `Copier` per source file: objects are copied once and shared by every page that uses them, so a page
//! used twice (or two pages with the same font) costs no extra bytes. Only what the page draws is copied:
//! content, resources, `Group`, `UserUnit`. Links, forms, bookmarks and tags are not carried (html does the same).

use std::collections::HashMap;

use hayro_syntax::object::{Array, Dict, MaybeRef, Number, Object, ObjectIdentifier, ObjRef, Stream};
use hayro_syntax::page::{Page, Rotation};
use hayro_syntax::Pdf;
use pdf_writer::{Name, Null, Obj, Rect, Ref, Str};

use super::sink::Sink;

/// Deepest direct nesting copied (the parser itself stops at 512); deeper is written as null.
/// 256 levels use well under 1 MB of the 2 MB worker stack.
const MAX_DEPTH: usize = 256;

pub struct Copier<'a> {
    pdf: &'a Pdf,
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
    pub fn new(pdf: &'a Pdf) -> Self {
        Self { pdf, map: HashMap::new(), queue: Vec::new(), unreadable: 0 }
    }

    /// Writes page `page` as page object `id` under `parent`, turned by `own` degrees on top of its own rotation
    /// (html: base rotation + own turn). The objects it needs are written by `finish`.
    pub fn page(&mut self, out: &mut Sink<'_>, alloc: &mut Alloc, page: &Page<'_>, id: Ref, parent: Ref, own: u16) {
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
    } else {
        obj.primitive(f as f32);
    }
}
