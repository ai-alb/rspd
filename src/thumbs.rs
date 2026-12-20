//! Thumbnails. A pool of worker threads renders PDF pages (hayro) and decodes pictures (image crate) into
//! RGBA; the UI thread turns each result into a GPU texture. The UI asks every frame for the pages it wants,
//! nearest to the view first. The queue is replaced each frame, so work for cards that scrolled away is dropped.
//! The own turn of a page is not rendered in: the grid draws the texture turned.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use eframe::egui::{self, ColorImage, TextureHandle, TextureId, TextureOptions};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{render, PixmapSettings, RenderCache, RenderSettings};
use hayro_syntax::Pdf;
use image::{DynamicImage, RgbImage};
use libjpeg_turbo_rs::{Decoder, PixelFormat, ScalingFactor};

use crate::io::imghead::{ImgInfo, ImgKind};
use crate::model::crop::Crop;
use crate::model::keep::Keep;
use crate::model::page::{Page, PageSrc};
use crate::model::source::SourceKind;

/// Thumbnail widths are rounded up to a multiple of this many pixels, so a small zoom change does not render again.
const STEP: u32 = 64;
/// No side of a rendered page is longer than this many pixels (a very tall page stays inside the u16 of the pixmap).
const MAX_SIDE: f32 = 4096.0;
/// Textures kept; the ones used longest ago go first.
const KEEP: usize = 600;
/// Results turned into textures per frame, so a burst of results does not freeze the window.
const PER_FRAME: usize = 6;

/// The width in pixels to ask for: `px` rounded up to a multiple of `STEP`.
pub fn bucket(px: f32) -> u32 {
    ((px.max(1.0) / STEP as f32).ceil() as u32).max(1) * STEP
}

struct Job {
    page: Arc<Page>,
    bucket: u32,
}

struct Done {
    id: u64,
    bucket: u32,
    /// Width, height and RGBA bytes, `None` when the page could not be rendered.
    image: Option<(u32, u32, Vec<u8>)>,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    /// Page keys a worker is busy with; removed when the UI takes the result.
    inflight: HashSet<u64>,
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
}

