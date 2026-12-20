//! The crop tool of the page preview (I12): the whole picture with a rectangle on it. Drag an edge, a corner or the
//! inside. Apply cuts the pixels outside the rectangle: the page gets a new, smaller picture, nothing is only hidden.
//! On a PDF page (I12) the rectangle is in points and Apply, by the Mode button, hides the rest (it stays in the file),
//! deletes it from the exported file, or turns the page into a picture first (Picture mode, text lost).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eframe::egui::{self, pos2, vec2, Color32, CursorIcon, Id, Key, Order, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use super::glyph::Glyph;
use super::look::Role;
use super::stage::{self, Btn};
use super::theme;
use crate::model::crop::Crop;
use crate::model::keep::Keep;
use crate::model::page::{Item, Page};
use crate::thumbs::Thumbs;

/// How far from an edge the pointer still holds it.
const TOL: f32 = 10.0;
/// Smallest side of the rectangle in picture pixels.
const MIN_SIDE: f32 = 8.0;
const HANDLE: f32 = 9.0;
/// What the pointer holds.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Grab {
    /// One or two edges (a corner holds two).
    Edges { left: bool, top: bool, right: bool, bottom: bool },
    /// The whole rectangle.
    Move,
}

impl Grab {
    fn cursor(self) -> CursorIcon {
        match self {
            Self::Move => CursorIcon::Move,
            Self::Edges { left, top, right, bottom } => match ((left, right), (top, bottom)) {
                ((true, _), (true, _)) | ((_, true), (_, true)) => CursorIcon::ResizeNwSe,
                ((true, _), (_, true)) | ((_, true), (true, _)) => CursorIcon::ResizeNeSw,
                ((false, false), _) => CursorIcon::ResizeVertical,
                _ => CursorIcon::ResizeHorizontal,
            },
        }
    }
}

/// The answer of the auto trim thread.
enum Trim {
    Idle,
    Running,
    /// The box around the content as fractions of the picture, `None` = no clear content.
    Done(Option<[f32; 4]>),
}

fn lock(m: &Mutex<Trim>) -> MutexGuard<'_, Trim> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The rectangle being edited, in pixels of the whole picture as shown.
#[derive(Clone)]
pub struct CropEdit {
    /// The whole picture as a page of its own, made once when the tool opens (R40).
    full: Option<Arc<Page>>,
    /// The page is a PDF page: the rectangle is in points of the page as shown, the rest is only hidden.
    pdf: bool,
    /// PDF page: remove mode (what lies outside is deleted on export) instead of hide mode.
    remove: bool,
    /// PDF page: picture mode (Apply draws the page as a picture and crops the picture; the text is lost). Wins over `remove`.
    picture: bool,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    grab: Option<Grab>,
    trim: Arc<Mutex<Trim>>,
    note: Option<&'static str>,
}

/// `v` inside `lo` to `hi` (never panics, whatever the order).
fn within(v: f32, lo: f32, hi: f32) -> f32 {
    v.max(lo).min(hi.max(lo))
}

impl CropEdit {
    /// Starts on the crop the page has, else on the picture with a tenth cut off every side. `None` for a page that is not a picture.
    pub fn start(page: &Page) -> Option<Self> {
        let (fw, fh) = page.full_size()?;
        let (fw, fh) = (fw as f32, fh as f32);
        let (x0, y0, x1, y1) = match page.crop {
            Some(c) => (c.x as f32, c.y as f32, (c.x + c.w) as f32, (c.y + c.h) as f32),
            None => (fw * 0.1, fh * 0.1, fw * 0.9, fh * 0.9),
        };
        Some(Self { full: Some(stage::full_page(page)?), pdf: false, remove: false, picture: false, x0, y0, x1, y1, grab: None, trim: Arc::new(Mutex::new(Trim::Idle)), note: None })
    }

