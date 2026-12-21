//! The straighten tool of the page preview (deskew): the whole picture turned live by an angle, with a grid over it to
//! judge the lines of text. Apply gives the page its angle; the picture is resampled once when it is exported.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eframe::egui::{self, pos2, vec2, Color32, Id, Key, Order, Rect, Sense, Stroke, StrokeKind};

use super::glyph::Glyph;
use super::look::Role;
use super::slider;
use super::stage::{self, Btn};
use super::theme;
use crate::io::skew::{self, Skew};
use crate::model::page::{Item, Page, PageSrc};
use crate::thumbs::{Thumb, Thumbs};

/// The automatic finder on its own thread: nothing, running, or its answer waiting to be taken.
#[derive(Clone, Copy)]
enum Auto {
    Idle,
    Running,
    Done(Skew),
}

/// The angle being edited.
#[derive(Clone)]
pub struct StraightenEdit {
    /// The picture as stored, without any angle, as a page of its own (made once when the tool opens).
    plain: Option<Arc<Page>>,
    /// Degrees, clockwise.
    angle: f32,
    auto: Arc<Mutex<Auto>>,
    note: Option<&'static str>,
}

fn lock(m: &Mutex<Auto>) -> MutexGuard<'_, Auto> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl StraightenEdit {
    /// Starts at the angle the page has now. `None` for a blank page.
    pub fn start(page: &Page) -> Option<Self> {
        Some(Self { plain: Some(stage::plain_page(page)?), angle: page.skew_deg(), auto: Arc::new(Mutex::new(Auto::Idle)), note: None })
    }
}

/// What the person did this frame.
pub enum Outcome {
    Stay,
    Cancel,
    /// Apply: the angle in hundredths of a degree (0 = not turned).
    Apply(i16),
}

/// Height of the slider row between the caption and the buttons.
const SLIDER_ROW: f32 = 34.0;

/// The picture box `fit` turned clockwise by `angle` degrees about its centre (the canvas keeps its size, like the export).
fn draw_turned(painter: &egui::Painter, fit: Rect, img: Thumb, angle: f32) {
    let (s, c) = angle.to_radians().sin_cos();
    let centre = fit.center();
    let corners = [fit.left_top(), fit.right_top(), fit.right_bottom(), fit.left_bottom()];
    let uv = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
    let mut mesh = egui::Mesh::with_texture(img.tex);
    for (p, (u, v)) in corners.into_iter().zip(uv) {
        let d = p - centre;
        let pos = centre + vec2(d.x * c - d.y * s, d.x * s + d.y * c);
        mesh.vertices.push(egui::epaint::Vertex { pos, uv: pos2(u, v), color: Color32::WHITE });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(egui::Shape::mesh(mesh));
}

/// Thin lines across the picture box, to hold a line of text against.
fn draw_grid(painter: &egui::Painter, fit: Rect) {
    let stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(40, 120, 255, 110));
    let step = (fit.height() / 14.0).max(12.0);
    let mut y = fit.top() + step;
    while y < fit.bottom() {
        painter.line_segment([pos2(fit.left(), y), pos2(fit.right(), y)], stroke);
        y += step;
    }
    let mut x = fit.left() + step;
    while x < fit.right() {
        painter.line_segment([pos2(x, fit.top()), pos2(x, fit.bottom())], stroke);
        x += step;
    }
}

