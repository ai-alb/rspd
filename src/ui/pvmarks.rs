//! Marks in the preview (v9.79): drawing the highlights, underlines and strikeouts of the page, picking one with a click,
//! and the MARKUP part of the side panel (Highlight, Underline, Strikeout for the selected text; Remove mark).
//! The marks are shown on a page whose picture is the stored page (no crop, straightening or text edit).

use std::sync::atomic::{AtomicU8, Ordering};

use eframe::egui::{vec2, Align2, Color32, Context, Event, FontId, Id, Painter, PointerButton, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui};

use super::chrome::{self, PanelBtn};
use super::look::Role;
use super::pvselect::point;
use super::theme;
use crate::model::mark::{self, Mark, MarkKind, COLOURS};
use crate::model::page::Page;

/// What the person asked in the MARKUP part of the panel.
pub enum Act {
    /// Mark the selected text.
    Add(MarkKind),
    /// Take away the picked mark and the marks under the selected text.
    Remove,
    /// Take away every mark of the page.
    RemoveAll,
    /// One step back or forward, as in the main window.
    Undo,
    Redo,
    /// Give the picked mark another colour.
    Colour(usize, [u8; 3]),
}

/// What a drag on the page does: 0 selects text, else 1 + the place in `MarkKind::SHAPES`.
static TOOL: AtomicU8 = AtomicU8::new(0);

/// The text mark whose colours are shown: 0 = none, else 1 + the place in `MarkKind::TEXT`.
static TEXT_ON: AtomicU8 = AtomicU8::new(0);

pub fn tool() -> Option<MarkKind> {
    usize::from(TOOL.load(Ordering::Relaxed)).checked_sub(1).and_then(|n| MarkKind::SHAPES.get(n).copied())
}

/// The place in `TOOL` of the eraser (after the shapes).
const ERASER: u8 = MarkKind::SHAPES.len() as u8 + 1;
/// Reach of the eraser round the pointer, in screen points.
const REACH: f32 = 6.0;

pub fn erasing() -> bool {
    TOOL.load(Ordering::Relaxed) == ERASER
}

/// Screen place to page fractions: along the two edges of the page as it is turned.
pub(super) fn fraction(p: Pos2, image: Rect, rot: u16) -> (f32, f32) {
    let o = point(image, rot, 0.0, 0.0);
    let (x, y) = (point(image, rot, 1.0, 0.0) - o, point(image, rot, 0.0, 1.0) - o);
    ((p - o).dot(x) / x.length_sq().max(1.0), (p - o).dot(y) / y.length_sq().max(1.0))
}

/// Distance from `p` to the line from `from` to `to`.
fn distance(p: Pos2, from: Pos2, to: Pos2) -> f32 {
    let along = to - from;
    let t = ((p - from).dot(along) / along.length_sq().max(1e-6)).clamp(0.0, 1.0);
    (from + along * t - p).length()
}

/// Adds the pointer moves of this frame to a path, at least `gap` apart.
fn follow(ctx: &Context, path: &mut Vec<Pos2>, image: Rect, gap: f32) {
    ctx.input(|i| {
        for e in &i.events {
            if let Event::PointerMoved(p) = e {
                let p = image.clamp(*p);
                if path.last().is_none_or(|l| l.distance(p) >= gap) {
                    path.push(p);
                }
            }
        }
    });
}

/// Follows a freehand drag; the finished stroke when the button is let go.
fn freehand(ctx: &Context, bg: &Response, clip: &Painter, image: Rect, rot: u16) -> Option<Mark> {
    let id = Id::unique("mark stroke");
    let mut path: Vec<Pos2> = ctx.data(|d| d.get_temp(id)).unwrap_or_default();
    if path.is_empty() {
        if !bg.drag_started_by(PointerButton::Primary) {
            return None;
        }
        path.push(ctx.input(|i| i.pointer.press_origin()).filter(|p| image.contains(*p))?);
    }
    follow(ctx, &mut path, image, 1.5);
    let [r, g, b] = mark::chosen(MarkKind::Draw);
    for w in path.windows(2) {
        clip.line_segment([w[0], w[1]], Stroke::new(1.5, Color32::from_rgb(r, g, b)));
    }
    if ctx.input(|i| i.pointer.primary_down()) {
        ctx.data_mut(|d| d.insert_temp(id, path));
        return None;
    }
    ctx.data_mut(|d| d.remove::<Vec<Pos2>>(id));
    let points: Vec<(f32, f32)> = path.iter().map(|&p| fraction(p, image, rot)).collect();
    let boxes = mark::stroke(&points);
    (!boxes.is_empty()).then(|| Mark { kind: MarkKind::Draw, colour: mark::chosen(MarkKind::Draw), boxes })
}

