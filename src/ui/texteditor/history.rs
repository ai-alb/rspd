//! Undo, redo and the live picture of the text tool (v6.9, design.md "v6.9"). The page the tool shows is drawn with the
//! edits made so far, and Ctrl+Z / Ctrl+Y (and the buttons) step back and forth through what was done.

use std::sync::Weak;

use super::layers::Layers;
use super::*;
use crate::textedit::Redact;
use crate::thumbs::{bucket, Thumb};

/// Thumbnail keys of the live pictures: above the page ids, below the two high bits `stage` uses.
const LIVE_KEY: u64 = 1 << 61;
static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Steps kept.
const DEPTH: usize = 200;

/// Everything the person can change in the tool.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Snap {
    pub edits: Vec<BoxEdit>,
    pub added: Vec<NewBox>,
    pub reds: Vec<Redact>,
}

/// Histories of pages the tool was applied on (v8.0): Undo and Redo go on working when the tool is opened again on the page that Apply
/// made. A page is known by its `TextEdits` (Apply hands the very same `Arc` to the new page, and the main window's undo brings it back).
static KEPT: Mutex<Vec<(Weak<TextEdits>, Hist)>> = Mutex::new(Vec::new());
/// Pages whose history is kept.
const KEPT_MAX: usize = 8;

/// Keeps `hist` for the page that gets `edits`. Nothing to keep when the page gets no edits.
pub(super) fn keep(edits: Option<&Arc<TextEdits>>, hist: &Hist) {
    let Some(e) = edits else { return };
    let mut list = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    list.retain(|(w, _)| w.strong_count() > 0 && !std::ptr::eq(w.as_ptr(), Arc::as_ptr(e)));
    list.insert(0, (Arc::downgrade(e), hist.clone()));
    list.truncate(KEPT_MAX);
}

/// The history kept for a page with `edits`, with `base` (what the tool shows now) as its present state.
pub(super) fn kept(edits: Option<&Arc<TextEdits>>, base: Snap) -> Option<Hist> {
    let e = edits?;
    let list = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    let (_, h) = list.iter().find(|(w, _)| w.strong_count() > 0 && std::ptr::eq(w.as_ptr(), Arc::as_ptr(e)))?;
    Some(h.clone().rebased(base))
}

/// Histories of pages that Apply left with no edits at all (everything was taken back): such a page has no `TextEdits` to know it
/// by, so it is known by its place in its file, `(source id, page number)`. Without this the steps were lost, and the way back
/// was the undo of the main window.
static KEPT_PLAIN: Mutex<Vec<((u64, usize), Hist)>> = Mutex::new(Vec::new());

fn place(page: &Page) -> Option<(u64, usize)> {
    Some((page.source()?.id, page.pdf_page_no()?))
}

/// Keeps `hist` for the page `page` (as the tool read it) when Apply leaves it with no edits; with edits the entry of the place is dropped.
pub(super) fn keep_plain(page: &Page, edits: Option<&Arc<TextEdits>>, hist: &Hist) {
    let Some(at) = place(page) else { return };
    let mut list = KEPT_PLAIN.lock().unwrap_or_else(PoisonError::into_inner);
    list.retain(|(k, _)| *k != at);
    if edits.is_none() && hist.can_undo(&hist.base) {
        list.insert(0, (at, hist.clone()));
        list.truncate(KEPT_MAX);
    }
}

/// The history kept for a page with no edits, with `base` as its present state.
pub(super) fn kept_plain(page: &Page, base: Snap) -> Option<Hist> {
    let at = place(page)?;
    let list = KEPT_PLAIN.lock().unwrap_or_else(PoisonError::into_inner);
    list.iter().find(|(k, _)| *k == at).map(|(_, h)| h.clone().rebased(base))
}

/// The steps taken so far and the state they lead to.
#[derive(Clone, Default)]
pub(super) struct Hist {
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    base: Snap,
}

impl Hist {
    pub fn new(base: Snap) -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), base }
    }

    /// The oldest step back is the page as it was before any edit (v9.0): a history that lost its start (a page made by
    /// another route, steps cut off at `DEPTH`) gets that state as its first step.
    pub fn with_floor(mut self) -> Self {
        let none = Snap::default();
        if (self.base != none || !self.undo.is_empty()) && self.undo.first() != Some(&none) {
            self.undo.insert(0, none);
            if self.undo.len() > DEPTH {
                self.undo.remove(1);
            }
        }
        self
    }

    /// The same steps with `base` as the present state (the tool was opened again on the page the steps led to).
    fn rebased(mut self, base: Snap) -> Self {
        self.base = base;
        self
    }

    /// Notes a change once the pointer let go: one drag is one step. A new change drops the redo steps.
    pub fn track(&mut self, now: &Snap, busy: bool) {
        if busy || *now == self.base {
            return;
        }
        self.undo.push(std::mem::replace(&mut self.base, now.clone()));
        if self.undo.len() > DEPTH {
            // the first step (the unedited page) stays
            self.undo.remove(1.min(self.undo.len() - 1));
        }
        self.redo.clear();
    }

    pub fn can_undo(&self, now: &Snap) -> bool {
        !self.undo.is_empty() || *now != self.base
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The state before the last step (`now` is kept for redo).
    pub fn back(&mut self, now: &Snap) -> Option<Snap> {
        self.track(now, false);
        let s = self.undo.pop()?;
        self.redo.push(now.clone());
        self.base = s.clone();
        Some(s)
    }

    /// The state after the step that was taken back.
    pub fn forward(&mut self, now: &Snap) -> Option<Snap> {
        self.track(now, false);
        let s = self.redo.pop()?;
        self.undo.push(now.clone());
        self.base = s.clone();
        Some(s)
    }
}

