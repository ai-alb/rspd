//! Writing copied objects: values, dictionaries and streams (with the shrunk scan pictures). Child of `copier.rs`.

use super::*;

impl<'a> Copier<'a> {
    pub(in crate::export) fn value(&mut self, value: MaybeRef<Object<'_>>, obj: Obj<'_>, alloc: &mut Alloc, depth: usize) {
        match value {
            MaybeRef::Ref(r) => {
                let to = self.map_ref(r, alloc);
                obj.primitive(to);
            }
            MaybeRef::NotRef(o) => self.object(&o, obj, alloc, depth),
        }
    }

    pub(super) fn object(&mut self, o: &Object<'_>, obj: Obj<'_>, alloc: &mut Alloc, depth: usize) {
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

    pub(super) fn array(&mut self, a: &Array<'_>, obj: Obj<'_>, alloc: &mut Alloc, depth: usize) {
        let mut w = obj.array();
        for item in a.raw_iter() {
            self.value(item, w.push(), alloc, depth);
        }
    }

    /// `skip_len`: leave out `/Length` (the writer sets it for a stream).
    pub(super) fn dict(&mut self, d: &Dict<'_>, obj: Obj<'_>, alloc: &mut Alloc, depth: usize, skip_len: bool) {
        let mut w = obj.dict();
        for (key, value) in d.entries() {
            // `Parent` would pull the whole page tree of the source into the output
            if &*key == b"Parent" || (skip_len && &*key == b"Length") {
                continue;
            }
            self.value(value, w.insert(Name(&key)), alloc, depth);
        }
    }

    /// The page resources `d` with the fonts added (a font group of the source is kept).
    pub(super) fn resources_with_fonts(&mut self, d: &Dict<'_>, obj: Obj<'_>, alloc: &mut Alloc, fonts: &[(&[u8], Ref)], images: &[(&[u8], Ref)], dropped: &[Vec<u8>], used: Option<&[Vec<u8>]>) {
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
    pub(super) fn dict_with_names(&mut self, d: &Dict<'_>, obj: Obj<'_>, alloc: &mut Alloc, depth: usize, images: &[(&[u8], Ref)], dropped: &[Vec<u8>], used: Option<&[Vec<u8>]>) {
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
    pub(super) fn dict_with_fonts(&mut self, d: &Dict<'_>, obj: Obj<'_>, alloc: &mut Alloc, depth: usize, fonts: &[(&[u8], Ref)]) {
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

    pub(super) fn stream(&mut self, out: &mut Sink<'_>, alloc: &mut Alloc, s: &Stream<'_>, id: Ref, key: (u32, i32)) {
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
                // the form that replaces the picture has no `OC`: a picture on a layer stays a picture
                if cfg.text && !s.dict().contains_key(b"OC") {
                    let bg_dpi = if cfg.dpi <= 150 { 100 } else { 150 };
                    if let Some(parts) = crate::export::mrc::split(pixels, *comps, *pw, *ph, w_pt, h_pt, bg_dpi, cfg.quality) {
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
                    if SHRINK_SKIP.iter().any(|x| *x == &*k) {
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
            if &*key == b"Length" || &*key == b"Parent" {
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
    let comps = crate::export::orig::colour_comps(d)? as usize;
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
fn text_scan(out: &mut Sink<'_>, alloc: &mut Alloc, id: Ref, p: &crate::export::mrc::Parts) {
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