fn eraser_id() -> Id {
    Id::unique("mark eraser")
}

/// The marks of the page without what the eraser path `path` has touched; `None` when it touched no drawing.
fn rubbed(page: &Page, path: &[Pos2], image: Rect, rot: u16) -> Option<Option<mark::Marks>> {
    // points along the whole path, so a fast move leaves no gap
    let mut spots: Vec<Pos2> = path.first().copied().into_iter().collect();
    for w in path.windows(2) {
        let parts = (w[0].distance(w[1]) / (REACH / 2.0)).ceil().clamp(1.0, 2000.0) as u32;
        spots.extend((1..=parts).map(|i| w[0] + (w[1] - w[0]) * (i as f32 / parts as f32)));
    }
    let mut area = Rect::NOTHING;
    for &s in &spots {
        area.extend_with(s);
    }
    let area = area.expand(REACH);
    mark::erased(&page.marks, |b| {
        let (from, to) = (point(image, rot, b[0], b[1]), point(image, rot, b[2], b[3]));
        area.intersects(Rect::from_two_pos(from, to)) && spots.iter().any(|&s| distance(s, from, to) <= REACH)
    })
}

/// The marks to draw: while the eraser is down, what it touched is gone already.
pub fn shown(ctx: &Context, page: &Page, image: Rect, rot: u16) -> Option<mark::Marks> {
    let path: Option<Vec<Pos2>> = ctx.data(|d| d.get_temp(eraser_id()));
    if let Some(marks) = super::pvshape::moving(ctx, page, image, rot) {
        return Some(marks);
    }
    path.and_then(|p| rubbed(page, &p, image, rot)).unwrap_or_else(|| page.marks.clone())
}

/// Follows the eraser from press to release; the marks that are left when the button is let go.
pub fn erase_drag(ctx: &Context, bg: &Response, clip: &Painter, page: &Page, image: Rect, rot: u16) -> Option<Option<mark::Marks>> {
    let at = ctx.input(|i| i.pointer.latest_pos());
    if let Some(p) = at.filter(|p| image.contains(*p)) {
        clip.circle_stroke(p, REACH, Stroke::new(1.0, theme::ACCENT));
    }
    let mut path: Vec<Pos2> = ctx.data(|d| d.get_temp(eraser_id())).unwrap_or_default();
    if path.is_empty() {
        if !(bg.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_pressed())) {
            return None;
        }
        path.push(ctx.input(|i| i.pointer.press_origin()).filter(|p| image.contains(*p))?);
    }
    follow(ctx, &mut path, image, 1.0);
    if ctx.input(|i| i.pointer.primary_down()) {
        ctx.data_mut(|d| d.insert_temp(eraser_id(), path));
        ctx.request_repaint();
        return None;
    }
    ctx.data_mut(|d| d.remove::<Vec<Pos2>>(eraser_id()));
    rubbed(page, &path, image, rot)
}

