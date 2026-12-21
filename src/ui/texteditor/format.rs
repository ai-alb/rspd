//! The Format text panel of the words field (v9.68): flat sections in the side panel, a font list with room for many
//! fonts, a size field with a list as Word has it, and the mouse wheel over the font or size changes it.
//! Only egui, the theme and the button look: no page, no font files.

use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, Event, FontId, Id, Key, MouseWheelUnit, Popup, PopupCloseBehavior, Rect, Response, Sense, Stroke, StrokeKind, Ui, UiBuilder};

use crate::textedit::Align;
use crate::ui::glyph::Glyph;
use crate::ui::look::{self, Role};
use crate::ui::theme;

/// The sizes Word lists.
const SIZES: [f32; 16] = [8.0, 9.0, 10.0, 11.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 26.0, 28.0, 36.0, 48.0, 72.0];
const SIZE_MIN: f32 = 4.0;
const SIZE_MAX: f32 = 400.0;
/// Colours to pick from, and the colour picker of egui for any other.
const SWATCHES: [[u8; 3]; 6] = [[0, 0, 0], [255, 255, 255], [200, 30, 30], [30, 140, 60], [30, 80, 200], [240, 200, 30]];
/// Height of a control.
const H: f32 = 32.0;
/// Height of a row of the font and size lists.
const ROW: f32 = 28.0;

/// What the panel shows and changes.
pub(super) struct Words<'a> {
    /// All font families, A to Z: family id = index + 1.
    pub families: &'a [String],
    /// The name shown for id 0 (the PDF's own font or its stand-in).
    pub auto: &'a str,
    /// One line about the PDF's font, empty = none.
    pub note: &'a str,
    pub family: &'a mut u16,
    pub size: &'a mut f32,
    pub bold: &'a mut bool,
    pub italic: &'a mut bool,
    pub align: &'a mut Align,
    pub own: &'a mut bool,
    pub rgb: &'a mut [u8; 3],
    /// An added box: cover on or off and its colour.
    pub cover: Option<(&'a mut bool, &'a mut [u8; 3])>,
    /// A scan line: erase its old picture.
    pub erase: Option<&'a mut bool>,
}

#[derive(Default)]
pub(super) struct Out {
    pub changed: bool,
    pub done: bool,
    pub cancel: bool,
}

