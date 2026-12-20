//! The Edit text tool of the page preview: the page with an outline round every text box the finder found. Click a box
//! to see its text and size, drag it to move it, Delete removes it, Apply makes the edit a new page (E2c). Resize,
//! rotate and changing the text come later (E2d, E3).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eframe::egui::{self, pos2, Color32, Id, Key, Order, Rect, Sense, Stroke, StrokeKind};

use super::glyph::Glyph;
use super::look::Role;
use super::stage::{self, Btn};
use crate::model::page::{Item, Page, PageSrc};
use crate::model::source::SourceKind;
use crate::textedit::{self, BoxEdit, Found, TextEdits};
use crate::thumbs::Thumbs;

/// The finder on its own thread.
enum Load {
    Idle,
    Running,
    Done(Arc<Found>),
    Failed(String),
}

/// What the tool knows about the open page.
#[derive(Clone)]
pub struct TextEdit {
    /// The page without its straightening angle (the boxes are read from the page as stored).
    plain: Arc<Page>,
    load: Arc<Mutex<Load>>,
    /// Index of the box the person clicked.
    picked: Option<usize>,
    /// What was done so far, per box (`BoxEdit::calls` = the box). Starts with the edits the page already has.
    edits: Vec<BoxEdit>,
    /// The box being dragged.
    drag: Option<usize>,
    /// Why the last Apply was refused.
    error: Option<String>,
}

fn lock(m: &Mutex<Load>) -> MutexGuard<'_, Load> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl TextEdit {
    /// `None` unless the page is a PDF page.
    pub fn start(page: &Page) -> Option<Self> {
        if !matches!(page.src, PageSrc::Pdf { .. }) {
            return None;
        }
        // the page as stored, without its edits: the boxes are read from it and the edits are drawn over it
        let mut plain = stage::plain_page(page)?;
        Arc::get_mut(&mut plain)?.edits = None;
        let edits = page.edits.as_ref().map(|e| e.boxes.clone()).unwrap_or_default();
        Some(Self { plain, load: Arc::new(Mutex::new(Load::Idle)), picked: None, edits, drag: None, error: None })
    }
}

fn slot(edits: &[BoxEdit], calls: &[usize]) -> Option<usize> {
    edits.iter().position(|e| e.calls == calls)
}

/// Move of a box in points (right, down).
fn shift(edits: &[BoxEdit], calls: &[usize]) -> (f64, f64) {
    slot(edits, calls).map_or((0.0, 0.0), |k| (edits[k].t[4], edits[k].t[5]))
}

fn deleted(edits: &[BoxEdit], calls: &[usize]) -> bool {
    slot(edits, calls).is_some_and(|k| !edits[k].keep)
}

fn nudge(edits: &mut Vec<BoxEdit>, calls: &[usize], dx: f64, dy: f64) {
    match slot(edits, calls) {
        Some(k) => {
            edits[k].t[4] += dx;
            edits[k].t[5] += dy;
        }
        None => edits.push(BoxEdit { calls: calls.to_vec(), t: [1.0, 0.0, 0.0, 1.0, dx, dy], keep: true }),
    }
}

fn remove_box(edits: &mut Vec<BoxEdit>, calls: &[usize]) {
    match slot(edits, calls) {
        Some(k) => edits[k].keep = false,
        None => edits.push(BoxEdit { calls: calls.to_vec(), t: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], keep: false }),
    }
}

/// The edits that change something, `None` when there are none.
fn result(edits: &[BoxEdit]) -> Option<Arc<TextEdits>> {
    let boxes: Vec<BoxEdit> = edits.iter().filter(|e| !e.keep || e.t[4].abs() > 0.01 || e.t[5].abs() > 0.01).cloned().collect();
    (!boxes.is_empty()).then(|| Arc::new(TextEdits { boxes }))
}

/// Where box `b` is drawn: its place on the page, moved by its edit.
fn box_rect(b: &textedit::TextBox, edits: &[BoxEdit], fit: Rect, w_pt: f32, h_pt: f32) -> Rect {
    let (dx, dy) = shift(edits, &b.calls);
    let (fx, fy) = (dx as f32 / w_pt.max(1.0), dy as f32 / h_pt.max(1.0));
    Rect::from_min_max(pos2(fit.left() + (b.x0 + fx) * fit.width(), fit.top() + (b.y0 + fy) * fit.height()), pos2(fit.left() + (b.x1 + fx) * fit.width(), fit.top() + (b.y1 + fy) * fit.height()))
}

/// The smallest box at `p` (boxes can lie inside each other).
fn hit(found: &Found, edits: &[BoxEdit], p: egui::Pos2, fit: Rect, w_pt: f32, h_pt: f32) -> Option<usize> {
    found
        .boxes
        .iter()
        .enumerate()
        .map(|(i, b)| (i, box_rect(b, edits, fit, w_pt, h_pt)))
        .filter(|(_, r)| r.contains(p))
        .min_by(|a, b| (a.1.width() * a.1.height()).total_cmp(&(b.1.width() * b.1.height())))
        .map(|(i, _)| i)
}