    /// The tool for a PDF page without text edits: starts on the part the page keeps, else on the page with a tenth cut off every
    /// side. `None` for any other page.
    pub fn start_pdf(page: &Page) -> Option<Self> {
        let full = stage::whole_page(page)?;
        let (fw, fh) = page.whole_size();
        let (x0, y0, x1, y1) = match page.keep {
            Some(k) => (k.x, k.y, k.x + k.w, k.y + k.h),
            None => (fw * 0.1, fh * 0.1, fw * 0.9, fh * 0.9),
        };
        Some(Self { full: Some(full), pdf: true, remove: page.keep.is_some_and(|k| k.remove), picture: false, x0, y0, x1, y1, grab: None, trim: Arc::new(Mutex::new(Trim::Idle)), note: None })
    }

    fn keep(&self, fw: f32, fh: f32) -> Option<Keep> {
        Keep::new(self.x0, self.y0, self.x1, self.y1, fw, fh).map(|k| Keep { remove: self.remove, ..k })
    }

    /// The Mode button: Hide, then Remove, then Picture, then Hide again.
    fn next_mode(&mut self) {
        if self.picture {
            self.picture = false;
            self.remove = false;
        } else if self.remove {
            self.picture = true;
            self.remove = false;
        } else {
            self.remove = true;
        }
    }

    fn whole(&mut self, fw: f32, fh: f32) {
        (self.x0, self.y0, self.x1, self.y1) = (0.0, 0.0, fw, fh);
    }

    /// The pointer moved by `d` picture pixels while holding `grab`.
    fn drag(&mut self, grab: Grab, d: Vec2, fw: f32, fh: f32) {
        let min_w = MIN_SIDE.min(fw);
        let min_h = MIN_SIDE.min(fh);
        match grab {
            Grab::Move => {
                let (w, h) = (self.x1 - self.x0, self.y1 - self.y0);
                self.x0 = within(self.x0 + d.x, 0.0, fw - w);
                self.y0 = within(self.y0 + d.y, 0.0, fh - h);
                self.x1 = self.x0 + w;
                self.y1 = self.y0 + h;
            }
            Grab::Edges { left, top, right, bottom } => {
                if left {
                    self.x0 = within(self.x0 + d.x, 0.0, self.x1 - min_w);
                }
                if right {
                    self.x1 = within(self.x1 + d.x, self.x0 + min_w, fw);
                }
                if top {
                    self.y0 = within(self.y0 + d.y, 0.0, self.y1 - min_h);
                }
                if bottom {
                    self.y1 = within(self.y1 + d.y, self.y0 + min_h, fh);
                }
            }
        }
    }

    fn crop(&self, fw: u32, fh: u32) -> Option<Crop> {
        Crop::new(self.x0, self.y0, self.x1, self.y1, fw, fh)
    }
}

/// What the person did this frame.
pub enum Outcome {
    Stay,
    Cancel,
    /// Apply: the part to keep, `None` = the whole picture (no crop).
    Apply(Option<Crop>),
    /// Apply on a PDF page: the part to keep, `None` = the whole page.
    ApplyKeep(Option<Keep>),
    /// Apply on a PDF page in Picture mode: the part to keep, `None` = the whole page; the page becomes a picture.
    ApplyPicture(Option<Keep>),
}

/// The answer of Apply on a PDF page: the part to keep in the mode the tool is in.
fn apply_pdf(edit: &CropEdit, keep: Option<Keep>) -> Outcome {
    if edit.picture {
        Outcome::ApplyPicture(keep)
    } else {
        Outcome::ApplyKeep(keep)
    }
}

