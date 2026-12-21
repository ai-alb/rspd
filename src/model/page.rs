//! One page in the grid. A `Page` never changes; the turn and the selection live in `Item`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use super::crop::Crop;
use super::keep::Keep;
use super::mark::Marks;
use super::source::{Source, SourceKind};
use crate::textedit::TextEdits;

#[derive(Clone)]
pub enum PageSrc {
    /// Page `index` (0 based) of a PDF source.
    Pdf { source: Arc<Source>, index: usize },
    /// The one page of a picture source.
    Image { source: Arc<Source> },
    /// A blank page added by the person (html `kind: 'blank'`); `time` = when it was added.
    Blank { time: SystemTime },
}

pub struct Page {
    pub id: u64,
    /// Id of the page this one was copied from (own id for an original): the thumbnail cache is keyed by it, so
    /// copies share the picture of the original and do not render again (R31).
    pub key: u64,
    pub src: PageSrc,
    /// Size as shown before the own turn: points for a PDF page, pixels for a picture (the cropped size when `crop` is set).
    pub w: f32,
    pub h: f32,
    /// The part of a picture that is kept (a picture page only). A crop is a new page: a `Page` never changes.
    pub crop: Option<Crop>,
    /// The part of a PDF page that is kept (the rest is hidden, I12 for PDF pages); `w` and `h` are its size. A crop is a new page.
    pub keep: Option<Keep>,
    /// Turn that straightens a scanned page, in hundredths of a degree, clockwise, 0 = none (not a blank page).
    /// A picture is turned whole (same canvas size) before the crop, so a crop stays valid; a PDF page keeps its box and its
    /// content is turned about the middle. A new angle is a new page.
    pub skew: i16,
    /// What was done to the text boxes of a PDF page (move, turn, delete), `None` = the page as it is. Applied to the content
    /// stream by the export (`textedit::edited_content`). An edit is a new page, like a crop.
    pub edits: Option<Arc<TextEdits>>,
    /// Highlights, underlines and strikeouts of a PDF page (v9.79), `None` = none. They are annotations at export and do not change
    /// the picture of the page, so a change of marks keeps the thumbnail key.
    pub marks: Option<Marks>,
    /// Card badge of a PDF page (biggest picture): `(text, tooltip)` = (`JPEG \u{b7} 1.2 MB`, `Original picture: JPEG \u{b7} 800 \u{d7} 600 px \u{b7} 1.2 MB`); `Some(None)` = read, no picture.
    pub badge: OnceLock<Option<(String, String)>>,
    badge_asked: AtomicBool,
}

impl Page {
    pub fn new(id: u64, src: PageSrc, w: f32, h: f32) -> Self {
        Self { id, key: id, src, w, h, crop: None, keep: None, skew: 0, edits: None, marks: None, badge: OnceLock::new(), badge_asked: AtomicBool::new(false) }
    }

    /// A copy for a duplicated card: same source, size, thumbnail key and badge (when read already), new id.
    pub fn copy_with_id(&self, id: u64) -> Self {
        let mut copy = Self::new(id, self.src.clone(), self.w, self.h);
        copy.key = self.key;
        copy.crop = self.crop;
        copy.keep = self.keep;
        copy.skew = self.skew;
        copy.edits = self.edits.clone();
        copy.marks = self.marks.clone();
        if let Some(badge) = self.badge.get() {
            let _ = copy.badge.set(badge.clone());
            copy.badge_asked.store(true, Ordering::Relaxed);
        }
        copy
    }

    /// Size in pixels of the whole picture as shown (EXIF turn applied), `None` for a PDF page or a blank page.
    pub fn full_size(&self) -> Option<(u32, u32)> {
        match &self.src {
            PageSrc::Image { source } => match &source.kind {
                SourceKind::Image { info, .. } => Some((info.w, info.h)),
                SourceKind::Pdf { .. } => None,
            },
            _ => None,
        }
    }

    /// The part of the picture this page shows: its crop, else the whole picture. `None` for a page that is not a picture.
    pub fn region(&self) -> Option<Crop> {
        let (w, h) = self.full_size()?;
        Some(self.crop.unwrap_or(Crop { x: 0, y: 0, w, h }))
    }

    /// A new page of the same picture with `crop` kept (`None` = the whole picture), new id and own thumbnail key.
    /// `None` when this is not a picture page.
    pub fn cropped(&self, id: u64, crop: Option<Crop>) -> Option<Self> {
        let (fw, fh) = self.full_size()?;
        let (w, h) = crop.map_or((fw, fh), |c| (c.w, c.h));
        let mut page = Self::new(id, self.src.clone(), w as f32, h as f32);
        page.crop = crop;
        page.skew = self.skew;
        Some(page)
    }

    /// Size of the whole PDF page as shown: what `keep` was cut from, else `w` x `h`.
    pub fn whole_size(&self) -> (f32, f32) {
        self.keep.map_or((self.w, self.h), |k| (k.fw, k.fh))
    }

