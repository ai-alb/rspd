//! The split tool of the page preview (I12): one line across a picture cuts it into two pages, for a scan of two
//! book pages. Apply gives the card two cropped pages: the pixels outside each half are cut, nothing is only hidden.
//! On a PDF page the line is in points and each half is a `Keep` (hide or remove mode, as the crop tool).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eframe::egui::{self, pos2, Align2, Color32, CursorIcon, Id, Key, Order, Rect, Sense, Stroke, StrokeKind};

use super::glyph::Glyph;
use super::look::Role;
use super::stage::{self, Btn};
use super::theme;
use crate::model::crop::Crop;
use crate::model::keep::Keep;
use crate::model::page::{Item, Page};
use crate::thumbs::Thumbs;

/// Smallest side of a half in picture pixels.
const MIN_SIDE: f32 = 8.0;
/// How far from the line the pointer still shows the resize cursor.
const TOL: f32 = 10.0;

/// The answer of the fold finder thread: a fraction of the kept part, `None` = no clear fold.
enum Fold {
    Idle,
    Running,
    Done(Option<f32>),
}

fn lock(m: &Mutex<Fold>) -> MutexGuard<'_, Fold> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The kept part of the page in the unit of the tool (pixels of a picture, points of a PDF page).
#[derive(Clone, Copy, PartialEq, Debug)]
struct Rg {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rg {
    fn of_crop(c: Crop) -> Self {
        Self { x: c.x as f32, y: c.y as f32, w: c.w as f32, h: c.h as f32 }
    }

    fn of_keep(k: &Keep) -> Self {
        Self { x: k.x, y: k.y, w: k.w, h: k.h }
    }
}

/// The line being edited. `at` = distance in picture pixels (PDF page: points) from the left (vertical line) or top of the kept part.
#[derive(Clone)]
pub struct SplitEdit {
    /// The whole picture as a page of its own, made once when the tool opens (R40).
    full: Option<Arc<Page>>,
    /// The page is a PDF page: the line is in points, each half is a `Keep`.
    pdf: bool,
    /// PDF page: remove mode (what lies outside a half is deleted on export) instead of hide mode.
    remove: bool,
    vertical: bool,
    at: f32,
    /// The right (or lower) half becomes the earlier page.
    reverse: bool,
    holding: bool,
    fold: Arc<Mutex<Fold>>,
    note: Option<&'static str>,
}

fn axis_len(r: Rg, vertical: bool) -> f32 {
    if vertical {
        r.w
    } else {
        r.h
    }
}

/// The two pages of a split, the earlier page first.
#[derive(Clone, Copy)]
enum Cut {
    Pic(Crop, Crop),
    Pdf(Keep, Keep),
}

impl Cut {
    fn outcome(self) -> Outcome {
        match self {
            Self::Pic(a, b) => Outcome::Apply(a, b),
            Self::Pdf(a, b) => Outcome::ApplyKeep(a, b),
        }
    }
}

/// The two pages for a line `at` pixels into `region`, the earlier page first. `None` when the line is not inside.
fn parts(region: Crop, vertical: bool, at: f32, reverse: bool) -> Option<(Crop, Crop)> {
    let (a, b) = region.halves(vertical, at.round().max(0.0) as u32)?;
    Some(if reverse { (b, a) } else { (a, b) })
}

/// The two halves of a PDF page part for a line `at` points in, the earlier page first. The line is rounded to a tenth of a point.
fn parts_keep(region: Keep, vertical: bool, at: f32, reverse: bool, remove: bool) -> Option<(Keep, Keep)> {
    let (a, b) = Keep { remove, ..region }.halves(vertical, (at * 10.0).round() / 10.0)?;
    Some(if reverse { (b, a) } else { (a, b) })
}

/// The split the tool shows now: `pic` = the part of a picture page, `kept` = the part of a PDF page.
fn cut_for(edit: &SplitEdit, pic: Option<Crop>, kept: Keep) -> Option<Cut> {
    if edit.pdf {
        parts_keep(kept, edit.vertical, edit.at, edit.reverse, edit.remove).map(|(a, b)| Cut::Pdf(a, b))
    } else {
        parts(pic?, edit.vertical, edit.at, edit.reverse).map(|(a, b)| Cut::Pic(a, b))
    }
}

impl SplitEdit {
    /// Starts with the line in the middle of the kept part, across its longer side. `None` for a page that is not a picture.
    pub fn start(page: &Page) -> Option<Self> {
        let r = Rg::of_crop(page.region()?);
        let vertical = r.w >= r.h;
        Some(Self { full: Some(stage::full_page(page)?), pdf: false, remove: false, vertical, at: axis_len(r, vertical) / 2.0, reverse: false, holding: false, fold: Arc::new(Mutex::new(Fold::Idle)), note: None })
    }