fn lock(m: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

enum Entry {
    Ready { tex: TextureHandle, bucket: u32, px: [u32; 2], used: u64 },
    /// Rendering failed; not tried again at this width.
    Failed { bucket: u32 },
}

/// A texture to draw and its size in pixels.
#[derive(Clone, Copy)]
pub struct Thumb {
    pub tex: TextureId,
    pub px: [u32; 2],
}

pub struct Thumbs {
    shared: Arc<Shared>,
    results: Receiver<Done>,
    entries: HashMap<u64, Entry>,
    frame: u64,
    ctx: egui::Context,
    /// Pixels of the pictures that are kept (the text tool asks for them, `keep_pixels`); `ghost.rs` cuts text out of them.
    pixels: HashMap<u64, Arc<Pixels>>,
    keep_px: bool,
}

/// A rendered picture as RGBA bytes (not premultiplied).
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

impl Thumbs {
    pub fn new(ctx: &egui::Context) -> Self {
        // one core stays free for the window
        let workers = std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(1)).clamp(1, 16);
        Self::with_workers(ctx, workers)
    }

    pub fn with_workers(ctx: &egui::Context, workers: usize) -> Self {
        let shared = Arc::new(Shared { queue: Mutex::new(Queue::default()), wake: Condvar::new() });
        let (tx, results) = channel();
        for _ in 0..workers {
            let (shared, tx, ctx) = (shared.clone(), tx.clone(), ctx.clone());
            std::thread::spawn(move || worker(&shared, &tx, &ctx));
        }
        Self { shared, results, entries: HashMap::new(), frame: 0, ctx: ctx.clone(), pixels: HashMap::new(), keep_px: false }
    }

    /// Start of a frame: takes finished results (a few per frame) and makes their textures.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        for _ in 0..PER_FRAME {
            let Ok(done) = self.results.try_recv() else {
                return;
            };
            lock(&self.shared.queue).inflight.remove(&done.id);
            let entry = match done.image {
                Some((w, h, rgba)) if w > 0 && h > 0 && rgba.len() == (w as usize) * (h as usize) * 4 => {
                    let image = ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                    let tex = self.ctx.load_texture("thumb", image, TextureOptions::LINEAR);
                    if self.keep_px {
                        self.pixels.insert(done.id, Arc::new(Pixels { w, h, rgba }));
                    }
                    Entry::Ready { tex, bucket: done.bucket, px: [w, h], used: self.frame }
                }
                // a failed larger render keeps the good smaller picture (R50); its bucket is raised, so no retry loop
                _ => match self.entries.remove(&done.id) {
                    Some(Entry::Ready { tex, px, used, .. }) => Entry::Ready { tex, bucket: done.bucket, px, used },
                    _ => Entry::Failed { bucket: done.bucket },
                },
            };
            self.entries.insert(done.id, entry);
        }
        // more results waiting: come back next frame
        self.ctx.request_repaint();
    }

    /// The texture of a page when there is one; marks it as in use.
    pub fn get(&mut self, id: u64) -> Option<Thumb> {
        match self.entries.get_mut(&id) {
            Some(Entry::Ready { tex, px, used, .. }) => {
                *used = self.frame;
                Some(Thumb { tex: tex.id(), px: *px })
            }
            _ => None,
        }
    }

    /// The text tool wants the pixels of the pictures it keeps (`on`); off drops them.
    pub fn keep_pixels(&mut self, on: bool) {
        if on && !self.keep_px {
            // the pictures made before were not kept: make them again
            self.entries.clear();
        }
        self.keep_px = on;
        if !on {
            self.pixels.clear();
        }
    }

    /// The pixels of picture `id`, when they were kept.
    pub fn pixels(&self, id: u64) -> Option<Arc<Pixels>> {
        self.pixels.get(&id).cloned()
    }

    /// True when rendering this page failed (at the width asked for last).
    pub fn failed(&self, id: u64) -> bool {
        matches!(self.entries.get(&id), Some(Entry::Failed { .. }))
    }

    /// Drops every texture but the one of page `id` (the preview holds one big picture at a time).
    pub fn keep_only(&mut self, id: u64) {
        self.entries.retain(|k, _| *k == id);
        self.pixels.retain(|k, _| *k == id);
    }

    /// Drops every texture but the ones of pages `a` and `b` (the text tool keeps the old picture until the new one is ready).
    pub fn keep_two(&mut self, a: u64, b: u64) {
        self.entries.retain(|k, _| *k == a || *k == b);
        self.pixels.retain(|k, _| *k == a || *k == b);
    }

    /// The pages wanted now with the width each needs, nearest to the view first. Replaces the queue.
    pub fn want(&mut self, wanted: &[(Arc<Page>, u32)]) {
        let mut jobs = VecDeque::new();
        {
            let mut queue = lock(&self.shared.queue);
            // copies of a page share one key (R31): one job for all of them
            let mut queued = HashSet::new();
            for (page, bucket) in wanted {
                if queue.inflight.contains(&page.key) || !queued.insert(page.key) {
                    continue;
                }
                let have = match self.entries.get(&page.key) {
                    Some(Entry::Ready { bucket: b, .. } | Entry::Failed { bucket: b }) => *b >= *bucket,
                    None => false,
                };
                if !have {
                    jobs.push_back(Job { page: page.clone(), bucket: *bucket });
                }
            }
            let any = !jobs.is_empty();
            queue.jobs = jobs;
            if any {
                self.shared.wake.notify_all();
            }
        }
        self.evict();
    }

    /// Forget all textures (the list was cleared).
    pub fn clear(&mut self) {
        self.entries.clear();
        lock(&self.shared.queue).jobs.clear();
    }

    fn evict(&mut self) {
        if self.entries.len() <= KEEP {
            return;
        }
        let mut order: Vec<(u64, u64)> = self
            .entries
            .iter()
            .filter_map(|(id, e)| match e {
                Entry::Ready { used, .. } if *used < self.frame => Some((*used, *id)),
                _ => None,
            })
            .collect();
        order.sort_unstable();
        let excess = self.entries.len() - KEEP;
        for (_, id) in order.into_iter().take(excess) {
            self.entries.remove(&id);
        }
    }
}