/// Draws the panel below `top` inside `panel`.
pub(super) fn show(ui: &mut Ui, panel: Rect, top: f32, mut w: Words) -> Out {
    let mut out = Out::default();
    let inner = Rect::from_min_max(pos2(panel.left() + 16.0, top), pos2(panel.right() - 16.0, panel.bottom() - 16.0 - H - 14.0));
    let body = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
        ui.spacing_mut().interact_size.y = H;
        let v = ui.visuals_mut();
        for (state, fill, line) in [(&mut v.widgets.inactive, theme::SURF2, theme::LINE2), (&mut v.widgets.hovered, theme::SURF3, theme::ACCENT_TEXT), (&mut v.widgets.active, theme::SURF3, theme::ACCENT)] {
            state.weak_bg_fill = fill;
            state.bg_fill = fill;
            state.bg_stroke = Stroke::new(1.0, line);
            state.corner_radius = 7.0.into();
            state.expansion = 0.0;
        }
        heading(ui, "FONT");
        out.changed |= font_box(ui, w.families, w.auto, w.family);
        out.changed |= size_row(ui, w.size);
        if !w.note.is_empty() {
            let text = egui::RichText::new(w.note).size(12.0).color(theme::MUTED);
            ui.add(egui::Label::new(text).wrap()).on_hover_text(format!("{}\nThe font name stored in the file. Find font searches the web for it.", w.note));
        }

        heading(ui, "TYPING PREVIEW");
        out.changed |= super::typed::buttons(ui);

        heading(ui, "STYLE AND ALIGNMENT");
        ui.horizontal(|ui| {
            let cells = group(ui, 2, 34.0);
            for (r, on, text, tip) in [(cells[0], &mut *w.bold, "B", "Bold"), (cells[1], &mut *w.italic, "I", "Italic")] {
                let (response, colour) = cell(ui, r, *on, tip);
                let font = if text == "B" { theme::semibold(15.0) } else { theme::regular(15.0) };
                let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, colour);
                if text == "I" {
                    job.sections[0].format.italics = true;
                }
                let galley = ui.fonts_mut(|f| f.layout_job(job));
                ui.painter().galley(r.center() - galley.size() / 2.0, galley, colour);
                if response.clicked() {
                    *on = !*on;
                    out.changed = true;
                }
            }
            ui.add_space(ui.available_width() - 3.0 * 34.0 - 6.0 - 6.0);
            let cells = group(ui, 3, 34.0);
            let all = [(Align::Left, "Lines start at the left edge of the box"), (Align::Centre, "Lines are centred in the box"), (Align::Right, "Lines end at the right edge of the box")];
            for (r, (a, tip)) in cells.into_iter().zip(all) {
                let (response, colour) = cell(ui, r, *w.align == a, tip);
                for (n, len) in [14.0_f32, 9.0, 14.0].into_iter().enumerate() {
                    let y = r.center().y - 5.0 + n as f32 * 5.0;
                    let x = match a {
                        Align::Left => r.center().x - 7.0,
                        Align::Centre => r.center().x - len / 2.0,
                        Align::Right => r.center().x + 7.0 - len,
                    };
                    ui.painter().line_segment([pos2(x, y), pos2(x + len, y)], Stroke::new(1.5, colour));
                }
                if response.clicked() {
                    *w.align = a;
                    out.changed = true;
                }
            }
        });

        heading(ui, "COLOUR");
        ui.horizontal(|ui| {
            let (auto, _) = ui.allocate_exact_size(vec2(48.0, H), Sense::hover());
            let (response, colour) = cell(ui, auto, !*w.own, "The colour the text has now (black for new text)");
            ui.painter().rect_stroke(auto, 7.0, Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);
            ui.painter().text(auto.center(), Align2::CENTER_CENTER, "Auto", theme::semibold(12.5), colour);
            if response.clicked() {
                *w.own = false;
                out.changed = true;
            }
            ui.spacing_mut().item_spacing.x = 3.0;
            for c in SWATCHES {
                let (r, response) = ui.allocate_exact_size(vec2(23.0, H), Sense::click());
                let on = *w.own && *w.rgb == c;
                ui.painter().circle(r.center(), 8.5, Color32::from_rgb(c[0], c[1], c[2]), Stroke::new(1.0, theme::LINE2));
                if on || response.hovered() {
                    ui.painter().circle_stroke(r.center(), 11.0, Stroke::new(if on { 2.0 } else { 1.0 }, theme::ACCENT_TEXT));
                }
                if response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Use this colour").clicked() {
                    (*w.rgb, *w.own) = (c, true);
                    out.changed = true;
                }
            }
            // the picker takes its size from here: as small as the swatches
            ui.spacing_mut().interact_size = vec2(24.0, 18.0);
            if ui.color_edit_button_srgb(w.rgb).on_hover_text("Any other colour").changed() {
                *w.own = true;
                out.changed = true;
            }
        });

        if let Some((cover, cover_rgb)) = w.cover.take() {
            heading(ui, "BACKGROUND");
            ui.horizontal(|ui| {
                out.changed |= ui.checkbox(cover, "Cover what is under").on_hover_text("Paints a rectangle under the text first, so old text or a scan under it is hidden (not removed from the file).").changed();
                if *cover {
                    out.changed |= ui.color_edit_button_srgb(cover_rgb).on_hover_text("Colour of the rectangle").changed();
                }
            });
            if let Some(on) = w.erase.take() {
                out.changed |= ui.checkbox(on, "Erase old picture").on_hover_text("Replaces the old picture of the line with the paper round it, in the page picture, so no old pixels stay under the new words. Text hidden under the line (an OCR layer) stays.").changed();
            }
        }
    };
    ui.scope_builder(UiBuilder::new().max_rect(inner), body);

    let half = (inner.width() - 8.0) / 2.0;
    let y = panel.bottom() - 16.0 - 38.0;
    let cancel = Rect::from_min_size(pos2(inner.left(), y), vec2(half, 38.0));
    let done = cancel.translate(vec2(half + 8.0, 0.0));
    out.cancel = look::button(ui, cancel, Role::Secondary, Some(Glyph::X), "Cancel", "Drop the change", true);
    out.done = look::button(ui, done, Role::Primary, Some(Glyph::Check), "Done", "Keep these words and this look (Esc, Ctrl+Enter, or click outside the box)", true);
    out
}