/// Follows a drag that draws a shape; the finished mark when the button is let go.
pub fn draw_drag(ctx: &Context, bg: &Response, clip: &Painter, kind: MarkKind, image: Rect, rot: u16) -> Option<Mark> {
    if kind == MarkKind::Draw {
        return freehand(ctx, bg, clip, image, rot);
    }
    let id = Id::unique("mark drag");
    if bg.drag_started_by(PointerButton::Primary) {
        if let Some(p) = ctx.input(|i| i.pointer.press_origin()).filter(|p| image.contains(*p)) {
            ctx.data_mut(|d| d.insert_temp(id, p));
        }
    }
    let from: Pos2 = ctx.data(|d| d.get_temp(id))?;
    let to = image.clamp(ctx.input(|i| i.pointer.latest_pos())?);
    if ctx.input(|i| i.pointer.primary_down()) {
        let stroke = Stroke::new(1.0, theme::ACCENT);
        if kind.is_line() {
            clip.line_segment([from, to], stroke);
        } else {
            clip.rect_stroke(Rect::from_two_pos(from, to), 0.0, stroke, StrokeKind::Middle);
        }
        return None;
    }
    ctx.data_mut(|d| d.remove::<Pos2>(id));
    let (a, b) = (fraction(from, image, rot), fraction(to, image, rot));
    ((to - from).length() > 4.0).then(|| Mark { kind, colour: mark::chosen(kind), boxes: vec![[a.0, a.1, b.0, b.1]] })
}

/// The marks of a page.
pub fn list(page: &Page) -> &[Mark] {
    match &page.marks {
        Some(m) => m.as_slice(),
        None => &[],
    }
}

fn colour(rgb: [f32; 3], alpha: u8) -> Color32 {
    let [r, g, b] = rgb;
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
                    clip.rect_filled(r, 0.0, colour(m.rgb(), 0x70));
                }
                MarkKind::Underline => {
                    let y = r.bottom() - 0.5;
                    clip.line_segment([Pos2::new(r.left(), y), Pos2::new(r.right(), y)], Stroke::new(1.5, colour(m.rgb(), 0xff)));
                }
                MarkKind::StrikeOut => {
                    let y = r.center().y;
                    clip.line_segment([Pos2::new(r.left(), y), Pos2::new(r.right(), y)], Stroke::new(1.5, colour(m.rgb(), 0xff)));
                }
                MarkKind::Rectangle => {
                    clip.rect_stroke(r, 0.0, Stroke::new(1.5, colour(m.rgb(), 0xff)), StrokeKind::Middle);
                }
                MarkKind::Oval => {
                    let at = |i: u32| {
                        let (sin, cos) = (i as f32 / 64.0 * std::f32::consts::TAU).sin_cos();
                        r.center() + vec2(cos * r.width() / 2.0, sin * r.height() / 2.0)
                    };
                    for i in 0..64 {
                        clip.line_segment([at(i), at(i + 1)], Stroke::new(1.5, colour(m.rgb(), 0xff)));
                    }
                }
                MarkKind::Squiggly => {
                    let steps = (r.width() / (r.height() * 0.2).max(2.0)).ceil().clamp(1.0, 2000.0) as u32;
                    let at = |i: u32| Pos2::new(r.left() + r.width() * i as f32 / steps as f32, r.bottom() - (i % 2) as f32 * r.height() * 0.14);
                    for i in 0..steps {
                        clip.line_segment([at(i), at(i + 1)], Stroke::new(1.2, colour(m.rgb(), 0xff)));
                    }
                }
                MarkKind::Whiteout => {
                    clip.rect_filled(r, 0.0, Color32::WHITE);
                }
                MarkKind::Draw => {
                    let ends = [point(image, rot, b[0], b[1]), point(image, rot, b[2], b[3])];
                    clip.line_segment(ends, Stroke::new(1.5, colour(m.rgb(), 0xff)));
                }
                MarkKind::Line | MarkKind::Arrow => {
                    let (from, to) = (point(image, rot, b[0], b[1]), point(image, rot, b[2], b[3]));
                    let stroke = Stroke::new(1.5, colour(m.rgb(), 0xff));
                    clip.line_segment([from, to], stroke);
                    if m.kind == MarkKind::Arrow {
                        // about the 10 pt head of the export on an A4 page
                        let along = (to - from).normalized() * (image.width().min(image.height()) / 60.0).min((to - from).length() / 2.0);
                        let (sin, cos) = (0.5, 0.866);
                        for side in [sin, -sin] {
                            let back = vec2(along.x * cos - along.y * side, along.x * side + along.y * cos);
                            clip.line_segment([to - back, to], stroke);
                        }
                    }
                }
            }
            if picked == Some(k) && m.kind != MarkKind::Draw {
                clip.rect_stroke(r.expand(1.5), 0.0, Stroke::new(1.5, Color32::from_rgb(0x25, 0x63, 0xeb)), StrokeKind::Outside);
            }
        }
        // one frame round a whole drawing, not one per segment
        if picked == Some(k) && m.kind == MarkKind::Draw {
            let all = m.boxes.iter().fold(Rect::NOTHING, |all, b| all.union(rect_of(b, image, rot)));
            clip.rect_stroke(all.expand(1.5), 0.0, Stroke::new(1.5, Color32::from_rgb(0x25, 0x63, 0xeb)), StrokeKind::Outside);
        }
    }
}