fn worker(shared: &Shared, tx: &Sender<Done>, ctx: &egui::Context) {
    loop {
        let job = {
            let mut queue = lock(&shared.queue);
            loop {
                if let Some(job) = queue.jobs.pop_front() {
                    queue.inflight.insert(job.page.key);
                    break job;
                }
                queue = shared.wake.wait(queue).unwrap_or_else(|e| e.into_inner());
            }
        };
        let image = make(&job.page, job.bucket);
        if tx.send(Done { id: job.page.key, bucket: job.bucket, image }).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

fn make(page: &Page, bucket: u32) -> Option<(u32, u32, Vec<u8>)> {
    crate::guard::run(|| make_thumb(page, bucket)).ok().flatten()
}

fn make_thumb(page: &Page, bucket: u32) -> Option<(u32, u32, Vec<u8>)> {
    match &page.src {
        PageSrc::Pdf { source, index } => match &source.kind {
            SourceKind::Pdf { pdf, .. } if page.edits.is_none() => pdf_thumb(pdf, *index, bucket, page.skew_deg(), page.keep.as_ref()),
            // a page with text edits is drawn from the one-page file the export would write
            SourceKind::Pdf { .. } => {
                let bytes = crate::export::onepage::bytes(page).ok()?;
                let one = Pdf::new_with_password(Arc::new(bytes), "").ok()?;
                // text edits and a crop do not combine (`Page::with_edits`), so `keep` is none here
                pdf_thumb(&one, 0, bucket, page.skew_deg(), None)
            }
            SourceKind::Image { .. } => None,
        },
        PageSrc::Image { source } => match &source.kind {
            SourceKind::Image { data, info } => image_thumb(data, info, bucket, page.skew_deg(), page.crop),
            SourceKind::Pdf { .. } => None,
        },
        PageSrc::Blank { .. } => None,
    }
}

/// The page on white, `bucket` pixels wide, only `keep` of it when a part is kept (I12), straightened by `skew` degrees (the
/// corners it uncovers are white).
fn pdf_thumb(pdf: &Pdf, index: usize, bucket: u32, skew: f32, keep: Option<&Keep>) -> Option<(u32, u32, Vec<u8>)> {
    let pages = pdf.pages();
    let page = pages.get(index)?;
    let (w, h) = page.render_dimensions();
    // also false for NaN
    if !(w >= 1.0 && h >= 1.0) {
        return None;
    }
    // the whole page is drawn, so that the part kept gets the `bucket` width (the share of the page it is)
    let part_w = keep.map_or(w, |k| w * k.w / k.fw.max(1e-6)).max(1.0);
    let scale = (bucket as f32 / part_w).min(MAX_SIDE / w.max(h));
    let cache = RenderCache::new();
    let pixmap = render(
        page,
        &cache,
        &InterpreterSettings::default(),
        &RenderSettings::default(),
        &PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE },
    );
    let (pw, ph) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    if pw == 0 || ph == 0 {
        return None;
    }
    let data = pixmap.data_as_u8_slice().to_vec();
    let (pw, ph, data) = match keep {
        Some(k) => {
            let (x, y, cw, ch) = k.px(pw, ph);
            let whole = image::RgbaImage::from_raw(pw, ph, data)?;
            let part = image::imageops::crop_imm(&whole, x, y, cw, ch).to_image();
            (part.width(), part.height(), part.into_raw())
        }
        None => (pw, ph, data),
    };
    if skew == 0.0 {
        return Some((pw, ph, data));
    }
    // opaque on white: turn the small copy
    let img = image::RgbaImage::from_raw(pw, ph, data)?;
    let img = crate::io::skew::rotate(DynamicImage::ImageRgba8(img), skew).into_rgba8();
    Some((img.width(), img.height(), img.into_raw()))
}

/// Decoded pictures in flight (R13): a worker waits while the sum of the estimates is above `DECODE_CAP`.
/// A picture bigger than the cap runs alone.
static DECODING: (Mutex<u64>, Condvar) = (Mutex::new(0), Condvar::new());
const DECODE_CAP: u64 = 1 << 30;

pub(crate) struct DecodeSlot(u64);

impl DecodeSlot {
    pub(crate) fn take(bytes: u64) -> Self {
        let (used, wake) = &DECODING;
        let mut used = used.lock().unwrap_or_else(|e| e.into_inner());
        while *used > 0 && *used + bytes > DECODE_CAP {
            used = wake.wait(used).unwrap_or_else(|e| e.into_inner());
        }
        *used += bytes;
        Self(bytes)
    }
}

impl Drop for DecodeSlot {
    fn drop(&mut self) {
        let (used, wake) = &DECODING;
        *used.lock().unwrap_or_else(|e| e.into_inner()) -= self.0;
        wake.notify_all();
    }
}

/// A JPEG decoded at 1/2, 1/4 or 1/8 size (R13), so that `shown` pixels of it (the cropped width) are `bucket` or more;
/// `None` = use the full decode (not a JPEG, no gain, or a JPEG this decoder does not take: CMYK, 12 bit, lossless, damaged).
fn scaled_jpeg(data: &[u8], info: &ImgInfo, bucket: u32, shown: u32) -> Option<DynamicImage> {
    if info.kind != ImgKind::Jpeg || bucket == 0 {
        return None;
    }
    // the first of 1/8, 2/8, 4/8 whose shown width stays at `bucket` or more
    let n = [1_u32, 2, 4].into_iter().find(|n| u64::from(shown) * u64::from(*n) >= u64::from(bucket) * 8)?;
    let decoder = Decoder::new(data).ok()?;
    let head = decoder.header();
    if head.precision != 8 || head.is_lossless || !matches!(head.components.len(), 1 | 3) {
        return None;
    }
    let (w, h) = (u64::from(head.width), u64::from(head.height));
    // progressive files keep every coefficient: about 4 bytes a pixel of the full size, baseline only the small output
    let bytes = if head.is_progressive { w * h * 4 } else { (w * h * 8) / 64 * u64::from(n * n) + (16 << 20) };
    let _slot = DecodeSlot::take(bytes);
    let image = decoder.with_scale(ScalingFactor::try_new(n, 8).ok()?).with_output_format(PixelFormat::Rgb).decode_image().ok()?;
    let (sw, sh) = (u32::try_from(image.width).ok()?, u32::try_from(image.height).ok()?);
    if image.pixel_format != PixelFormat::Rgb || sw == 0 || sh == 0 || image.data.len() != sw as usize * sh as usize * 3 {
        return None;
    }
    RgbImage::from_raw(sw, sh, image.data).map(DynamicImage::ImageRgb8)
}

/// The picture shrunk to `bucket` pixels wide as shown (never enlarged), EXIF turn applied, straightened by `skew` degrees,
/// `crop` cut out.
fn image_thumb(data: &[u8], info: &ImgInfo, bucket: u32, skew: f32, crop: Option<Crop>) -> Option<(u32, u32, Vec<u8>)> {
    if let Some(img) = scaled_jpeg(data, info, bucket, crop.map_or(info.w, |c| c.w)) {
        return finish_thumb(img, info, bucket, skew, crop);
    }
    // full decode + shrink copy: about 5 bytes a pixel; a crop turns the full picture first: about 4 more
    let _slot = DecodeSlot::take(u64::from(info.w) * u64::from(info.h) * match (crop.is_some() || skew != 0.0, info.kind == ImgKind::Avif) {
        (false, false) => 5,
        (true, false) => 9,
        // rav1d keeps its YUV frames beside the RGB copy
        (false, true) => 9,
        (true, true) => 13,
    });
    let img = crate::io::decode::load(data).ok()?;
    finish_thumb(img, info, bucket, skew, crop)
}

/// `img` (full size or already scaled) shrunk to `bucket` pixels wide as shown, EXIF turn applied, straightened by `skew`
/// degrees, `crop` cut out, as RGBA.
fn finish_thumb(mut img: DynamicImage, info: &ImgInfo, bucket: u32, skew: f32, crop: Option<Crop>) -> Option<(u32, u32, Vec<u8>)> {
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return None;
    }
    if crop.is_some() || skew != 0.0 {
        // turn first, then cut: the crop is in pixels of the picture as shown. `img` may be a scaled decode, so the crop is scaled too.
        img = crate::io::orient::apply(img, info.orient);
        let (iw, ih) = (img.width(), img.height());
        let c = crop.map_or(Crop { x: 0, y: 0, w: iw, h: ih }, |c| c.scaled((info.w, info.h), (iw, ih)));
        if skew != 0.0 {
            // shrink the whole picture so that the kept part is `bucket` wide, straighten the small copy, then cut
            if c.w > bucket {
                let k = f64::from(bucket) / f64::from(c.w);
                img = img.thumbnail(((f64::from(iw) * k).round() as u32).max(1), ((f64::from(ih) * k).round() as u32).max(1));
            }
            let (sw, sh) = (img.width(), img.height());
            img = crate::io::skew::rotate(img, skew);
            let c = c.scaled((iw, ih), (sw, sh));
            img = img.crop_imm(c.x, c.y, c.w, c.h);
        } else {
            img = img.crop_imm(c.x, c.y, c.w, c.h);
        }
        if img.width() > bucket {
            let k = f64::from(bucket) / f64::from(img.width());
            let tw = bucket.max(1);
            let th = ((f64::from(img.height()) * k).round() as u32).max(1);
            img = img.thumbnail(tw, th);
        }
        let rgba = img.to_rgba8();
        let (rw, rh) = (rgba.width(), rgba.height());
        return Some((rw, rh, rgba.into_raw()));
    }
    // width as shown: the sides swap for the EXIF turns 5 to 8
    let shown_w = if info.orient >= 5 { h } else { w };
    if shown_w > bucket {
        let k = f64::from(bucket) / f64::from(shown_w);
        let tw = ((f64::from(w) * k).round() as u32).max(1);
        let th = ((f64::from(h) * k).round() as u32).max(1);
        img = img.thumbnail(tw, th);
    }
    img = crate::io::orient::apply(img, info.orient);
    let rgba = img.to_rgba8();
    let (rw, rh) = (rgba.width(), rgba.height());
    Some((rw, rh, rgba.into_raw()))
}