    /// The tool for a PDF page without text edits: the line in the middle of the part the page keeps (else the whole page).
    /// `None` for any other page.
    pub fn start_pdf(page: &Page) -> Option<Self> {
        let full = stage::whole_page(page)?;
        let (fw, fh) = page.whole_size();
        let k = page.keep.unwrap_or_else(|| Keep::whole(fw, fh));
        let r = Rg::of_keep(&k);
        let vertical = r.w >= r.h;
        Some(Self { full: Some(full), pdf: true, remove: k.remove, vertical, at: axis_len(r, vertical) / 2.0, reverse: false, holding: false, fold: Arc::new(Mutex::new(Fold::Idle)), note: None })
    }

    fn flip(&mut self, r: Rg) {
        self.vertical = !self.vertical;
        self.at = axis_len(r, self.vertical) / 2.0;
    }

    /// Puts the line at `at` pixels, at least `MIN_SIDE` (or half the part when it is smaller) from both edges.
    fn put(&mut self, at: f32, r: Rg) {
        let len = axis_len(r, self.vertical);
        let lo = MIN_SIDE.min(len / 2.0);
        self.at = at.clamp(lo, len - lo);
    }
}

/// What the person did this frame.
pub enum Outcome {
    Stay,
    Cancel,
    /// Apply: the two parts of the picture, the earlier page first.
    Apply(Crop, Crop),
    /// Apply on a PDF page: the two parts, the earlier page first.
    ApplyKeep(Keep, Keep),
}

/// Draws the tool over the whole window for `item` (a picture page) and handles it.
pub fn show(ctx: &egui::Context, thumbs: &mut Thumbs, item: &Item, edit: &mut SplitEdit) -> Outcome {
    let page = &item.page;
    let Some(full) = edit.full.clone() else {
        return Outcome::Cancel;
    };
    // a picture: pixels as stored; a PDF page: points of the page as shown
    let (fwf, fhf, pic_region, kept_part) = if edit.pdf {
        let (w, h) = page.whole_size();
        (w, h, None, page.keep.unwrap_or_else(|| Keep::whole(w, h)))
    } else {
        let (Some((fw, fh)), Some(region)) = (page.full_size(), page.region()) else {
            return Outcome::Cancel;
        };
        (fw as f32, fh as f32, Some(region), Keep::whole(fw as f32, fh as f32))
    };
    if fwf < 1.0 || fhf < 1.0 {
        return Outcome::Cancel;
    }
    let region = pic_region.map_or_else(|| Rg::of_keep(&kept_part), Rg::of_crop);
    let screen = ctx.content_rect();
    let (fit, cap_y) = stage::layout(ctx, fwf, fhf);
    let scale = (fit.width() / fwf.max(1.0)).max(1e-6);

    let (thumb, failed) = stage::want_full(ctx, thumbs, &full, fit);

    let to_screen = |x: f32, y: f32| pos2(fit.left() + x * scale, fit.top() + y * scale);
    let kept = Rect::from_min_max(to_screen(region.x, region.y), to_screen(region.x + region.w, region.y + region.h));

    // the answer of the fold finder, once
    let answer = std::mem::replace(&mut *lock(&edit.fold), Fold::Idle);
    match answer {
        Fold::Done(Some(f)) => {
            let at = f * axis_len(region, edit.vertical);
            edit.put(at, region);
            edit.note = None;
        }
        Fold::Done(None) => edit.note = Some(" No clear fold found: put the line by hand."),
        Fold::Running => *lock(&edit.fold) = Fold::Running,
        Fold::Idle => {}
    }
    let running = matches!(*lock(&edit.fold), Fold::Running);
    let mut start_fold = false;
    let mut outcome = Outcome::Stay;
    let mut flip = false;
    let mut flip_mode = false;
    egui::Area::new(Id::unique("split area")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::click());
        let painter = ui.painter().clone();
        stage::backdrop(&painter, rect, fit, thumb, failed);

        // the line follows the pointer while it is pressed inside the kept part
        let response = ui.interact(kept.expand(TOL), ui.make_persistent_id("split zone"), Sense::click_and_drag());
        if response.drag_started() || response.clicked() {
            edit.holding = true;
        }
        if response.drag_stopped() || response.clicked() {
            // a click moves the line once, then lets go
            if let Some(p) = response.interact_pointer_pos() {
                let at = if edit.vertical { (p.x - kept.left()) / scale } else { (p.y - kept.top()) / scale };
                if edit.holding {
                    edit.put(at, region);
                }
            }
            edit.holding = false;
        } else if response.dragged() && edit.holding {
            if let Some(p) = response.interact_pointer_pos() {
                edit.put(if edit.vertical { (p.x - kept.left()) / scale } else { (p.y - kept.top()) / scale }, region);
            }
        }
        if response.hovered() || edit.holding {
            ui.ctx().set_cursor_icon(if edit.vertical { CursorIcon::ResizeHorizontal } else { CursorIcon::ResizeVertical });
        }

        // the dimmed part outside the crop, the two halves, the line
        stage::dim_outside(&painter, fit, kept);
        painter.rect(kept, 0.0, Color32::TRANSPARENT, Stroke::new(1.0, Color32::from_white_alpha(160)), StrokeKind::Inside);
        let line_at = edit.at * scale;
        let (first, second, line) = if edit.vertical {
            let x = kept.left() + line_at;
            (
                Rect::from_min_max(kept.min, pos2(x, kept.bottom())),
                Rect::from_min_max(pos2(x, kept.top()), kept.max),
                [pos2(x, kept.top()), pos2(x, kept.bottom())],
            )
        } else {
            let y = kept.top() + line_at;
            (
                Rect::from_min_max(kept.min, pos2(kept.right(), y)),
                Rect::from_min_max(pos2(kept.left(), y), kept.max),
                [pos2(kept.left(), y), pos2(kept.right(), y)],
            )
        };
        let (n_first, n_second) = if edit.reverse { ("2", "1") } else { ("1", "2") };
        for (half, n) in [(first, n_first), (second, n_second)] {
            let c = half.center();
            painter.circle_filled(c, 15.0, Color32::from_rgba_unmultiplied(14, 17, 22, 220));
            painter.text(c, Align2::CENTER_CENTER, n, theme::semibold(15.0), Color32::WHITE);
        }
        painter.line_segment(line, Stroke::new(3.0, Color32::BLACK.gamma_multiply(0.5)));
        painter.line_segment(line, Stroke::new(1.5, Color32::WHITE));

        let split = cut_for(edit, pic_region, kept_part);
        let caption = match split {
            Some(Cut::Pic(a, b)) => format!("Split: page 1 is {} \u{d7} {} px, page 2 is {} \u{d7} {} px. Press or drag to move the line.{}", a.w, a.h, b.w, b.h, edit.note.unwrap_or("")),
            Some(Cut::Pdf(a, b)) => {
                let what = if edit.remove { "Remove mode: the other half is deleted from each page when you export" } else { "Hide mode: the other half is still in the file, only hidden" };
                format!("Split: page 1 is {} \u{d7} {} pt, page 2 is {} \u{d7} {} pt. {what}. Press or drag to move the line.{}", a.w.round(), a.h.round(), b.w.round(), b.h.round(), edit.note.unwrap_or(""))
            }
            None if edit.pdf => "This page is too small to split.".to_owned(),
            None => "This picture is too small to split.".to_owned(),
        };
        stage::caption(&painter, screen, cap_y, caption);

        let (cut, first_label) = if edit.vertical {
            ("Cut: left | right", if edit.reverse { "First: right" } else { "First: left" })
        } else {
            ("Cut: top | bottom", if edit.reverse { "First: bottom" } else { "First: top" })
        };
        let apply_tip = if edit.pdf && edit.remove {
            "Cut the page in two pages (Enter). The text, pictures and lines outside each half are deleted from that page when you export. A frame or curve crossing the line stops the export: then use hide mode."
        } else if edit.pdf {
            "Cut the page in two pages (Enter). Each page only hides the other half: it is still in the file and any tool can show it again."
        } else {
            "Cut the picture in two pages (Enter). The pixels outside each half are gone from that page."
        };
        let mode_tip = if edit.remove { "Remove mode: the other half is deleted from each page. Click for hide mode" } else { "Hide mode: the other half stays in the file, hidden. Click for remove mode" };
        // (action, button): 0 line direction, 1 first page, 2 auto fold, 3 apply, 4 cancel, 5 mode
        let mut acts: Vec<u8> = vec![0, 1, 2];
        let mut row: Vec<Btn> = vec![
            Btn { label: cut, icon: None, tip: "Switch between a vertical and a horizontal line", role: Role::Secondary, enabled: true },
            Btn { label: first_label, icon: None, tip: "Which half becomes the earlier page (right to left books: the other one)", role: Role::Secondary, enabled: true },
            Btn { label: if running { "Finding\u{2026}" } else { "Auto fold" }, icon: None, tip: "Put the line on the fold between the two pages, where the scan is emptiest", role: Role::Secondary, enabled: !running },
        ];
        if edit.pdf {
            acts.push(5);
            row.push(Btn { label: if edit.remove { "Mode: Remove" } else { "Mode: Hide" }, icon: None, tip: mode_tip, role: Role::Secondary, enabled: true });
        }
        acts.push(3);
        row.push(Btn { label: "Apply", icon: Some(Glyph::Check), tip: apply_tip, role: Role::Primary, enabled: split.is_some() });
        acts.push(4);
        row.push(Btn { label: "Cancel", icon: Some(Glyph::X), tip: "Leave the split tool, nothing changes (Esc)", role: Role::Secondary, enabled: true });
        match stage::button_row(ui, screen, cap_y, &row).and_then(|i| acts.get(i).copied()) {
            Some(0) => flip = true,
            Some(1) => edit.reverse = !edit.reverse,
            Some(2) => start_fold = true,
            Some(5) => flip_mode = true,
            Some(3) => {
                if let Some(c) = split {
                    outcome = c.outcome();
                }
            }
            Some(_) => outcome = Outcome::Cancel,
            None => {}
        }
    });
    if flip {
        edit.flip(region);
        edit.note = None;
    }
    if flip_mode {
        edit.remove = !edit.remove;
    }
    if start_fold && !running {
        edit.note = None;
        *lock(&edit.fold) = Fold::Running;
        let (fold, again, target, vertical) = (edit.fold.clone(), ctx.clone(), page.clone(), edit.vertical);
        std::thread::spawn(move || {
            let found = crate::guard::run(|| crate::straighten::look_gutter(&target, vertical)).ok().flatten();
            *lock(&fold) = Fold::Done(found);
            again.request_repaint();
        });
    }
    if matches!(outcome, Outcome::Stay) {
        let (esc, enter) = ctx.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Enter)));
        if esc {
            outcome = Outcome::Cancel;
        } else if enter {
            if let Some(c) = cut_for(edit, pic_region, kept_part) {
                outcome = c.outcome();
            }
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_in_order() {
        let r = Crop { x: 10, y: 0, w: 100, h: 50 };
        let (a, b) = parts(r, true, 40.4, false).unwrap();
        assert_eq!((a, b), (Crop { x: 10, y: 0, w: 40, h: 50 }, Crop { x: 50, y: 0, w: 60, h: 50 }));
        assert_eq!(parts(r, true, 40.4, true), Some((b, a)));
        assert_eq!(parts(r, false, 0.0, false), None);
    }

    #[test]
    fn pdf_parts_in_order_with_mode() {
        let k = Keep::new(100.0, 50.0, 300.0, 350.0, 600.0, 800.0).unwrap();
        let (a, b) = parts_keep(k, true, 80.04, false, true).unwrap();
        assert_eq!((a.x, a.w, b.x, b.w), (100.0, 80.0, 180.0, 120.0));
        assert!(a.remove && b.remove);
        let (c, d) = parts_keep(k, true, 80.04, true, false).unwrap();
        assert_eq!((c, d), (Keep { remove: false, ..b }, Keep { remove: false, ..a }));
        assert_eq!(parts_keep(k, false, 0.0, false, false), None);
    }

    #[test]
    fn line_stays_inside() {
        let r = Rg { x: 0.0, y: 0.0, w: 100.0, h: 6.0 };
        let mut e = SplitEdit { full: None, pdf: false, remove: false, vertical: true, at: 50.0, reverse: false, holding: false, fold: Arc::new(Mutex::new(Fold::Idle)), note: None };
        e.put(-5.0, r);
        assert_eq!(e.at, MIN_SIDE);
        e.put(500.0, r);
        assert_eq!(e.at, 92.0);
        e.flip(r);
        assert!(!e.vertical && e.at == 3.0);
        e.put(1.0, r);
        assert_eq!(e.at, 3.0);
    }
}
