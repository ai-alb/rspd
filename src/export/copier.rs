//! Copies pages of a source PDF into the PDF being written (html `copyPages`).
//! One `Copier` per source file: objects are copied once and shared by every page that uses them, so a page
//! used twice (or two pages with the same font) costs no extra bytes. Only what the page draws is copied:
//! content, resources, `Group`, `UserUnit`, the `Link` annotations (I2, see `links`) and the other annotations
//! (R81, `annots`). Forms and tags are not carried (html does the same).
//! Over 500 lines: one writer whose methods share its object map; splitting it is its own slice.

mod annots;

use std::collections::HashMap;

use hayro_syntax::object::{Array, Dict, MaybeRef, Name as SrcName, Number, Object, ObjectIdentifier, ObjRef, Stream, String as SrcString};
use hayro_syntax::page::Page;
use hayro_syntax::Pdf;
use pdf_writer::{Filter, Name, Null, Obj, Rect, Ref, Str};

use super::place::{degrees, Place};
use super::shrink::{self, Shrink};
use super::textlayer::FONT_NAME;

use super::links::{dest_of, write_dest, Dest, Names, Targets};
use super::outline;
use super::sink::Sink;

/// Deepest direct nesting copied (the parser itself stops at 512); deeper is written as null.
/// 256 levels use well under 1 MB of the 2 MB worker stack.
const MAX_DEPTH: usize = 256;

/// Annotations of one page looked at (a hostile page can list millions).
const MAX_ANNOTS: usize = 10_000;

/// Quadrilaterals of one link that are moved (8 numbers each).
const MAX_QUADS: usize = 1_000;

/// Keys of a link annotation that are copied as they are.
const LINK_KEYS: [&[u8]; 9] = [b"Rect", b"Border", b"BS", b"C", b"F", b"H", b"QuadPoints", b"Contents", b"AP"];

/// Keys left out of every copied dict and stream in scrub mode (R6a): carriers of text that is not drawn (XMP and
/// private data, thumbnails, structure text) and so can hold the words of a black box.
const SCRUB_KEYS: [&[u8]; 8] = [b"Metadata", b"PieceInfo", b"StructParent", b"StructParents", b"LastModified", b"Thumb", b"Alt", b"ActualText"];

/// A hidden text layer for a copied page: its content stream (written already) and the shared font object.
#[derive(Clone, Copy)]
pub struct Layer {
    pub stream: Ref,
    pub font: Ref,
}

/// A page's content stream rewritten by text edits (written already) and the fonts of its new text, when it has any.
#[derive(Clone)]
pub struct Edit {
    pub stream: Ref,
    /// Resource name and font object of each style the new text uses.
    pub fonts: Vec<(String, Ref)>,
    /// Resource name and object of each picture painted under a black box (R3c).
    pub images: Vec<(String, Ref)>,
    /// Names of the page's own pictures that are not written (their pixels must not stay in the file).
    pub dropped: Vec<Vec<u8>>,
    /// Scrub mode (R6a): names the new content draws with `Do`; XObjects of the page with other names are left out.
    pub used: Option<Vec<Vec<u8>>>,
    /// Codes each font lost under black boxes (R6b): the font is written again with `/Widths` and `/ToUnicode` scrubbed.
    pub font_cuts: Vec<crate::textedit::FontCut>,
}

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
    /// Scrub mode (R6a): the export has a black box somewhere, so `SCRUB_KEYS` are not copied (same on every page).
    scrub: bool,
    /// I14: shrink the picture of scan pages (`None` = copy every stream as it is).
    shrink: Option<Shrink>,
    /// I14: picture object -> size in points of the biggest place a scan page draws it at (the sharpest need wins).
    sized: HashMap<(u32, i32), (f64, f64)>,
    /// I14: pictures that a page other than a scan page can draw: kept at full size.
    blocked: std::collections::HashSet<(u32, i32)>,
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

impl<'a> Copier<'a> {
    pub fn new(pdf: &'a Pdf, source_id: u64, scrub: bool, shrink: Option<Shrink>) -> Self {
        Self { pdf, source_id, names: Names::new(pdf), map: HashMap::new(), queue: Vec::new(), unreadable: 0, scrub, shrink, sized: HashMap::new(), blocked: Default::default() }
    }