    /// A new page of the same PDF page keeping only `keep` (`None` = the whole page again), same straightening, new id and
    /// own thumbnail key. `None` unless this is a PDF page without text edits (the two do not combine yet).
    pub fn kept(&self, id: u64, keep: Option<Keep>) -> Option<Self> {
        if !matches!(self.src, PageSrc::Pdf { .. }) || self.edits.is_some() {
            return None;
        }
        let (fw, fh) = self.whole_size();
        let (w, h) = keep.map_or((fw, fh), |k| (k.w, k.h));
        let mut page = Self::new(id, self.src.clone(), w, h);
        page.keep = keep;
        page.skew = self.skew;
        page.marks = self.marks.clone();
        Some(page)
    }

    /// The straightening turn in degrees (clockwise), 0 for none.
    pub fn skew_deg(&self) -> f32 {
        f32::from(self.skew) / 100.0
    }

    /// A picture or a PDF page can be straightened, a blank page cannot.
    pub fn can_straighten(&self) -> bool {
        !matches!(self.src, PageSrc::Blank { .. })
    }

    /// A new page of the same picture (or PDF page) and crop, straightened by `skew` hundredths of a degree (0 = not turned),
    /// new id and own thumbnail key. `None` for a blank page.
    pub fn straightened(&self, id: u64, skew: i16) -> Option<Self> {
        if !self.can_straighten() {
            return None;
        }
        let mut page = Self::new(id, self.src.clone(), self.w, self.h);
        page.crop = self.crop;
        page.keep = self.keep;
        page.skew = skew;
        page.edits = self.edits.clone();
        page.marks = self.marks.clone();
        Some(page)
    }

    /// A new page of the same PDF page with its text boxes edited (`None` = the page as it is), same straightening, new id and
    /// own thumbnail key. `None` unless this is a PDF page without a crop (`keep`): the two do not combine yet, the text tool
    /// works on the whole page.
    pub fn with_edits(&self, id: u64, edits: Option<Arc<TextEdits>>) -> Option<Self> {
        if !matches!(self.src, PageSrc::Pdf { .. }) || self.keep.is_some() {
            return None;
        }
        let mut page = Self::new(id, self.src.clone(), self.w, self.h);
        page.skew = self.skew;
        page.edits = edits;
        page.marks = self.marks.clone();
        Some(page)
    }

    /// A copy of this PDF page with `marks` (`None` = none), new id, same thumbnail key (marks are not drawn in the thumbnail).
    /// `None` unless this is a PDF page.
    pub fn with_marks(&self, id: u64, marks: Option<Marks>) -> Option<Self> {
        if !matches!(self.src, PageSrc::Pdf { .. }) {
            return None;
        }
        let mut page = self.copy_with_id(id);
        page.marks = marks;
        Some(page)
    }

    /// True once, for the caller that has to read the badge.
    pub fn ask_badge(&self) -> bool {
        self.badge_asked.compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed).is_ok()
    }

    /// The file the page comes from, `None` for a blank page.
    pub fn source(&self) -> Option<&Arc<Source>> {
        match &self.src {
            PageSrc::Pdf { source, .. } | PageSrc::Image { source } => Some(source),
            PageSrc::Blank { .. } => None,
        }
    }

    /// Name for the card and the sort (html `p.name`).
    pub fn name(&self) -> &str {
        self.source().map_or("Blank page", |source| source.name.as_str())
    }

    /// Time for the sort by file time: change time of the file, for a blank page the time it was added.
    pub fn time(&self) -> Option<SystemTime> {
        match &self.src {
            PageSrc::Blank { time } => Some(*time),
            _ => self.source().and_then(|source| source.time),
        }
    }

    /// 1 based page number inside its PDF, `None` for a picture or a blank page.
    pub fn pdf_page_no(&self) -> Option<usize> {
        match &self.src {
            PageSrc::Pdf { index, .. } => Some(index + 1),
            _ => None,
        }
    }

    /// Page number for the sort tie-break (html `pageNo`: 1 for pictures and blank pages).
    pub fn page_no(&self) -> usize {
        self.pdf_page_no().unwrap_or(1)
    }
}

/// A page in the list, with what the person can change on it.
pub struct Item {
    pub page: Arc<Page>,
    /// Own turn in degrees: 0, 90, 180 or 270.
    pub rot: u16,
    pub sel: bool,
}

/// The pages of a new source, in order. `next_id` hands out page ids.
pub fn pages_of(source: &Arc<Source>, next_id: &mut u64) -> Vec<Item> {
    let mut make = |src: PageSrc, w: f32, h: f32| {
        let id = *next_id;
        *next_id += 1;
        Item { page: Arc::new(Page::new(id, src, w, h)), rot: 0, sel: false }
    };
    match &source.kind {
        SourceKind::Pdf { pages, .. } => {
            pages.iter().enumerate().map(|(index, &(w, h))| make(PageSrc::Pdf { source: source.clone(), index }, w, h)).collect()
        }
        SourceKind::Image { info, .. } => vec![make(PageSrc::Image { source: source.clone() }, info.w as f32, info.h as f32)],
    }
}
