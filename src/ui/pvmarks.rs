//! Marks in the preview (v9.79): drawing the highlights, underlines and strikeouts of the page, picking one with a click,
//! and the MARKUP part of the side panel (Highlight, Underline, Strikeout for the selected text; Remove mark).
//! The marks are shown on a page whose picture is the stored page (no crop, straightening or text edit).

use eframe::egui::{Color32, Painter, Pos2, Rect, Stroke, StrokeKind, Ui};

use super::chrome::{self, PanelBtn};
use super::look::Role;
use super::pvselect::point;
use crate::model::mark::{Mark, MarkKind};
use crate::model::page::Page;

/// What the person asked in the MARKUP part of the panel.
pub enum Act {
    /// Mark the selected text.
    Add(MarkKind),
    /// Take away the picked mark (its number in the page's list).
    Remove(usize),
}

/// The marks of a page.
pub fn list(page: &Page) -> &[Mark] {
    match &page.marks {
        Some(m) => m.as_slice(),
        None => &[],
    }
}

fn colour(kind: MarkKind, alpha: u8) -> Color32 {
    let [r, g, b] = kind.rgb();
    Color32::from_rgba_unmultiplied((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8, alpha)
}

/// The screen rectangle of one box of a mark. `image` = the page on screen, `rot` = the turn of the card.
fn rect_of(b: &[f32; 4], image: Rect, rot: u16) -> Rect {
    Rect::from_two_pos(point(image, rot, b[0], b[1]), point(image, rot, b[2], b[3]))
}

/// Draws the marks over the page; the picked one gets a blue frame.
pub fn draw(clip: &Painter, marks: &[Mark], picked: Option<usize>, image: Rect, rot: u16) {
    for (k, m) in marks.iter().enumerate() {
        for b in &m.boxes {
            let r = rect_of(b, image, rot);
            match m.kind {
                // yellow over the text, as the Multiply look of the exported annotation
                MarkKind::Highlight => {
                    clip.rect_filled(r, 0.0, colour(m.kind, 0x70));
                }
                MarkKind::Underline => {
                    let y = r.bottom() - 0.5;
                    clip.line_segment([Pos2::new(r.left(), y), Pos2::new(r.right(), y)], Stroke::new(1.5, colour(m.kind, 0xff)));
                }
                MarkKind::StrikeOut => {
                    let y = r.center().y;
                    clip.line_segment([Pos2::new(r.left(), y), Pos2::new(r.right(), y)], Stroke::new(1.5, colour(m.kind, 0xff)));
                }
            }
            if picked == Some(k) {
                clip.rect_stroke(r.expand(1.5), 0.0, Stroke::new(1.5, Color32::from_rgb(0x25, 0x63, 0xeb)), StrokeKind::Outside);
            }
        }
    }
}

/// The mark under `p`, the last one added when several lie there.
pub fn hit(marks: &[Mark], p: Pos2, image: Rect, rot: u16) -> Option<usize> {
    marks.iter().enumerate().rev().find(|(_, m)| m.boxes.iter().any(|b| rect_of(b, image, rot).expand(2.0).contains(p))).map(|(k, _)| k)
}

/// The MARKUP part of the side panel, from `y`. `can_add` = text is selected. Returns what the person clicked.
pub fn panel(ui: &mut Ui, panel: Rect, y: f32, can_add: bool, count: usize, picked: Option<usize>) -> Option<Act> {
    let painter = ui.painter().clone();
    let mut y = chrome::section(&painter, panel, y + 8.0, "MARKUP");
    y = chrome::note(&painter, panel, y, "Select text, then mark it. Click a mark to pick it, Delete removes it. Marks are saved in the PDF as annotations.");
    let items: Vec<PanelBtn> = MarkKind::ALL.iter().map(|k| PanelBtn { icon: None, label: k.label(), tip: k.tip(), role: Role::Secondary, enabled: can_add }).collect();
    let (clicked, below) = chrome::row_of(ui, panel, y, &items);
    let mut act = clicked.and_then(|n| MarkKind::ALL.get(n).copied()).map(Act::Add);
    y = below + 4.0;
    let (gone, below) = chrome::action(ui, panel, y, "Remove mark", "Take away the picked mark (Delete)", picked.is_some());
    if let (true, Some(k)) = (gone, picked) {
        act = Some(Act::Remove(k));
    }
    y = below;
    chrome::row(&painter, panel, y, "Marks on page", &count.to_string(), None);
    act
}