    pub fn pdf(&self) -> &'a Pdf {
        self.pdf
    }

    /// Adds the bookmarks of this source that survive to `into`.
    pub fn outline(&mut self, targets: &Targets, cut: &[String], into: &mut outline::Out) {
        outline::collect(self.pdf, &mut self.names, self.source_id, targets, cut, into);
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
    /// page is not in the output; each one left out adds 1 to `dropped`. `covered` = the page's user space to device matrix
    /// and its black boxes (R5b): a link whose box meets a black box is left out too.
    pub fn links(&mut self, out: &mut Sink<'_>, alloc: &mut Alloc, page: &Page<'_>, targets: &Targets, dropped: &mut usize, place: Option<&Place>, covered: Option<(&crate::textedit::Mat, &[crate::textedit::Redact])>) -> Vec<Ref> {
        let mut refs = Vec::new();
        let Some(annots) = page.raw().get::<Array<'_>>(b"Annots") else { return refs };
        for annot in annots.iter::<Dict<'_>>().take(MAX_ANNOTS) {
            if !annot.get::<SrcName<'_>>(b"Subtype").is_some_and(|s| &*s == b"Link") {
                continue;
            }
            if let Some((init, rects)) = covered {
                // R5b: no usable `Rect` counts as under a box (fail closed)
                let rect: Vec<f64> = annot.get::<Array<'_>>(b"Rect").map(|a| a.iter::<f64>().take(5).collect()).unwrap_or_default();
                if crate::textedit::link_meets(init, &rect, rects) {
                    *dropped += 1;
                    continue;
                }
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
                // on a page of another size the link boxes move with the page
                if let Some(pl) = place.filter(|_| key == b"Rect" || key == b"QuadPoints") {
                    if let Some(nums) = moved(&annot, key, pl) {
                        let mut arr = a.insert(Name(key)).array();
                        for n in nums {
                            arr.push().primitive(n);
                        }
                    }
                    continue;
                }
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
    /// `edited` = the page's content stream rewritten by the text edits (written already): it stands in for the page's own streams;
    /// its font (new text) goes into the page resources next to the text layer font.
    pub fn page(&mut self, out: &mut Sink<'_>, alloc: &mut Alloc, page: &Page<'_>, id: Ref, parent: Ref, own: u16, annots: &[Ref], place: Option<&Place>, layer: Option<Layer>, edited: Option<Edit>) {
        // the two small streams around the page's own content (before the page writer holds `out`)
        let wrap = place.map(|pl| {
            let pre = alloc.next();
            let post = alloc.next();
            let [x, y, w, h] = pl.bx;
            let m = pl.m;
            let head = format!("q {} {} {} {} {} {} cm {} {} {} {} re W n\n", m[0] as f32, m[1] as f32, m[2] as f32, m[3] as f32, m[4] as f32, m[5] as f32, x as f32, y as f32, w as f32, h as f32);
            out.stream(pre, head.as_bytes());
            out.stream(post, b"\nQ");
            (pre, post)
        });
        // I14: a scan page's picture may be shrunk when the objects are written (`finish`); a page put on another size draws it scaled
        if self.shrink.is_some() {
            let (pics, masks) = super::orig::picture_keys(page);
            // a picture used as the mask of another picture must stay a picture (R75)
            self.blocked.extend(masks);
            if let Some((key, w, h)) = super::orig::sole_picture(page) {
                let k = place.map_or(1.0, |pl| pl.m[0].hypot(pl.m[1]));
                let (w, h) = (w * k, h * k);
                let e = self.sized.entry(key).or_insert((w, h));
                *e = (e.0.max(w), e.1.max(h));
            } else {
                self.blocked.extend(pics);
            }
        }
        let media = page.media_box();
        let crop = page.crop_box();
        let raw = page.raw();
        let edited_stream = edited.as_ref().map(|e| e.stream);
        let mut fonts: Vec<(&[u8], Ref)> = Vec::new();
        if let Some(l) = layer {
            fonts.push((FONT_NAME.as_bytes(), l.font));
        }
        if let Some(e) = &edited {
            for (name, f) in &e.fonts {
                fonts.push((name.as_bytes(), *f));
            }
        }
        // R6b: scrubbed copies of the fonts whose text was cut (same resource name, so the page draws with the copy)
        if let Some(e) = &edited {
            let res = page.resources();
            for cut in &e.font_cuts {
                if let Some(fd) = res.fonts.get::<Dict<'_>>(cut.font.as_slice()) {
                    if let Some(copy) = super::fontscrub::write(out, alloc, self, &fd, cut) {
                        fonts.push((cut.font.as_slice(), copy));
                    }
                }
            }
        }
        let images: Vec<(&[u8], Ref)> = edited.as_ref().map(|e| e.images.iter().map(|(n, r)| (n.as_bytes(), *r)).collect()).unwrap_or_default();
        let dropped: &[Vec<u8>] = edited.as_ref().map_or(&[][..], |e| e.dropped.as_slice());
        let used: Option<&[Vec<u8>]> = edited.as_ref().and_then(|e| e.used.as_deref());
        let mut w = out.page(id);
        w.parent(parent);
        match place {
            // the source page is drawn inside a page of the chosen size: no crop box, no turn (the matrix has it)
            Some(pl) => {
                w.media_box(Rect::new(0.0, 0.0, pl.w, pl.h));
            }
            None => {
                w.media_box(Rect::new(media.x0 as f32, media.y0 as f32, media.x1 as f32, media.y1 as f32));
                if (crop.x0, crop.y0, crop.x1, crop.y1) != (media.x0, media.y0, media.x1, media.y1) {
                    w.crop_box(Rect::new(crop.x0 as f32, crop.y0 as f32, crop.x1 as f32, crop.y1 as f32));
                }
                let turn = (degrees(page.rotation()) + i32::from(own)).rem_euclid(360);
                if turn != 0 {
                    w.rotate(turn);
                }
            }
        }
        if !annots.is_empty() {
            w.annotations(annots.iter().copied());
        }
        match wrap {
            Some((pre, post)) => {
                // [prefix, the page's own streams, suffix]; the own streams are not read or changed
                let mut list = w.insert(Name(b"Contents")).array();
                list.push().primitive(pre);
                if let Some(c) = edited_stream {
                    list.push().primitive(c);
                } else if let Some(a) = raw.get::<Array<'_>>(b"Contents") {
                    for item in a.raw_iter() {
                        self.value(item, list.push(), alloc, 1);
                    }
                } else if let Some(v) = raw.get_raw::<Object<'_>>(b"Contents") {
                    self.value(v, list.push(), alloc, 1);
                }
                list.push().primitive(post);
            }
            // the text layer comes after the own streams (only for a page that is not placed)
            None if layer.is_some() => {
                let mut list = w.insert(Name(b"Contents")).array();
                if let Some(c) = edited_stream {
                    list.push().primitive(c);
                } else if let Some(a) = raw.get::<Array<'_>>(b"Contents") {
                    for item in a.raw_iter() {
                        self.value(item, list.push(), alloc, 1);
                    }
                } else if let Some(v) = raw.get_raw::<Object<'_>>(b"Contents") {
                    self.value(v, list.push(), alloc, 1);
                }
                if let Some(l) = layer {
                    list.push().primitive(l.stream);
                }
            }
            None => {
                if let Some(c) = edited_stream {
                    w.insert(Name(b"Contents")).primitive(c);
                } else if let Some(value) = raw.get_raw::<Object<'_>>(b"Contents") {
                    self.value(value, w.insert(Name(b"Contents")), alloc, 0);
                }
            }
        }
        // `UserUnit` only scales the page size: not copied when the page is put on another size (kept when it is only turned)
        let keys: &[&[u8]] = if place.is_some_and(|pl| pl.resized) { &[b"Group"] } else { &[b"Group", b"UserUnit"] };
        for key in keys {
            if let Some(value) = raw.get_raw::<Object<'_>>(key) {
                self.value(value, w.insert(Name(key)), alloc, 0);
            }
        }
        // `Resources` can be inherited: the own entry is copied as it is (shared when it is an indirect object),
        // else the inherited groups are rebuilt from the page
        match raw.get_raw::<Object<'_>>(b"Resources") {
            Some(value) => match raw.get::<Dict<'_>>(b"Resources") {
                // the own entry is rewritten (not shared) so the fonts can be added to it
                Some(d) if !fonts.is_empty() || !images.is_empty() || !dropped.is_empty() || used.is_some() => self.resources_with_fonts(&d, w.insert(Name(b"Resources")), alloc, &fonts, &images, dropped, used),
                _ => self.value(value, w.insert(Name(b"Resources")), alloc, 0),
            },
            None => {
                let res = page.resources();
                let mut d = w.insert(Name(b"Resources")).dict();
                let font_key: &[u8] = b"Font";
                for (key, dict) in [
                    (&b"ExtGState"[..], &res.ext_g_states),
                    (b"Font", &res.fonts),
                    (b"ColorSpace", &res.color_spaces),
                    (b"XObject", &res.x_objects),
                    (b"Pattern", &res.patterns),
                    (b"Shading", &res.shadings),
                    (b"Properties", &res.properties),
                ] {
                    if key == font_key && !fonts.is_empty() {
                        self.dict_with_fonts(dict, d.insert(Name(key)), alloc, 0, &fonts);
                    } else if key == b"XObject" && (!images.is_empty() || !dropped.is_empty() || used.is_some()) {
                        self.dict_with_names(dict, d.insert(Name(key)), alloc, 0, &images, dropped, used);
                    } else if !dict.is_empty() {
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
                Some(Object::Stream(stream)) => self.stream(out, alloc, &stream, dst, (src.obj_number, src.gen_number)),
                Some(obj) => self.value(MaybeRef::NotRef(obj), out.indirect(dst), alloc, 0),
                // a dangling reference is null, as every reader treats it
                None => out.indirect(dst).primitive(Null),
            }
        }
        Ok(())
    }

    /// Is `key` left out in scrub mode?
    fn scrubbed(&self, key: &[u8]) -> bool {
        self.scrub && SCRUB_KEYS.iter().any(|k| *k == key)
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

    pub(super) fn value(&mut self, value: MaybeRef<Object<'_>>, obj: Obj<'_>, alloc: &mut Alloc, depth: usize) {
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
            if &*key == b"Parent" || (skip_len && &*key == b"Length") || self.scrubbed(&key) {
                continue;
            }
            self.value(value, w.insert(Name(&key)), alloc, depth);
        }
    }

    /// The page resources `d` with the fonts added (a font group of the source is kept).
    fn resources_with_fonts(&mut self, d: &Dict<'_>, obj: Obj<'_>, alloc: &mut Alloc, fonts: &[(&[u8], Ref)], images: &[(&[u8], Ref)], dropped: &[Vec<u8>], used: Option<&[Vec<u8>]>) {
        let mut w = obj.dict();
        let mut has_fonts = false;
        let mut has_xobjects = false;
        for (key, value) in d.entries() {
            if &*key == b"Parent" {
                continue;
            }
            if &*key == b"XObject" && (!images.is_empty() || !dropped.is_empty() || used.is_some()) {
                if let Some(group) = d.get::<Dict<'_>>(b"XObject") {
                    self.dict_with_names(&group, w.insert(Name(&key)), alloc, 1, images, dropped, used);
                    has_xobjects = true;
                    continue;
                }
            }
            if &*key == b"Font" {
                if let Some(group) = d.get::<Dict<'_>>(b"Font") {
                    self.dict_with_fonts(&group, w.insert(Name(&key)), alloc, 1, fonts);
                    has_fonts = true;
                    continue;
                }
            }
            self.value(value, w.insert(Name(&key)), alloc, 0);
        }
        if !has_fonts && !fonts.is_empty() {
            let mut group = w.insert(Name(b"Font")).dict();
            for (name, font) in fonts {
                group.pair(Name(name), *font);
            }
        }
        if !has_xobjects && !images.is_empty() {
            let mut group = w.insert(Name(b"XObject")).dict();
            for (name, image) in images {
                group.pair(Name(name), *image);
            }
        }
    }

    /// An `XObject` group `d` without the entries named in `dropped`, with `images` added (an entry of the same name is
    /// replaced). Leaving a dropped picture out keeps its pixels out of the file (R3c).
    fn dict_with_names(&mut self, d: &Dict<'_>, obj: Obj<'_>, alloc: &mut Alloc, depth: usize, images: &[(&[u8], Ref)], dropped: &[Vec<u8>], used: Option<&[Vec<u8>]>) {
        let mut w = obj.dict();
        // a drawn form without own `Resources` uses the page's (hayro form.rs): then nothing is pruned
        let used = used.filter(|u| u.iter().all(|n| !d.get::<Stream<'_>>(n.as_slice()).is_some_and(|s| s.dict().get::<[f32; 4]>(b"BBox").is_some() && s.dict().get::<Dict<'_>>(b"Resources").is_none())));
        for (key, value) in d.entries() {
            if &*key == b"Parent" || dropped.iter().any(|n| n.as_slice() == &*key) || images.iter().any(|(n, _)| *n == &*key) || used.is_some_and(|u| !u.iter().any(|n| n.as_slice() == &*key)) {
                continue;
            }
            self.value(value, w.insert(Name(&key)), alloc, depth);
        }
        for (name, image) in images {
            w.pair(Name(name), *image);
        }
    }

    /// A font group `d` with the fonts added (an entry of the same name is replaced).
    fn dict_with_fonts(&mut self, d: &Dict<'_>, obj: Obj<'_>, alloc: &mut Alloc, depth: usize, fonts: &[(&[u8], Ref)]) {
        let mut w = obj.dict();
        for (key, value) in d.entries() {
            if &*key == b"Parent" || fonts.iter().any(|(name, _)| *name == &*key) {
                continue;
            }
            self.value(value, w.insert(Name(&key)), alloc, depth);
        }
        for (name, font) in fonts {
            w.pair(Name(name), *font);
        }
    }

    /// R6c-3c(3): the forms `cuts` (drawn from the XObject group `group`) written again with their cut content. Returns the
    /// new entries for `group` (name, object) and the names of the originals that nothing draws any more (`content` = the cut
    /// content of the stream that draws them): the caller leaves those out, else the cut text stays in the file. A form dict
    /// is copied as it is (`/Length`, `/Filter`, `/DecodeParms` aside); a form with its own `/Resources` gets its cut kids
    /// there. A form that has no `/Resources` of its own draws with its caller's, so kids to swap cannot be written: `Err`.
    pub fn cut_forms(&mut self, out: &mut Sink<'_>, alloc: &mut Alloc, group: &Dict<'_>, cuts: &[crate::textedit::FormCut], content: &[u8]) -> Result<(Vec<(String, Ref)>, Vec<Vec<u8>>), String> {
        let still = crate::textedit::do_names(content);
        let (mut adds, mut gone): (Vec<(String, Ref)>, Vec<Vec<u8>>) = (Vec::new(), Vec::new());
        for c in cuts {
            let orig = group.get::<Stream<'_>>(c.from.as_slice()).ok_or("A form under a black box was not found where the page draws it.")?;
            let d = orig.dict();
            let own = d.get::<Dict<'_>>(b"Resources");
            let (kid_adds, kid_gone) = match &own {
                Some(r) => {
                    let kids = r.get::<Dict<'_>>(b"XObject").unwrap_or_default();
                    self.cut_forms(out, alloc, &kids, &c.kids, &c.data)?
                }
                None if c.kids.is_empty() => (Vec::new(), Vec::new()),
                None => return Err("A form under a black box draws another form with the resources of the page, which the program cannot write again.".to_owned()),
            };
            let id = alloc.next();
            let z = super::imgpage::flate(&c.data);
            let mut w = out.stream(id, &z);
            w.filter(Filter::FlateDecode);
            for (key, value) in d.entries() {
                let k: &[u8] = &key;
                if matches!(k, b"Length" | b"Parent" | b"Filter" | b"DecodeParms") || self.scrubbed(k) {
                    continue;
                }
                if k == b"Resources" {
                    if let Some(r) = &own {
                        if !kid_adds.is_empty() || !kid_gone.is_empty() {
                            let imgs: Vec<(&[u8], Ref)> = kid_adds.iter().map(|(n, r)| (n.as_bytes(), *r)).collect();
                            self.resources_with_fonts(r, w.insert(Name(k)), alloc, &[], &imgs, &kid_gone, None);
                            continue;
                        }
                    }
                }
                self.value(value, w.insert(Name(k)), alloc, 1);
            }
            drop(w);
            adds.push((String::from_utf8_lossy(&c.name).into_owned(), id));
            // the original stays when another `Do` still draws it (the form drawn twice, only one under a box)
            if !still.iter().any(|n| *n == c.from) {
                gone.push(c.from.clone());
            }
        }
        Ok((adds, gone))
    }

    fn stream(&mut self, out: &mut Sink<'_>, alloc: &mut Alloc, s: &Stream<'_>, id: Ref, key: (u32, i32)) {
        let data = s.raw_data();
        // I14: the picture of a scan page over the dpi cap, saved smaller (only when the new stream is smaller)
        let plan = self.shrink.zip(self.sized.get(&key).copied()).filter(|_| !self.blocked.contains(&key));
        if let Some((cfg, (w_pt, h_pt))) = plan {
            // plain shrink: no decoding when the picture is at or under the cap; Text scan always looks at the pixels
            let worth = cfg.text || match (s.dict().get::<u32>(b"Width"), s.dict().get::<u32>(b"Height")) {
                (Some(w), Some(h)) => shrink::target(w, h, w_pt, h_pt, cfg.dpi).is_some(),
                _ => false,
            };
            // one decode for both: Text scan (text mask over a background) first, a page that is no text scan or not smaller so
            // falls back to the dpi cap
            let px = if worth { pixels_of(s) } else { None };
            if let Some((pixels, comps, pw, ph)) = &px {
                if cfg.text {
                    let bg_dpi = if cfg.dpi <= 150 { 100 } else { 150 };
                    if let Some(parts) = super::mrc::split(pixels, *comps, *pw, *ph, w_pt, h_pt, bg_dpi, cfg.quality) {
                        if parts.bg.len() + parts.mask.len() < data.len() {
                            text_scan(out, alloc, id, &parts);
                            return;
                        }
                    }
                }
            }
            let new = px.and_then(|(pixels, comps, pw, ph)| shrink::recode(&pixels, comps, pw, ph, w_pt, h_pt, cfg)).filter(|n| n.data.len() < data.len());
            if let Some(new) = new {
                let mut w = out.stream(id, &new.data);
                for (k, value) in s.dict().entries() {
                    if SHRINK_SKIP.iter().any(|x| *x == &*k) || self.scrubbed(&k) {
                        continue;
                    }
                    self.value(value, w.insert(Name(&k)), alloc, 1);
                }
                w.filter(Filter::DctDecode);
                w.insert(Name(b"Width")).primitive(new.w as i32);
                w.insert(Name(b"Height")).primitive(new.h as i32);
                return;
            }
        }
        // an empty stream with a declared length above 32 bytes (an AES stream with no content is 32) did not decrypt
        if data.is_empty() && s.dict().get::<u32>(b"Length").is_some_and(|n| n > 32) {
            self.unreadable += 1;
        }
        // the dict is written first, so the references inside it are known before the stream body goes out
        let mut w = out.stream(id, &data);
        for (key, value) in s.dict().entries() {
            if &*key == b"Length" || &*key == b"Parent" || self.scrubbed(&key) {
                continue;
            }
            self.value(value, w.insert(Name(&key)), alloc, 1);
        }
    }
}