/// A small heading over a group of controls.
fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(egui::RichText::new(text).font(theme::semibold(11.0)).color(theme::MUTED));
}

/// A rounded frame of `n` square cells side by side.
fn group(ui: &mut Ui, n: usize, side: f32) -> Vec<Rect> {
    let (rect, _) = ui.allocate_exact_size(vec2(side * n as f32, H), Sense::hover());
    ui.painter().rect(rect, 7.0, theme::SURF2, Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);
    (0..n).map(|k| Rect::from_min_size(pos2(rect.left() + side * k as f32, rect.top()), vec2(side, H))).collect()
}

/// One button of a group, blue when on. Returns its response and the colour for its mark.
fn cell(ui: &mut Ui, r: Rect, on: bool, tip: &str) -> (Response, Color32) {
    let response = ui.interact(r, ui.make_persistent_id(("format cell", tip)), Sense::click());
    let hover = response.hovered();
    if on {
        ui.painter().rect_filled(r.shrink(2.0), 5.0, theme::mix(theme::ACCENT, theme::SURF2, 0.65));
    } else if hover {
        ui.painter().rect_filled(r.shrink(2.0), 5.0, theme::SURF3);
    }
    let colour = if on || hover { Color32::WHITE } else { theme::MUTED };
    (response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip), colour)
}

/// Whole wheel notches over `rect` in this frame, plus = wheel up. The scroll is used up.
fn wheel(ui: &Ui, rect: Rect, id: Id) -> i32 {
    if !ui.rect_contains_pointer(rect) {
        return 0;
    }
    let turned: f32 = ui.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                Event::MouseWheel { unit, delta, modifiers, .. } if !modifiers.command => Some(match unit {
                    MouseWheelUnit::Line | MouseWheelUnit::Page => delta.y,
                    // a touch pad: this many points are one notch
                    MouseWheelUnit::Point => delta.y / 40.0,
                }),
                _ => None,
            })
            .sum()
    });
    ui.input_mut(|i| i.smooth_scroll_delta = egui::Vec2::ZERO);
    if turned == 0.0 {
        return 0;
    }
    let left: f32 = ui.data_mut(|d| d.get_temp(id)).unwrap_or(0.0) + turned;
    let notches = left.trunc();
    ui.data_mut(|d| d.insert_temp(id, left - notches));
    notches as i32
}

/// The box of a drop-down: its text at the left, a chevron at the right.
fn drop_box(ui: &mut Ui, width: f32, text: &str, tip: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(width, H), Sense::click());
    let line = if response.hovered() { theme::ACCENT_TEXT } else { theme::LINE2 };
    ui.painter().rect(rect, 7.0, theme::SURF2, Stroke::new(1.0, line), StrokeKind::Inside);
    let clip = Rect::from_min_max(rect.min, pos2(rect.right() - 26.0, rect.bottom()));
    ui.painter().with_clip_rect(clip.intersect(ui.clip_rect())).text(pos2(rect.left() + 10.0, rect.center().y), Align2::LEFT_CENTER, text, FontId::proportional(13.5), theme::TEXT);
    chevron(ui, pos2(rect.right() - 14.0, rect.center().y));
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip)
}