/// Checks that the edits can be written for this page (the export would stop otherwise).
fn check(page: &Page, edits: &TextEdits) -> Result<(), String> {
    let (Some(source), Some(n)) = (page.source(), page.pdf_page_no()) else { return Err("This page is not a PDF page.".to_owned()) };
    let SourceKind::Pdf { pdf, .. } = &source.kind else { return Err("This page is not a PDF page.".to_owned()) };
    let pages = pdf.pages();
    let Some(p) = pages.get(n - 1) else { return Err("The page is missing.".to_owned()) };
    match crate::guard::run(|| textedit::edited_content(p, edits)) {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(why)) => Err(why.to_owned()),
        Err(e) => Err(format!("Could not check the edit: {e}")),
    }
}

/// What the person did this frame.
pub enum Outcome {
    Stay,
    Close,
    /// Apply: the edits of the page (`None` = none, the page as it is).
    Apply(Option<Arc<TextEdits>>),
}

/// Reads the boxes of the page on a thread (a hostile page can take long or panic: `guard`).
fn begin(ctx: &egui::Context, page: &Page, load: &Arc<Mutex<Load>>) {
    *lock(load) = Load::Running;
    let (Some(source), Some(index)) = (page.source().cloned(), page.pdf_page_no().map(|n| n - 1)) else {
        *lock(load) = Load::Failed("This page is not a PDF page.".to_owned());
        return;
    };
    let (load, again) = (load.clone(), ctx.clone());
    std::thread::spawn(move || {
        let answer = crate::guard::run(|| match &source.kind {
            SourceKind::Pdf { pdf, .. } => pdf.pages().get(index).and_then(textedit::find),
            SourceKind::Image { .. } => None,
        });
        *lock(&load) = match answer {
            Ok(Some(found)) => Load::Done(Arc::new(found)),
            Ok(None) => Load::Failed("Could not read the text of this page.".to_owned()),
            Err(e) => Load::Failed(format!("Could not read the text of this page: {e}")),
        };
        again.request_repaint();
    });
}

/// One line of the caption about the picked box.
fn describe(found: &Found, picked: Option<usize>, h_pt: f32) -> String {
    let Some(b) = picked.and_then(|i| found.boxes.get(i)) else {
        return format!("Edit text: {} text boxes found. Click one to see it, drag it to move it, Delete removes it.", found.boxes.len());
    };
    let snippet: String = b.text.replace('\n', " ").chars().take(60).collect();
    let more = if b.text.chars().count() > 60 { "\u{2026}" } else { "" };
    let lock = b.lock.map(|why| format!(" Not editable: {why}.")).unwrap_or_default();
    format!("{} line{}, {:.1} pt: \u{201c}{snippet}{more}\u{201d}.{lock}", b.lines, if b.lines == 1 { "" } else { "s" }, b.size * h_pt)
}