/// Most samples (pixels x components) of a picture that is decoded to be shrunk: 400 MB.
const MAX_SAMPLES: u64 = 400_000_000;

/// Keys of a picture stream that the shrunk copy sets itself.
const SHRINK_SKIP: [&[u8]; 7] = [b"Length", b"Parent", b"Filter", b"DecodeParms", b"Width", b"Height", b"DL"];

/// Pixels of a plain picture stream (8 bit grey or RGB, no mask, no `Decode`, Flate or DCT): `(samples, components, width, height)`.
/// `None` = not such a picture, it is copied as it is.
fn pixels_of(s: &Stream<'_>) -> Option<(Vec<u8>, usize, u32, u32)> {
    let d = s.dict();
    if d.contains_key(b"SMask") || d.contains_key(b"Mask") || d.contains_key(b"Decode") || d.get::<bool>(b"ImageMask") == Some(true) {
        return None;
    }
    if d.get::<u32>(b"BitsPerComponent") != Some(8) {
        return None;
    }
    let (w, h) = (d.get::<u32>(b"Width")?, d.get::<u32>(b"Height")?);
    let comps = super::orig::colour_comps(d)? as usize;
    // a hostile size is refused before anything is decoded (R65)
    let samples = u64::from(w).checked_mul(u64::from(h))?.checked_mul(comps as u64)?;
    if samples > MAX_SAMPLES {
        return None;
    }
    let filters = s.filters();
    let pixels: Vec<u8> = match &filters[..] {
        [hayro_syntax::Filter::DctDecode] => {
            // the JPEG's own size, from its header, must be the size in the dict before anything is allocated (R73)
            let raw = s.raw_data();
            let dec = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(&*raw)).ok()?;
            if image::ImageDecoder::dimensions(&dec) != (w, h) {
                return None;
            }
            let img = image::DynamicImage::from_decoder(dec).ok()?;
            if comps == 3 { img.to_rgb8().into_raw() } else { img.to_luma8().into_raw() }
        }
        [hayro_syntax::Filter::FlateDecode] => {
            // R78: a probe with a limit (samples plus one predictor byte a row) first: a stream that inflates to more is
            // copied as it is, not inflated whole
            let limit = usize::try_from(samples + u64::from(h) + 16).ok()?;
            miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&s.raw_data(), limit).ok()?;
            s.decoded().ok()?.to_vec()
        }
        _ => return None,
    };
    (pixels.len() as u64 == samples).then_some((pixels, comps, w, h))
}

