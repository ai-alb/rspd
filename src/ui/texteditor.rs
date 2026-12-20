//! The Edit text tool of the page preview (E1, read only): the page with an outline round every text box the finder
//! found. Click a box to see its text and size. Nothing can be changed yet (E2: move, resize, rotate, delete).

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eframe::egui::{self, pos2, Color32, Id, Key, Order, Rect, Sense, Stroke, StrokeKind};

use super::glyph::Glyph;
use super::look::Role;
use super::stage::{self, Btn};
use crate::model::page::{Item, Page, PageSrc};
use crate::model::source::SourceKind;
use crate::textedit::{self, Found};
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
        Some(Self { plain: stage::plain_page(page)?, load: Arc::new(Mutex::new(Load::Idle)), picked: None })
    }
}

/// What the person did this frame.
pub enum Outcome {
    Stay,
    Close,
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
        return format!("Edit text: {} text boxes found. Click one to see it. Changing text comes next.", found.boxes.len());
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
    egui::Area::new(Id::unique("text edit area")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let (rect, bg) = ui.allocate_exact_size(screen.size(), Sense::click());
        let painter = ui.painter().clone();
        stage::backdrop(&painter, rect, fit, thumb, failed);
        let clip = painter.with_clip_rect(fit);
        let to_screen = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(pos2(fit.left() + x0 * fit.width(), fit.top() + y0 * fit.height()), pos2(fit.left() + x1 * fit.width(), fit.top() + y1 * fit.height()));

        let mut caption = note;
        if let Some(found) = &found {
            let hover = ctx.input(|i| i.pointer.hover_pos());
            // the smallest box under the pointer (boxes can lie inside each other)
            let under = hover.and_then(|p| {
                found
                    .boxes
                    .iter()
                    .enumerate()
                    .map(|(i, b)| (i, to_screen(b.x0, b.y0, b.x1, b.y1)))
                    .filter(|(_, r)| r.contains(p))
                    .min_by(|a, b| (a.1.width() * a.1.height()).total_cmp(&(b.1.width() * b.1.height())))
                    .map(|(i, _)| i)
            });
            if bg.clicked() {
                edit.picked = under;
            }
            for (i, b) in found.boxes.iter().enumerate() {
                let r = to_screen(b.x0, b.y0, b.x1, b.y1).expand(1.5);
                let colour = if b.lock.is_some() { Color32::from_rgb(0xd0, 0x80, 0x20) } else { Color32::from_rgb(0x28, 0x78, 0xff) };
                let on = edit.picked == Some(i);
                if on || under == Some(i) {
                    clip.rect_filled(r, 0.0, colour.gamma_multiply(if on { 0.22 } else { 0.12 }));
                }
                clip.rect_stroke(r, 0.0, Stroke::new(if on { 2.0 } else { 1.0 }, colour), StrokeKind::Outside);
            }
            caption = describe(found, edit.picked, plain.h);
            if found.hidden > 0 {
                caption.push_str(&format!(" {} runs of hidden text (a scan's text layer) are not shown.", found.hidden));
            }
            if found.truncated {
                caption.push_str(" This page has more text than is read: some boxes are missing.");
            }
        }
        stage::caption(&painter, screen, cap_y, caption);
        let row = [Btn { label: "Close", icon: Some(Glyph::X), tip: "Leave the text tool (Esc)", role: Role::Secondary, enabled: true }];
        if stage::button_row(ui, screen, cap_y, &row).is_some() {
            outcome = Outcome::Close;
        }
    });
    if matches!(outcome, Outcome::Stay) && ctx.input(|i| i.key_pressed(Key::Escape)) {
        outcome = Outcome::Close;
    }
    outcome
}
