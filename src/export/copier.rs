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

use super::pdf::{page_dims, resizes, Options};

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

/// Where a source page sits on a page of another size (`Options.fit_pdf`): the page box, and the matrix that takes
/// the crop box of the source, turned by the page rotation and the own turn, onto it (centred, as large as the margins
/// allow). Hypothesis proven by rendering in a sandbox (`research.md` s55b).
pub struct Place {
    w: f32,
    h: f32,
    /// The page is put on a page of another size (`Options.fit_pdf`); false = only turned about its middle (`UserUnit` stays).
    resized: bool,
    m: [f64; 6],
    /// The crop box inside the media box: x, y, width, height.
    bx: [f64; 4],
}

impl Place {
    fn point(&self, x: f64, y: f64) -> (f64, f64) {
        (self.m[0] * x + self.m[2] * y + self.m[4], self.m[1] * x + self.m[3] * y + self.m[5])
    }
}

/// `None` when the pages keep their size and are not straightened (option off, a picture-fit size, or a page without a
/// usable box). `skew` = straightening turn in degrees, clockwise, about the middle of the shown page (0 = none).
pub fn place(page: &Page<'_>, own: u16, o: &Options, skew: f32) -> Option<Place> {
    let resized = resizes(o);
    let skew = if skew.is_finite() { skew } else { 0.0 };
    if !resized && skew == 0.0 {
        return None;
    }
    let b = page.intersected_crop_box();
    let (x0, y0, bw, bh) = (b.x0, b.y0, b.width(), b.height());
    if !(bw > 0.001 && bh > 0.001 && bw < 1e7 && bh < 1e7 && x0.abs() < 1e7 && y0.abs() < 1e7) {
        return None;
    }
    let t = (degrees(page.rotation()) + i32::from(own)).rem_euclid(360);
    let (vw, vh) = if t == 90 || t == 270 { (bh, bw) } else { (bw, bh) };
    let (pw, ph, margin) = if resized { page_dims(vw as f32, vh as f32, o) } else { (vw as f32, vh as f32, 0.0) };
    let (pw, ph, margin) = (f64::from(pw), f64::from(ph), f64::from(margin));
    // the scale does not depend on `UserUnit`: it only scales the page size, which cancels out
    let k = ((pw - 2.0 * margin) / vw).min((ph - 2.0 * margin) / vh);
    if !(k > 0.0 && k.is_finite()) {
        return None;
    }
    let [a, b2, c, d, e, f] = match t {
        90 => [0.0, -1.0, 1.0, 0.0, -y0, bw + x0],
        180 => [-1.0, 0.0, 0.0, -1.0, bw + x0, bh + y0],
        270 => [0.0, 1.0, -1.0, 0.0, bh + y0, -x0],
        _ => [1.0, 0.0, 0.0, 1.0, -x0, -y0],
    };
    let mut m = [a * k, b2 * k, c * k, d * k, e * k + (pw - vw * k) / 2.0, f * k + (ph - vh * k) / 2.0];
    if skew != 0.0 {
        m = turn_about(m, f64::from(skew), pw / 2.0, ph / 2.0);
    }
    Some(Place { w: pw as f32, h: ph as f32, resized, m, bx: [x0, y0, bw, bh] })
}

/// The matrix `m` followed by a clockwise turn of `deg` degrees about (`cx`, `cy`) (PDF y points up, so clockwise is
/// `[cos, -sin, sin, cos]`).
fn turn_about(m: [f64; 6], deg: f64, cx: f64, cy: f64) -> [f64; 6] {
    let (sn, cs) = deg.to_radians().sin_cos();
    let (ex, fy) = (m[4] - cx, m[5] - cy);
    [cs * m[0] + sn * m[1], -sn * m[0] + cs * m[1], cs * m[2] + sn * m[3], -sn * m[2] + cs * m[3], cs * ex + sn * fy + cx, -sn * ex + cs * fy + cy]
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
    pub fn links(&mut self, out: &mut Sink<'_>, alloc: &mut Alloc, page: &Page<'_>, targets: &Targets, dropped: &mut usize, place: Option<&Place>) -> Vec<Ref> {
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
    pub fn page(&mut self, out: &mut Sink<'_>, alloc: &mut Alloc, page: &Page<'_>, id: Ref, parent: Ref, own: u16, annots: &[Ref], place: Option<&Place>) {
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
        let media = page.media_box();
        let crop = page.crop_box();
        let raw = page.raw();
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
                if let Some(a) = raw.get::<Array<'_>>(b"Contents") {
                    for item in a.raw_iter() {
                        self.value(item, list.push(), alloc, 1);
                    }
                } else if let Some(v) = raw.get_raw::<Object<'_>>(b"Contents") {
                    self.value(v, list.push(), alloc, 1);
                }
                list.push().primitive(post);
            }
            None => {
                if let Some(value) = raw.get_raw::<Object<'_>>(b"Contents") {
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

#[cfg(test)]
mod tests {
    use super::turn_about;

    fn at(m: [f64; 6], x: f64, y: f64) -> (f64, f64) {
        (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5])
    }

    #[test]
    fn turn_is_clockwise_about_the_middle() {
        let id = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let m = turn_about(id, 90.0, 50.0, 50.0);
        // the middle stays, the right middle goes to the bottom middle, the top middle to the right middle
        let (x, y) = at(m, 50.0, 50.0);
        assert!((x - 50.0).abs() < 1e-9 && (y - 50.0).abs() < 1e-9);
        let (x, y) = at(m, 100.0, 50.0);
        assert!((x - 50.0).abs() < 1e-9 && y.abs() < 1e-9);
        let (x, y) = at(m, 50.0, 100.0);
        assert!((x - 100.0).abs() < 1e-9 && (y - 50.0).abs() < 1e-9);
    }

    #[test]
    fn turn_follows_an_earlier_matrix() {
        // shifted by (10, 0) first, then turned 180 about (50, 50): (0, 0) -> (10, 0) -> (90, 100)
        let m = turn_about([1.0, 0.0, 0.0, 1.0, 10.0, 0.0], 180.0, 50.0, 50.0);
        let (x, y) = at(m, 0.0, 0.0);
        assert!((x - 90.0).abs() < 1e-9 && (y - 100.0).abs() < 1e-9);
    }
}