fn chevron(ui: &Ui, c: egui::Pos2) {
    let s = Stroke::new(1.5, theme::MUTED);
    ui.painter().line_segment([c + vec2(-4.0, -2.0), c + vec2(0.0, 2.0)], s);
    ui.painter().line_segment([c + vec2(0.0, 2.0), c + vec2(4.0, -2.0)], s);
}

/// A row of a list: the whole width, the chosen one marked. `lit` = where the keys are.
fn list_row(ui: &mut Ui, text: &str, lit: bool, chosen: bool) -> Response {
    let (r, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    if lit || response.hovered() {
        ui.painter().rect_filled(r, 5.0, if lit { theme::mix(theme::ACCENT, theme::SURF2, 0.65) } else { theme::SURF3 });
    }
    let colour = if lit { Color32::WHITE } else if chosen { theme::ACCENT_TEXT } else { theme::TEXT };
    ui.painter().with_clip_rect(r.intersect(ui.clip_rect())).text(pos2(r.left() + 8.0, r.center().y), Align2::LEFT_CENTER, text, FontId::proportional(13.5), colour);
    response
}

/// How high a list under (or over) `anchor` may be.
fn list_room(ui: &Ui, anchor: Rect) -> f32 {
    let screen = ui.ctx().content_rect();
    (screen.bottom() - anchor.bottom()).max(anchor.top() - screen.top()) - 70.0
}

/// The font box and its list: a field that filters, then as many rows as the window has room for. Arrows move, Enter
/// picks, the wheel over the closed box takes the font before or after. True when another font was chosen.
fn font_box(ui: &mut Ui, families: &[String], auto: &str, family: &mut u16) -> bool {
    let name = |id: u16| usize::from(id).checked_sub(1).and_then(|k| families.get(k)).map_or(auto, String::as_str);
    let width = ui.available_width();
    let button = drop_box(ui, width, name(*family), "Font. Click for the list, or turn the mouse wheel here.");
    let state_id = Id::unique("text edit font filter");
    let mut chosen = false;
    let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&button));
    let notches = if open { 0 } else { wheel(ui, button.rect, state_id.with("wheel")) };
    if notches != 0 {
        let next = (i64::from(*family) - i64::from(notches)).clamp(0, families.len() as i64) as u16;
        chosen = next != *family;
        *family = next;
    }
    let room = list_room(ui, button.rect).clamp(140.0, 440.0);
    Popup::menu(&button).width(width).close_behavior(PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        ui.set_width(width - 12.0);
        let frame = ui.ctx().cumulative_frame_nr();
        // filter, highlighted row, last frame the list was drawn
        let (mut filter, mut at, last): (String, usize, u64) = ui.ctx().data_mut(|d| d.get_temp(state_id)).unwrap_or_default();
        let opened = last + 1 < frame;
        if opened {
            filter.clear();
        }
        // taken before the field sees them
        let [down, up, page_down, page_up, enter] = ui.input_mut(|i| [Key::ArrowDown, Key::ArrowUp, Key::PageDown, Key::PageUp, Key::Enter].map(|k| i.consume_key(egui::Modifiers::NONE, k)));
        ui.add_space(2.0);
        let field = ui.add(egui::TextEdit::singleline(&mut filter).hint_text("Type to find a font").margin(egui::Margin::symmetric(8, 6)).desired_width(f32::INFINITY));
        ui.add_space(4.0);
        if opened {
            field.request_focus();
        }
        let want = filter.to_lowercase();
        let found = families.iter().enumerate().filter(|(_, n)| n.to_lowercase().contains(&want)).map(|(k, _)| (k + 1) as u16);
        let ids: Vec<u16> = want.is_empty().then_some(0).into_iter().chain(found).collect();
        if opened {
            at = ids.iter().position(|id| *id == *family).unwrap_or(0);
        } else if field.changed() {
            at = 0;
        }
        let page = (room / ROW) as usize;
        if down {
            at += 1;
        }
        if page_down {
            at += page;
        }
        if up {
            at = at.saturating_sub(1);
        }
        if page_up {
            at = at.saturating_sub(page);
        }
        at = at.min(ids.len().saturating_sub(1));
        let mut pick = if enter { ids.get(at).copied() } else { None };
        ui.spacing_mut().item_spacing.y = 0.0;
        // a height of its own: inside a popup a scroll area otherwise shrinks to 64 points, two rows
        let mut area = egui::ScrollArea::vertical().min_scrolled_height(room).max_height(room).auto_shrink([false, false]);
        if opened || field.changed() || down || up || page_down || page_up {
            area = area.vertical_scroll_offset(((at as f32 + 0.5) * ROW - room / 2.0).max(0.0));
        }
        area.show_rows(ui, ROW, ids.len(), |ui, rows| {
            for n in rows {
                let Some(&id) = ids.get(n) else { break };
                if list_row(ui, name(id), n == at, id == *family).clicked() {
                    pick = Some(id);
                }
            }
        });
        if ids.is_empty() {
            ui.label("No font has that name.");
        }
        if let Some(id) = pick {
            *family = id;
            chosen = true;
            ui.close();
        }
        ui.ctx().data_mut(|d| d.insert_temp(state_id, (filter, at, frame)));
    });
    chosen
}