/// Draws the tool over the whole window for `item` (a PDF page) and handles it.
pub fn show(ctx: &egui::Context, thumbs: &mut Thumbs, _item: &Item, edit: &mut TextEdit) -> Outcome {
    let plain = edit.plain.clone();
    let screen = ctx.content_rect();
    let (fit, cap_y) = stage::layout(ctx, plain.w, plain.h);
    let (thumb, failed) = stage::want_full(ctx, thumbs, &plain, fit);

    if matches!(*lock(&edit.load), Load::Idle) {
        begin(ctx, &plain, &edit.load);
    }
    let (found, note) = match &*lock(&edit.load) {
        Load::Done(f) => (Some(f.clone()), String::new()),
        Load::Failed(e) => (None, e.clone()),
        Load::Idle | Load::Running => (None, "Reading the text\u{2026}".to_owned()),
    };

    let mut outcome = Outcome::Stay;
    let mut clicked = None;
    egui::Area::new(Id::unique("text edit area")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let (rect, bg) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
        let painter = ui.painter().clone();
        stage::backdrop(&painter, rect, fit, thumb, failed);
        let clip = painter.with_clip_rect(fit);

        let mut caption = note;
        if let Some(found) = &found {
            let (w_pt, h_pt) = (plain.w, plain.h);
            let hover = ctx.input(|i| i.pointer.hover_pos());
            let under = hover.and_then(|p| hit(found, &edit.edits, p, fit, w_pt, h_pt));
            // drag: the box under the press moves with the pointer (a box that cannot be edited stays)
            if bg.drag_started() {
                let at = ctx.input(|i| i.pointer.press_origin()).and_then(|p| hit(found, &edit.edits, p, fit, w_pt, h_pt));
                edit.drag = at.filter(|&i| found.boxes.get(i).is_some_and(|b| b.lock.is_none() && !deleted(&edit.edits, &b.calls)));
                if edit.drag.is_some() {
                    edit.picked = edit.drag;
                    edit.error = None;
                }
            }
            if let (true, Some(b)) = (bg.dragged(), edit.drag.and_then(|i| found.boxes.get(i))) {
                let d = bg.drag_delta();
                nudge(&mut edit.edits, &b.calls, f64::from(d.x / fit.width().max(1.0) * w_pt), f64::from(d.y / fit.height().max(1.0) * h_pt));
            }
            if bg.drag_stopped() {
                edit.drag = None;
            }
            if bg.clicked() {
                edit.picked = under;
            }
            for (i, b) in found.boxes.iter().enumerate() {
                let r = box_rect(b, &edit.edits, fit, w_pt, h_pt).expand(1.5);
                let gone = deleted(&edit.edits, &b.calls);
                let moved = shift(&edit.edits, &b.calls) != (0.0, 0.0);
                let colour = if gone {
                    Color32::from_rgb(0xd0, 0x30, 0x30)
                } else if b.lock.is_some() {
                    Color32::from_rgb(0xd0, 0x80, 0x20)
                } else {
                    Color32::from_rgb(0x28, 0x78, 0xff)
                };
                let on = edit.picked == Some(i);
                if on || under == Some(i) {
                    clip.rect_filled(r, 0.0, colour.gamma_multiply(if on { 0.22 } else { 0.12 }));
                }
                if moved || gone {
                    // where the text was: a grey outline, and the page's picture of it stays until Apply
                    let home = box_rect(b, &[], fit, w_pt, h_pt).expand(1.5);
                    clip.rect_stroke(home, 0.0, Stroke::new(1.0, Color32::from_gray(140)), StrokeKind::Outside);
                }
                clip.rect_stroke(r, 0.0, Stroke::new(if on { 2.0 } else { 1.0 }, colour), StrokeKind::Outside);
                if gone {
                    clip.line_segment([r.left_top(), r.right_bottom()], Stroke::new(1.0, colour));
                    clip.line_segment([r.left_bottom(), r.right_top()], Stroke::new(1.0, colour));
                }
            }
            caption = describe(found, edit.picked, plain.h);
            if let Some(b) = edit.picked.and_then(|i| found.boxes.get(i)) {
                if deleted(&edit.edits, &b.calls) {
                    caption.push_str(" Deleted.");
                } else if shift(&edit.edits, &b.calls) != (0.0, 0.0) {
                    caption.push_str(" Moved.");
                }
            }
            if found.hidden > 0 {
                caption.push_str(&format!(" {} runs of hidden text (a scan's text layer) are not shown.", found.hidden));
            }
            if found.truncated {
                caption.push_str(" This page has more text than is read: some boxes are missing.");
            }
        }
        if let Some(why) = &edit.error {
            caption = why.clone();
        }
        stage::caption(&painter, screen, cap_y, caption);
        let pick = found.as_ref().and_then(|f| edit.picked.and_then(|i| f.boxes.get(i)));
        let can_edit = pick.is_some_and(|b| b.lock.is_none() && !deleted(&edit.edits, &b.calls));
        let has_edit = pick.is_some_and(|b| slot(&edit.edits, &b.calls).is_some());
        let row = [
            Btn { label: "Apply", icon: Some(Glyph::Check), tip: "Make the page with these edits (Enter). The original text stays in the file as hidden text.", role: Role::Primary, enabled: true },
            Btn { label: "Delete box", icon: None, tip: "Hide the picked text box (Delete). The text stays in the file as invisible text.", role: Role::Danger, enabled: can_edit },
            Btn { label: "Reset box", icon: None, tip: "Put the picked box back where it was", role: Role::Secondary, enabled: has_edit },
            Btn { label: "Cancel", icon: Some(Glyph::X), tip: "Leave the text tool, nothing changes (Esc)", role: Role::Secondary, enabled: true },
        ];
        clicked = stage::button_row(ui, screen, cap_y, &row);
    });
    let (enter, del, esc) = ctx.input(|i| (i.key_pressed(Key::Enter), i.key_pressed(Key::Delete), i.key_pressed(Key::Escape)));
    let pick = found.as_ref().and_then(|f| edit.picked.and_then(|i| f.boxes.get(i)));
    if clicked == Some(1) || del {
        if let Some(b) = pick.filter(|b| b.lock.is_none() && !deleted(&edit.edits, &b.calls)) {
            remove_box(&mut edit.edits, &b.calls);
        }
    }
    if clicked == Some(2) {
        if let Some(b) = pick {
            edit.edits.retain(|e| e.calls != b.calls);
        }
    }
    if clicked == Some(0) || (enter && clicked.is_none()) {
        let made = result(&edit.edits);
        // the export would stop on edits it cannot write: refuse them here, with the reason
        match made.as_ref().map_or(Ok(()), |m| check(&plain, m)) {
            Ok(()) => outcome = Outcome::Apply(made),
            Err(why) => edit.error = Some(why),
        }
    }
    if matches!(outcome, Outcome::Stay) && (clicked == Some(3) || esc) {
        outcome = Outcome::Close;
    }
    outcome
}