/// Writes the picture object `id` as a form of the unit square that draws the background and the text mask painted in the text
/// colour (I14 S2). The page draws it with the same `cm` and `Do` as the picture, so the page content is not changed.
fn text_scan(out: &mut Sink<'_>, alloc: &mut Alloc, id: Ref, p: &super::mrc::Parts) {
    let (bg, mask) = (alloc.next(), alloc.next());
    {
        let mut w = out.stream(bg, &p.bg);
        w.insert(Name(b"Type")).primitive(Name(b"XObject"));
        w.insert(Name(b"Subtype")).primitive(Name(b"Image"));
        w.insert(Name(b"Width")).primitive(p.bw as i32);
        w.insert(Name(b"Height")).primitive(p.bh as i32);
        w.insert(Name(b"ColorSpace")).primitive(Name(if p.comps == 3 { &b"DeviceRGB"[..] } else { &b"DeviceGray"[..] }));
        w.insert(Name(b"BitsPerComponent")).primitive(8_i32);
        w.filter(Filter::DctDecode);
    }
    {
        let mut w = out.stream(mask, &p.mask);
        w.insert(Name(b"Type")).primitive(Name(b"XObject"));
        w.insert(Name(b"Subtype")).primitive(Name(b"Image"));
        w.insert(Name(b"Width")).primitive(p.mw as i32);
        w.insert(Name(b"Height")).primitive(p.mh as i32);
        w.insert(Name(b"ImageMask")).primitive(true);
        w.insert(Name(b"BitsPerComponent")).primitive(1_i32);
        w.filter(Filter::CcittFaxDecode);
        w.insert(Name(b"DecodeParms")).dict().pair(Name(b"K"), -1_i32).pair(Name(b"Columns"), p.mw as i32).pair(Name(b"Rows"), p.mh as i32);
    }
    let c = |v: u8| f32::from(v) / 255.0;
    let content = format!("/B Do\n{} {} {} rg\n/M Do\n", c(p.ink[0]), c(p.ink[1]), c(p.ink[2]));
    let mut w = out.stream(id, content.as_bytes());
    w.insert(Name(b"Type")).primitive(Name(b"XObject"));
    w.insert(Name(b"Subtype")).primitive(Name(b"Form"));
    w.insert(Name(b"BBox")).array().items([0.0_f32, 0.0, 1.0, 1.0]);
    w.insert(Name(b"Resources")).dict().insert(Name(b"XObject")).dict().pair(Name(b"B"), bg).pair(Name(b"M"), mask);
}