/// Draws the tool over the whole window for `item` (a picture page) and handles it.
pub fn show(ctx: &egui::Context, thumbs: &mut Thumbs, item: &Item, edit: &mut StraightenEdit) -> Outcome {
    let page = &item.page;
    // a picture: its pixels; a PDF page: its size in points
    let size = page.full_size().map(|(w, h)| (w as f32, h as f32)).or_else(|| matches!(page.src, PageSrc::Pdf { .. }).then_some((page.w, page.h)));
    let (Some((fw, fh)), Some(plain)) = (size, edit.plain.clone()) else {
        return Outcome::Cancel;
    };
    let screen = ctx.content_rect();
    let (fit, cap_y) = stage::layout_extra(ctx, fw, fh, SLIDER_ROW);
    let (thumb, failed) = stage::want_full(ctx, thumbs, &plain, fit);

    // the answer of the automatic finder, once
    let answer = std::mem::replace(&mut *lock(&edit.auto), Auto::Idle);
    match answer {
        Auto::Done(Skew::Turn(a)) => {
            edit.angle = a.clamp(-skew::MAX_MANUAL, skew::MAX_MANUAL);
            edit.note = None;
        }
        Auto::Done(Skew::Straight) => {
            edit.angle = 0.0;
            edit.note = Some(" The lines are straight already.");
        }
        Auto::Done(Skew::Unsure) => edit.note = Some(" No clear lines of text found: set the angle by hand."),
        Auto::Running => *lock(&edit.auto) = Auto::Running,
        Auto::Idle => {}
    }
    let running = matches!(*lock(&edit.auto), Auto::Running);

    let mut outcome = Outcome::Stay;
    let (mut start_auto, mut reset) = (false, false);
    egui::Area::new(Id::unique("straighten area")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(screen.size(), Sense::click());
        let painter = ui.painter().clone();
        match thumb {
            Some(t) => {
                painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(5, 7, 10, 224));
                painter.rect(fit, 0.0, Color32::WHITE, Stroke::new(1.0, theme::LINE2), StrokeKind::Outside);
                draw_turned(&painter.with_clip_rect(fit), fit, t, edit.angle);
            }
            None => stage::backdrop(&painter, rect, fit, None, failed),
        }
        draw_grid(&painter.with_clip_rect(fit), fit);
        let caption = format!("Straighten: turn {:+.2}\u{b0} (plus = clockwise). Move the slider until the lines of text follow the grid.{}", edit.angle, edit.note.unwrap_or(""));
        stage::caption(&painter, screen, cap_y, caption);

        let slider = Rect::from_center_size(pos2(screen.center().x, cap_y + stage::CAPTION_H + 14.0), vec2(420.0, 22.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(slider), |ui| {
            ui.horizontal(|ui| {
                slider::angle(ui, &mut edit.angle, skew::MAX_MANUAL, 340.0);
                ui.add_space(8.0);
                ui.add(egui::DragValue::new(&mut edit.angle).range(-skew::MAX_MANUAL..=skew::MAX_MANUAL).speed(0.05).fixed_decimals(2).suffix("\u{b0}"));
            });
        });

        let row = [
            Btn { label: if running { "Finding\u{2026}" } else { "Auto" }, icon: None, tip: "Find the tilt of the lines of text and set the angle (up to 5 degrees)", role: Role::Secondary, enabled: !running },
            Btn { label: "Reset", icon: None, tip: "Angle 0: the picture is not turned", role: Role::Secondary, enabled: edit.angle != 0.0 },
            Btn { label: "Apply", icon: Some(Glyph::Check), tip: "Turn the page by this angle (Enter). A picture is resampled once when you export.", role: Role::Primary, enabled: true },
            Btn { label: "Cancel", icon: Some(Glyph::X), tip: "Leave the straighten tool, nothing changes (Esc)", role: Role::Secondary, enabled: true },
        ];
        // one row lower than the caption: the slider sits between
        match stage::button_row(ui, screen, cap_y + SLIDER_ROW, &row) {
            Some(0) => start_auto = true,
            Some(1) => reset = true,
            Some(2) => outcome = Outcome::Apply(crate::straighten::centi(edit.angle)),
            Some(_) => outcome = Outcome::Cancel,
            None => {}
        }
    });
    if reset {
        edit.angle = 0.0;
        edit.note = None;
    }
    if start_auto && !running {
        edit.note = None;
        *lock(&edit.auto) = Auto::Running;
        let (auto, again) = (edit.auto.clone(), ctx.clone());
        std::thread::spawn(move || {
            let verdict = crate::guard::run(|| crate::straighten::look(&plain)).ok().flatten().unwrap_or(Skew::Unsure);
            *lock(&auto) = Auto::Done(verdict);
            again.request_repaint();
        });
    }
    if matches!(outcome, Outcome::Stay) {
        let (esc, enter) = ctx.input(|i| (i.key_pressed(Key::Escape), i.key_pressed(Key::Enter)));
        if esc {
            outcome = Outcome::Cancel;
        } else if enter {
            outcome = Outcome::Apply(crate::straighten::centi(edit.angle));
        }
    }
    outcome
}