/// The mark under `p`, the last one added when several lie there.
pub fn hit(marks: &[Mark], p: Pos2, image: Rect, rot: u16) -> Option<usize> {
    let on = |m: &Mark, b: &[f32; 4]| {
        if !m.kind.keeps_order() {
            return rect_of(b, image, rot).expand(2.0).contains(p);
        }
        // near the line itself, not anywhere in the box round it
        let (from, to) = (point(image, rot, b[0], b[1]), point(image, rot, b[2], b[3]));
        distance(p, from, to) <= 5.0
    };
    marks.iter().enumerate().rev().find(|(_, m)| m.boxes.iter().any(|b| on(m, b))).map(|(k, _)| k)
}

/// What `Remove mark` and Delete take away: the text marks under the selected lines and the picked mark.
pub fn targets(marks: &[Mark], lines: &[[f32; 4]], picked: Option<usize>) -> Vec<usize> {
    let mut out = mark::touching(marks, lines);
    out.extend(picked.filter(|k| !out.contains(k)));
    out
}

/// The MARKUP part of the side panel, from `y`. `can_add` = text is selected. Returns what the person clicked.
pub fn panel(ui: &mut Ui, panel: Rect, y: f32, can_add: bool, marks: &[Mark], picked: Option<usize>, can_remove: bool, steps: (bool, bool)) -> Option<Act> {
    let painter = ui.painter().clone();
    let mut y = chrome::section(&painter, panel, y + 8.0, "MARKUP");
    y = chrome::note(&painter, panel, y, "Select text or pick a shape and drag. Remove mark: the clicked mark and those under the selection. Saved in the PDF.");
    let items: Vec<PanelBtn> = MarkKind::TEXT.iter().map(|k| PanelBtn { icon: None, label: k.label(), tip: k.tip(), role: Role::Secondary, enabled: true }).collect();
    let on = usize::from(TEXT_ON.load(Ordering::Relaxed));
    let items: Vec<PanelBtn> = items.into_iter().enumerate().map(|(n, b)| PanelBtn { role: if n + 1 == on { Role::Primary } else { Role::Secondary }, ..b }).collect();
    let (clicked, below) = chrome::row_of(ui, panel, y, &items);
    if let Some(n) = clicked {
        TEXT_ON.store(n as u8 + 1, Ordering::Relaxed);
        TOOL.store(0, Ordering::Relaxed);
        ui.ctx().request_repaint();
    }
    let mut act = clicked.filter(|_| can_add).and_then(|n| MarkKind::TEXT.get(n).copied()).map(Act::Add);
    y = below + 8.0;
    // what a drag on the page does: one button each, the chosen one highlighted
    let now = usize::from(TOOL.load(Ordering::Relaxed));
    let all: Vec<PanelBtn> = std::iter::once(("Select", "Drag selects text"))
        .chain(MarkKind::SHAPES.iter().map(|k| (k.label(), k.tip())))
        .chain(std::iter::once(("Eraser", "Drag over a drawing to rub out parts of it")))
        .enumerate()
        .map(|(n, (label, tip))| PanelBtn { icon: None, label, tip, role: if n == now { Role::Primary } else { Role::Secondary }, enabled: true })
        .collect();
    for (line, tools) in all.chunks(3).enumerate() {
        let (clicked, below) = chrome::row_of(ui, panel, y, tools);
        if let Some(n) = clicked {
            TOOL.store((line * 3 + n) as u8, Ordering::Relaxed);
            TEXT_ON.store(0, Ordering::Relaxed);
            ui.ctx().request_repaint();
        }
        y = below;
    }
    y += 8.0;
    let remove = [
        PanelBtn { icon: None, label: "Remove mark", tip: "Take away the clicked mark and the marks under the selected text (Delete)", role: Role::Secondary, enabled: can_remove },
        PanelBtn { icon: None, label: "Remove all", tip: "Take away every mark of this page. Undo brings them back", role: Role::Danger, enabled: !marks.is_empty() },
    ];
    let (clicked, below) = chrome::row_of(ui, panel, y, &remove);
    act = match clicked {
        Some(0) => Some(Act::Remove),
        Some(_) => Some(Act::RemoveAll),
        None => act,
    };
    let back = [
        PanelBtn { icon: None, label: "Undo", tip: "Take back the last change (Ctrl+Z)", role: Role::Secondary, enabled: steps.0 },
        PanelBtn { icon: None, label: "Redo", tip: "Make the change again (Ctrl+Y)", role: Role::Secondary, enabled: steps.1 },
    ];
    let (clicked, below) = chrome::row_of(ui, panel, below, &back);
    act = match clicked {
        Some(0) => Some(Act::Undo),
        Some(_) => Some(Act::Redo),
        None => act,
    };
    y = below + 8.0;
    // one row of colours, only for the mark in use: the picked one, else the chosen tool or text mark
    let text_on = usize::from(TEXT_ON.load(Ordering::Relaxed)).checked_sub(1).and_then(|n| MarkKind::TEXT.get(n).copied());
    let used = picked.and_then(|k| marks.get(k)).map(|m| m.kind).or_else(tool).or(text_on).filter(|k| *k != MarkKind::Whiteout);
    if let Some(kind) = used {
        painter.text(Pos2::new(panel.left() + 14.0, y + 9.0), Align2::LEFT_CENTER, "Colour", FontId::proportional(12.5), theme::MUTED);
        let cell = |c: u8| Rect::from_min_size(Pos2::new(panel.right() - 14.0 - f32::from(7 - c) * 22.0, y), vec2(18.0, 18.0));
        let mine = picked.filter(|k| marks.get(*k).is_some_and(|m| m.kind == kind));
        for (c, (name, [r, g, b])) in (0u8..).zip(COLOURS) {
            let hit = ui.interact(cell(c), ui.make_persistent_id(("mark colour", c)), Sense::click()).on_hover_text(name);
            painter.rect_filled(cell(c), 4.0, Color32::from_rgb(r, g, b));
            if mark::chosen(kind) == [r, g, b] {
                painter.rect_stroke(cell(c).expand(2.0), 5.0, Stroke::new(2.0, theme::ACCENT), StrokeKind::Outside);
            }
            if hit.clicked() {
                mark::choose(kind, [r, g, b]);
                act = mine.map(|k| Act::Colour(k, [r, g, b])).or(act);
                ui.ctx().request_repaint();
            }
        }
        // any other colour; the picked mark takes it when the pointer is let go, so one undo step
        let mut own = mark::chosen(kind);
        let picker = ui.put(cell(6), |ui: &mut Ui| {
            ui.spacing_mut().interact_size = vec2(18.0, 18.0);
            eframe::egui::color_picker::color_edit_button_srgb(ui, &mut own)
        });
        let waiting = Id::unique("mark own colour");
        if picker.changed() {
            mark::choose(kind, own);
            ui.data_mut(|d| d.insert_temp(waiting, true));
        }
        picker.on_hover_text("Pick any colour");
        if ui.data(|d| d.get_temp::<bool>(waiting)).is_some() && !ui.input(|i| i.pointer.any_down()) {
            ui.data_mut(|d| d.remove::<bool>(waiting));
            act = mine.map(|k| Act::Colour(k, mark::chosen(kind))).or(act);
        }
        y += 26.0;
    }
    chrome::row(&painter, panel, y, "Marks on page", &marks.len().to_string(), None);
    act
}