/// What the pointer at `p` would hold on the rectangle `r` (screen points).
fn hit(r: Rect, p: Pos2) -> Option<Grab> {
    if !r.expand(TOL).contains(p) {
        return None;
    }
    // a side shorter than two tolerances: the nearer edge wins
    let near = |a: f32, b: f32, v: f32| -> (bool, bool) {
        let (da, db) = ((v - a).abs(), (v - b).abs());
        (da <= TOL && da <= db, db <= TOL && db < da)
    };
    let (left, right) = near(r.left(), r.right(), p.x);
    let (top, bottom) = near(r.top(), r.bottom(), p.y);
    if left || right || top || bottom {
        Some(Grab::Edges { left, top, right, bottom })
    } else if r.contains(p) {
        Some(Grab::Move)
    } else {
        None
    }
}

/// Draws the tool over the whole window for `item` (a picture page) and handles it.
pub fn show(ctx: &egui::Context, thumbs: &mut Thumbs, item: &Item, edit: &mut CropEdit) -> Outcome {
    let page = &item.page;
    let Some(full) = edit.full.clone() else {
        return Outcome::Cancel;
    };
    // a picture: pixels as stored; a PDF page: points of the page as shown
    let (fw, fh) = if edit.pdf { (0, 0) } else { page.full_size().unwrap_or((0, 0)) };
    let (fwf, fhf) = if edit.pdf { page.whole_size() } else { (fw as f32, fh as f32) };
    if fwf < 1.0 || fhf < 1.0 {
        return Outcome::Cancel;
    }
    let screen = ctx.content_rect();
    // the picture as it is stored, not turned: the crop is in its pixels
    let (fit, cap_y) = stage::layout(ctx, fwf, fhf);
    let scale = fit.width() / fwf.max(1.0);

    let (thumb, failed) = stage::want_full(ctx, thumbs, &full, fit);

    // the answer of the auto trim, once
    let answer = std::mem::replace(&mut *lock(&edit.trim), Trim::Idle);
    match answer {
        Trim::Done(Some(b)) => {
            let min_w = MIN_SIDE.min(fwf);
            let min_h = MIN_SIDE.min(fhf);
            edit.x0 = within(b[0] * fwf, 0.0, fwf - min_w);
            edit.y0 = within(b[1] * fhf, 0.0, fhf - min_h);
            edit.x1 = within(b[2] * fwf, edit.x0 + min_w, fwf);
            edit.y1 = within(b[3] * fhf, edit.y0 + min_h, fhf);
            edit.note = None;
        }
        Trim::Done(None) => edit.note = Some(" No clear content found: set the rectangle by hand."),
        Trim::Running => *lock(&edit.trim) = Trim::Running,
        Trim::Idle => {}
    }
    let running = matches!(*lock(&edit.trim), Trim::Running);
    let mut start_trim = false;
    let mut outcome = Outcome::Stay;
    egui::Area::new(Id::unique("crop area")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::click());
        let painter = ui.painter().clone();
        stage::backdrop(&painter, rect, fit, thumb, failed);

        // the rectangle: edges, corners and the inside are held by the pointer
        let zone = fit.expand(TOL);
        let response = ui.interact(zone, ui.make_persistent_id("crop zone"), Sense::drag());
        let to_screen = |x: f32, y: f32| pos2(fit.left() + x * scale, fit.top() + y * scale);
        let current = |e: &CropEdit| Rect::from_min_max(to_screen(e.x0, e.y0), to_screen(e.x1, e.y1));
        if response.drag_started() {
            edit.grab = response.interact_pointer_pos().and_then(|p| hit(current(&*edit), p));
        }
        if response.dragged() {
            if let Some(grab) = edit.grab {
                edit.drag(grab, response.drag_delta() / scale.max(1e-6), fwf, fhf);
            }
        }
        if response.drag_stopped() {
            edit.grab = None;
        }
        let r = current(&*edit);
        let holding = edit.grab.or_else(|| response.hover_pos().and_then(|p| hit(r, p)));
        if let Some(grab) = holding {
            ui.ctx().set_cursor_icon(grab.cursor());
        }

        stage::dim_outside(&painter, fit, r);
        painter.rect(r, 0.0, Color32::TRANSPARENT, Stroke::new(1.5, Color32::WHITE), StrokeKind::Inside);
        let (cx, cy) = (r.center().x, r.center().y);
        for p in [r.left_top(), pos2(cx, r.top()), r.right_top(), pos2(r.left(), cy), pos2(r.right(), cy), r.left_bottom(), pos2(cx, r.bottom()), r.right_bottom()] {
            painter.rect(Rect::from_center_size(p, vec2(HANDLE, HANDLE)), 2.0, Color32::WHITE, Stroke::new(1.0, theme::ACCENT), StrokeKind::Outside);
        }

        let (crop, keep) = if edit.pdf { (None, edit.keep(fwf, fhf)) } else { (edit.crop(fw, fh), None) };
        let caption = if edit.pdf {
            let (kw, kh) = keep.map_or((fwf, fhf), |k| (k.w, k.h));
            let what = if edit.picture {
                "Picture mode: the page becomes a picture, its text is lost, the rest is cut away"
            } else if edit.remove {
                "Remove mode: the rest is deleted from the file when you export"
            } else {
                "Hide mode: cropped area is still in the file, it is only hidden"
            };
            format!("Crop: keep {} \u{d7} {} pt of {} \u{d7} {} pt. {what}. Drag an edge, a corner or the inside.", kw.round(), kh.round(), fwf.round(), fhf.round())
        } else {
            let (cw, ch) = crop.map_or((fw, fh), |c| (c.w, c.h));
            format!("Crop: keep {cw} \u{d7} {ch} px of {fw} \u{d7} {fh}. Drag an edge, a corner or the inside.{}", edit.note.unwrap_or(""))
        };
        stage::caption(&painter, screen, cap_y, caption);
        let apply_tip = if edit.pdf && edit.picture {
            "Draw the page as a picture and keep only the rectangle of it (Enter). The text of the page is lost and everything outside the rectangle is gone. Takes a moment."
        } else if edit.pdf && edit.remove {
            "Keep only the rectangle (Enter). The text, pictures and lines outside are deleted from the file when you export. A frame or curve crossing the edge stops the export: then use hide mode."
        } else if edit.pdf {
            "Hide everything outside the rectangle (Enter). It is only hidden: the cropped area is still in the file and any tool can show it again."
        } else {
            "Cut away everything outside the rectangle (Enter). The pixels outside are gone from the page."
        };
        let trim_tip = if edit.pdf { "Auto trim works on pictures only" } else { "Put the rectangle around the text or picture on the page and leave out dark scanner edges" };

        let mode_tip = if edit.picture {
            "Picture mode: the page becomes a picture and the picture is cropped (text lost). Click for hide mode"
        } else if edit.remove {
            "Remove mode: the part outside is deleted from the file. Click for picture mode"
        } else {
            "Hide mode: the part outside stays in the file, hidden. Click for remove mode"
        };
        let mode_label = if edit.picture {
            "Mode: Picture"
        } else if edit.remove {
            "Mode: Remove"
        } else {
            "Mode: Hide"
        };
        // (action, button): 0 apply, 1 auto trim, 2 whole, 3 cancel, 4 mode
        let mut acts: Vec<u8> = vec![0];
        let mut btns: Vec<Btn> = vec![Btn { label: "Apply", icon: Some(Glyph::Check), tip: apply_tip, role: Role::Primary, enabled: true }];
        if edit.pdf {
            acts.push(4);
            btns.push(Btn { label: mode_label, icon: None, tip: mode_tip, role: Role::Secondary, enabled: true });
        } else {
            acts.push(1);
            btns.push(Btn { label: if running { "Finding\u{2026}" } else { "Auto trim" }, icon: None, tip: trim_tip, role: Role::Secondary, enabled: !running });
        }
        acts.push(2);
        btns.push(Btn { label: if edit.pdf { "Whole page" } else { "Whole picture" }, icon: None, tip: "Put the rectangle on the whole page; Apply then removes the crop", role: Role::Secondary, enabled: true });
        acts.push(3);
        btns.push(Btn { label: "Cancel", icon: Some(Glyph::X), tip: "Leave the crop tool, nothing changes (Esc)", role: Role::Secondary, enabled: true });
        match stage::button_row(ui, screen, cap_y, &btns).and_then(|i| acts.get(i).copied()) {
            Some(0) => outcome = if edit.pdf { apply_pdf(edit, keep) } else { Outcome::Apply(crop) },
            Some(1) => start_trim = true,
            Some(2) => edit.whole(fwf, fhf),
            Some(4) => edit.next_mode(),
            Some(_) => outcome = Outcome::Cancel,
            None => {}
        }
    });
    if start_trim && !running {
        edit.note = None;
        *lock(&edit.trim) = Trim::Running;
        let (trim, again, target) = (edit.trim.clone(), ctx.clone(), page.clone());
        std::thread::spawn(move || {
            let found = crate::guard::run(|| crate::straighten::look_content(&target)).ok().flatten();
            *lock(&trim) = Trim::Done(found);
            again.request_repaint();
        });
    }
    if matches!(outcome, Outcome::Stay) {
        let (esc, enter) = ctx.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Enter)));
        if esc {
            outcome = Outcome::Cancel;
        } else if enter {
            outcome = if edit.pdf { apply_pdf(edit, edit.keep(fwf, fhf)) } else { Outcome::Apply(edit.crop(fw, fh)) };
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect() -> Rect {
        Rect::from_min_max(pos2(100.0, 100.0), pos2(300.0, 200.0))
    }

    #[test]
    fn hit_edges_corners_inside() {
        assert_eq!(hit(rect(), pos2(100.0, 150.0)), Some(Grab::Edges { left: true, top: false, right: false, bottom: false }));
        assert_eq!(hit(rect(), pos2(300.0, 200.0)), Some(Grab::Edges { left: false, top: false, right: true, bottom: true }));
        assert_eq!(hit(rect(), pos2(200.0, 150.0)), Some(Grab::Move));
        assert_eq!(hit(rect(), pos2(400.0, 150.0)), None);
    }

    #[test]
    fn mode_button_goes_round_all_three() {
        let mut e = CropEdit { full: None, pdf: true, remove: false, picture: false, x0: 0.0, y0: 0.0, x1: 10.0, y1: 10.0, grab: None, trim: Arc::new(Mutex::new(Trim::Idle)), note: None };
        e.next_mode();
        assert!(e.remove && !e.picture);
        e.next_mode();
        assert!(e.picture && !e.remove);
        e.next_mode();
        assert!(!e.picture && !e.remove);
    }

    #[test]
    fn drag_stays_inside_and_keeps_size() {
        let mut e = CropEdit { full: None, pdf: false, remove: false, picture: false, x0: 10.0, y0: 10.0, x1: 60.0, y1: 40.0, grab: None, trim: Arc::new(Mutex::new(Trim::Idle)), note: None };
        e.drag(Grab::Move, vec2(1000.0, 1000.0), 100.0, 80.0);
        assert_eq!((e.x0, e.y0, e.x1, e.y1), (50.0, 50.0, 100.0, 80.0));
        e.drag(Grab::Edges { left: true, top: false, right: false, bottom: false }, vec2(1000.0, 0.0), 100.0, 80.0);
        assert!(e.x1 - e.x0 >= MIN_SIDE - 1e-3 && e.x0 <= e.x1);
        e.drag(Grab::Edges { left: false, top: false, right: true, bottom: true }, vec2(-1000.0, -1000.0), 100.0, 80.0);
        assert!(e.x1 - e.x0 >= MIN_SIDE - 1e-3 && e.y1 - e.y0 >= MIN_SIDE - 1e-3);
    }
}