/// One point up or down, onto whole numbers.
fn stepped(size: f32, steps: i32) -> f32 {
    let from = match steps.signum() {
        1 => (size + 0.01).floor(),
        -1 => (size - 0.01).ceil(),
        _ => return size,
    };
    (from + steps as f32).clamp(SIZE_MIN, SIZE_MAX)
}

/// The size: a number to type or drag, its list, and smaller / larger. The wheel over the number changes it.
fn size_row(ui: &mut Ui, size: &mut f32) -> bool {
    let before = *size;
    ui.horizontal(|ui| {
        let width = ui.available_width() - 2.0 * (H + 6.0);
        let (rect, _) = ui.allocate_exact_size(vec2(width, H), Sense::hover());
        ui.painter().rect(rect, 7.0, theme::SURF2, Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);
        let number = Rect::from_min_max(rect.min, pos2(rect.right() - 28.0, rect.bottom())).shrink(2.0);
        // a child of its own: `put` on the row would move the next button over the list arrow
        let mut field = ui.new_child(UiBuilder::new().max_rect(number).layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)));
        let v = field.visuals_mut();
        for state in [&mut v.widgets.inactive, &mut v.widgets.hovered] {
            state.weak_bg_fill = Color32::TRANSPARENT;
            state.bg_stroke = Stroke::NONE;
        }
        field.add(egui::DragValue::new(size).range(SIZE_MIN..=SIZE_MAX).speed(0.2).max_decimals(1).suffix(" pt").update_while_editing(false)).on_hover_text("Letter size in points. Click to type, drag, or turn the mouse wheel.");
        let caret = Rect::from_min_max(pos2(rect.right() - 28.0, rect.top()), rect.max);
        let list = ui.interact(caret, ui.make_persistent_id("size list"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("List of sizes");
        chevron(ui, caret.center());
        let notches = wheel(ui, rect, Id::unique("text edit size wheel"));
        *size = stepped(*size, notches);
        let room = list_room(ui, rect).clamp(140.0, SIZES.len() as f32 * ROW);
        Popup::menu(&list).anchor(rect).width(width).show(|ui| {
            ui.set_width(width - 12.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().min_scrolled_height(room).max_height(room).show(ui, |ui| {
                for s in SIZES {
                    let chosen = (*size - s).abs() < 0.05;
                    if list_row(ui, &format!("{s:.0}"), false, chosen).clicked() {
                        *size = s;
                    }
                }
            });
        });
        for (text, tip, step) in [("\u{2212}", "Smaller letters", -1), ("+", "Larger letters", 1)] {
            if ui.add_sized(vec2(H, H), egui::Button::new(egui::RichText::new(text).size(16.0))).on_hover_text(tip).clicked() {
                *size = stepped(*size, step);
            }
        }
    });
    (*size - before).abs() > f32::EPSILON
}