/// `Rect` (as the box around its four moved corners) or `QuadPoints` (every point moved) of a link on a resized page.
/// `None` when the entry is missing or not made of numbers.
fn moved(annot: &Dict<'_>, key: &[u8], pl: &Place) -> Option<Vec<f32>> {
    let a = annot.get::<Array<'_>>(key)?;
    let v: Vec<f64> = a.iter::<f64>().take(MAX_QUADS * 8).collect();
    if v.iter().any(|n| !n.is_finite() || n.abs() > 1e9) {
        return None;
    }
    if key == b"Rect" {
        if v.len() != 4 {
            return None;
        }
        let corners = [pl.point(v[0], v[1]), pl.point(v[2], v[1]), pl.point(v[0], v[3]), pl.point(v[2], v[3])];
        let xs = corners.map(|c| c.0);
        let ys = corners.map(|c| c.1);
        let (lo_x, hi_x) = xs.iter().fold((f64::MAX, f64::MIN), |(l, h), &x| (l.min(x), h.max(x)));
        let (lo_y, hi_y) = ys.iter().fold((f64::MAX, f64::MIN), |(l, h), &y| (l.min(y), h.max(y)));
        return Some(vec![lo_x as f32, lo_y as f32, hi_x as f32, hi_y as f32]);
    }
    if v.is_empty() || v.len() % 2 != 0 {
        return None;
    }
    Some(v.chunks_exact(2).flat_map(|p| {
        let (x, y) = pl.point(p[0], p[1]);
        [x as f32, y as f32]
    }).collect())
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