impl TextEdit {
    pub(super) fn snap(&self) -> Snap {
        Snap { edits: self.edits.clone(), added: self.added.clone(), reds: self.reds.list.clone() }
    }

    /// Puts the tool back into state `s`. What was picked or dragged may not exist there.
    pub(super) fn restore(&mut self, s: Snap) {
        self.edits = s.edits;
        self.added = s.added;
        self.reds.list = s.reds;
        self.reds.picked = None;
        self.picked = None;
        self.pick_new = None;
        self.drag = None;
        self.drag_new = None;
        self.spin = None;
        self.grip = None;
        self.typing = None;
        self.error = None;
        self.layers = None;
    }
}

/// The page in state `now`, under a new key when it has edits.
pub(super) fn page_of(plain: &Arc<Page>, now: &Snap) -> Arc<Page> {
    match super::result(&now.edits, &now.added, &now.reds) {
        None => plain.clone(),
        Some(edits) => {
            let key = LIVE_KEY | NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            plain.with_edits(key, Some(edits)).map_or_else(|| plain.clone(), Arc::new)
        }
    }
}

/// The page in state `now` under a key never used before, with or without edits: its picture is made again, so its
/// pixels arrive (`Thumbs::hold_pixels`).
pub(super) fn fresh_page(plain: &Arc<Page>, now: &Snap) -> Arc<Page> {
    let key = LIVE_KEY | NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let edits = super::result(&now.edits, &now.added, &now.reds);
    plain.with_edits(key, edits).map_or_else(|| plain.clone(), Arc::new)
}

/// The picture of the page with the edits made so far.
#[derive(Clone)]
pub(super) struct Live {
    /// The page the picture is asked for: the plain page, or the plain page with the edits.
    page: Arc<Page>,
    /// The state `page` was made from.
    asked: Snap,
    /// Key of the last picture that was ready: it stays on the screen until the next one is.
    good: u64,
}

impl Live {
    pub fn new(plain: &Arc<Page>) -> Self {
        Self { page: plain.clone(), asked: Snap::default(), good: plain.key }
    }

    /// Asks for a new picture when the state changed. One picture is made at a time: while it is on its way the state may
    /// change many times, and only the newest one is asked for next. (A new page on every change would replace the one
    /// being made, and during a drag no picture would ever be shown.)
    pub fn update(&mut self, plain: &Arc<Page>, now: &Snap, thumbs: &mut Thumbs) {
        // taken note of here, before `page` is replaced, so the picture that has just arrived is the one kept and shown
        if thumbs.get(self.page.key).is_some() {
            self.good = self.page.key;
        }
        let coming = self.good != self.page.key && !thumbs.failed(self.page.key);
        if coming || *now == self.asked {
            return;
        }
        self.asked = now.clone();
        self.page = page_of(plain, now);
    }

    /// The picture asked for shows the state `now` (or cannot be made).
    pub fn settled(&self, now: &Snap, thumbs: &Thumbs) -> bool {
        *now == self.asked && (self.good == self.page.key || thumbs.failed(self.page.key))
    }

    /// The picture to draw, whether there is none at all, and whether the edits could not be drawn (the older picture is
    /// shown then).
    pub fn want(&mut self, ctx: &egui::Context, thumbs: &mut Thumbs, fit: Rect, layers: Option<&mut Layers>) -> (Option<Thumb>, bool, bool) {
        let key = self.page.key;
        let width = bucket(fit.width() * ctx.pixels_per_point());
        let mut pages = vec![(self.page.clone(), width)];
        let mut keep = vec![key, self.good];
        let mut pixels = Vec::new();
        if let Some(l) = layers {
            let more = l.pages(width);
            keep.extend(more.iter().map(|(p, _)| p.key));
            keep.push(l.back_key());
            pages.extend(more);
            pixels = l.pixel_keys();
        }
        thumbs.keep_many(&keep);
        thumbs.hold_pixels(&pixels);
        thumbs.want(&pages);
        if let Some(t) = thumbs.get(key) {
            self.good = key;
            return (Some(t), false, false);
        }
        let old = thumbs.get(self.good);
        if thumbs.failed(key) {
            return (old, old.is_none(), true);
        }
        (old, false, false)
    }
}
