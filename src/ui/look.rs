//! One look for all buttons: three roles, one rule for rest, hover, pressed and disabled.
//! Primary = solid blue, one per card. Secondary = neutral box.
//! Danger = red, removes or resets.

use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, CursorIcon, Layout, Margin, Rect, Sense, Stroke, StrokeKind};

use super::{glyph, theme};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Primary,
    Secondary,
    Danger,
    /// Yellow outline (html `#helpMenu>summary{--k:var(--warn)}`).
    Warn,
}

#[derive(Clone, Copy)]
enum State {
    Rest = 0,
    Hover = 1,
    Pressed = 2,
}

/// Height of a button (html `.sm`).
pub const HEIGHT: f32 = 36.0;
const ICON: f32 = 13.85;
const GAP: f32 = 6.0;

/// Fill, line and text colour of a role in a state.
fn colours(role: Role, state: State) -> (Color32, Color32, Color32) {
    use theme::{mix, ACCENT, ACCENT_TEXT, EDGE, ERR, SURF2, SURF3, SURF4, TEXT, WARN};
    let s = state as usize;
    match role {
        Role::Primary => {
            let fill = [ACCENT, mix(Color32::WHITE, ACCENT, 0.12), mix(Color32::BLACK, ACCENT, 0.15)][s];
            (fill, mix(Color32::WHITE, fill, 0.10), Color32::WHITE)
        }
        Role::Secondary => (
            [SURF3, SURF4, SURF2][s],
            [EDGE, ACCENT_TEXT, ACCENT_TEXT][s],
            TEXT,
        ),
        Role::Danger => (mix(ERR, SURF2, [0.0, 0.14, 0.24][s]), mix(ERR, EDGE, [0.7, 0.9, 1.0][s]), ERR),
        Role::Warn => (mix(WARN, SURF2, [0.0, 0.12, 0.22][s]), mix(WARN, EDGE, [0.7, 0.9, 1.0][s]), WARN),
    }
}

/// The width a button needs for this text and icon.
pub fn width(ui: &egui::Ui, icon: bool, text: &str) -> f32 {
    let font = theme::regular(12.04);
    let text = ui.painter().layout_no_wrap(text.to_owned(), font, theme::TEXT).size().x;
    // an icon alone needs no gap to words (v9.39)
    text + 24.0 + match (icon, text > 0.0) { (true, true) => ICON + GAP, (true, false) => ICON, (false, _) => 0.0 }
}

/// A button placed by the layout: allocates its box, draws it, returns true when clicked.
pub fn flow(ui: &mut egui::Ui, role: Role, icon: Option<glyph::Glyph>, text: &str, tip: &str, enabled: bool) -> bool {
    let size = vec2(width(ui, icon.is_some(), text), HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    button(ui, rect, role, icon, text, tip, enabled)
}

/// A button in `rect`: 8 px corners, icon left of the text when given. Disabled = 40 % opacity, no hover,
/// no pointer. Returns true when clicked.
pub fn button(ui: &mut egui::Ui, rect: Rect, role: Role, icon: Option<glyph::Glyph>, text: &str, tip: &str, enabled: bool) -> bool {
    let enabled = enabled && ui.is_enabled();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, ui.make_persistent_id((text, tip)), sense);
    let state = if !enabled {
        State::Rest
    } else if response.is_pointer_button_down_on() {
        State::Pressed
    } else if response.hovered() {
        State::Hover
    } else {
        State::Rest
    };
    let (mut fill, mut line, mut colour) = colours(role, state);
    if !enabled {
        fill = theme::fade(fill, 0.4);
        line = theme::fade(line, 0.4);
        colour = theme::fade(colour, 0.4);
    }
    let painter = ui.painter();
    painter.rect(rect, 8.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    let font = if role == Role::Primary { theme::semibold(12.04) } else { theme::regular(12.04) };
    let lead = if icon.is_some() && !text.is_empty() { ICON + GAP } else { 0.0 };
    let shown = painter.text(pos2(rect.center().x + lead / 2.0, rect.center().y), Align2::CENTER_CENTER, text, font, colour);
    if let Some(icon) = icon {
        let x = if text.is_empty() { rect.center().x } else { shown.left() - GAP - ICON / 2.0 };
        let place = Rect::from_center_size(pos2(x, rect.center().y), vec2(ICON, ICON));
        glyph::draw(painter, place, icon, colour);
    }
    let response = if enabled { response.on_hover_cursor(CursorIcon::PointingHand) } else { response };
    let response = if tip.is_empty() { response } else { response.on_hover_text(tip) };
    response.clicked() && enabled
}

/// Html `.seg`: a row of choices in one rounded box, the chosen one blue. `items` = (label, tip). Returns the index clicked.
pub fn segmented(ui: &mut egui::Ui, items: &[(&str, &str)], chosen: usize) -> Option<usize> {
    const PAD: f32 = 3.0;
    const GAP: f32 = 2.0;
    const H: f32 = 32.0;
    let widths: Vec<f32> = items.iter().map(|(text, _)| ui.painter().layout_no_wrap((*text).to_owned(), theme::semibold(13.76), theme::TEXT).size().x + 26.0).collect();
    let total = widths.iter().sum::<f32>() + GAP * items.len().saturating_sub(1) as f32 + 2.0 * PAD;
    let (outer, _) = ui.allocate_exact_size(vec2(total, H + 2.0 * PAD), Sense::hover());
    ui.painter().rect(outer, 10.0, theme::SURF2, Stroke::new(1.0, theme::EDGE), StrokeKind::Inside);
    let mut x = outer.left() + PAD;
    let mut clicked = None;
    // the row is part of each id: two rows of one `ui` may share a label (`Off`), and equal ids share one place
    let row: Vec<&str> = items.iter().map(|(text, _)| *text).collect();
    for (i, ((text, tip), w)) in items.iter().zip(widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, outer.top() + PAD), vec2(w, H));
        let sense = if ui.is_enabled() { Sense::click() } else { Sense::hover() };
        let response = ui.interact(r, ui.make_persistent_id(("segmented", &row, *text)), sense);
        let on = i == chosen;
        let hover = response.hovered();
        let painter = ui.painter();
        if on {
            painter.rect(r, 7.0, theme::ACCENT, Stroke::new(1.0, theme::ACCENT_TEXT), StrokeKind::Inside);
        } else if hover {
            painter.rect_filled(r, 7.0, theme::SURF3);
        }
        let colour = if on { Color32::WHITE } else { theme::TEXT };
        painter.text(r.center(), Align2::CENTER_CENTER, *text, theme::semibold(13.76), colour);
        if response.clicked() && !on {
            clicked = Some(i);
        }
        response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(*tip);
        x += w + GAP;
    }
    clicked
}

/// Html `.szbox`: a round pill with a short figure; `blue` = the selected pages' one.
pub fn pill(ui: &mut egui::Ui, text: &str, blue: bool, tip: &str) {
    let colour = if blue { theme::ACCENT_TEXT } else { theme::TEXT };
    let g = ui.painter().layout_no_wrap(text.to_owned(), theme::semibold(12.5), colour);
    let (rect, response) = ui.allocate_exact_size(vec2(g.size().x + 22.0, 26.0), Sense::hover());
    let (fill, line) = if blue { (theme::mix(theme::ACCENT, theme::SURF2, 0.16), theme::mix(theme::ACCENT_TEXT, theme::LINE2, 0.5)) } else { (theme::SURF2, theme::LINE2) };
    let painter = ui.painter();
    painter.rect(rect, 13.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    painter.galley(rect.center() - g.size() / 2.0, g, colour);
    response.on_hover_text(tip);
}

/// The button row of a dialog: right aligned, exactly one button high. A bare `with_layout` takes all the free height
/// of a window, which stretched the Close box to a tall empty panel.
pub fn button_row(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let size = vec2(ui.available_width(), 38.0);
    ui.allocate_ui_with_layout(size, egui::Layout::right_to_left(egui::Align::Center), add);
}

/// A dialog button (html `.dlg button`): at least 90 px wide, 38 px high.
pub fn dialog_button(ui: &mut egui::Ui, role: Role, text: &str, tip: &str) -> bool {
    let size = vec2((width(ui, false, text) + 8.0).max(90.0), 38.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    button(ui, rect, role, None, text, tip, true)
}

/// The frame of a dialog (html `dialog.dlg`): 14 px corners, 20 px padding, deep shadow. Inner width 400 gives the html's 440.
pub fn dialog_frame() -> egui::Frame {
    let shadow = egui::Shadow { offset: [0, 20], blur: 50, spread: 0, color: Color32::from_black_alpha(140) };
    egui::Frame::new().fill(theme::SURF2).stroke(Stroke::new(1.0, theme::LINE2)).corner_radius(14).inner_margin(egui::Margin::same(20)).shadow(shadow)
}

/// An icon-only button placed by the layout (html `.sm.icon`): 36 px square, muted, text colour on hover.
/// Returns true when clicked.
pub fn icon_flow(ui: &mut egui::Ui, icon: glyph::Glyph, tip: &str, enabled: bool) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(HEIGHT, HEIGHT), Sense::hover());
    let enabled = enabled && ui.is_enabled();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, ui.make_persistent_id(("icon", tip)), sense);
    let hover = enabled && response.hovered();
    let mut colour = if hover { theme::TEXT } else { theme::MUTED };
    if !enabled {
        colour = theme::fade(colour, 0.4);
    }
    if hover {
        ui.painter().rect_filled(rect, 8.0, theme::SURF3);
    }
    glyph::draw(ui.painter(), Rect::from_center_size(rect.center(), vec2(ICON, ICON)), icon, colour);
    let response = if enabled { response.on_hover_cursor(CursorIcon::PointingHand) } else { response };
    let response = response.on_hover_text(tip);
    response.clicked() && enabled
}

/// A slider (html `input[type=range]` in `.zoom`): 4 px track, blue up to the handle, round white handle with a blue ring.
/// Whole numbers. Placed by the layout, `width` wide. Returns true when the value changed.
pub fn slider(ui: &mut egui::Ui, value: &mut f32, min: f32, max: f32, width: f32, tip: &str) -> bool {
    const R: f32 = 7.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::hover());
    let enabled = ui.is_enabled();
    let sense = if enabled { Sense::click_and_drag() } else { Sense::hover() };
    let response = ui.interact(rect, ui.make_persistent_id(("slider", tip)), sense);
    let (left, right) = (rect.left() + R, rect.right() - R);
    let mut changed = false;
    if enabled && response.is_pointer_button_down_on() {
        if let Some(p) = response.interact_pointer_pos() {
            let t = ((p.x - left) / (right - left)).clamp(0.0, 1.0);
            let v = (min + t * (max - min)).round();
            if (v - *value).abs() > f32::EPSILON {
                *value = v;
                changed = true;
            }
        }
    }
    let t = ((*value - min) / (max - min)).clamp(0.0, 1.0);
    let (x, y) = (left + t * (right - left), rect.center().y);
    let hot = enabled && (response.hovered() || response.dragged());
    let dim = |c: Color32| if enabled { c } else { theme::fade(c, 0.4) };
    let painter = ui.painter();
    painter.rect_filled(Rect::from_min_max(pos2(rect.left() + 2.0, y - 2.0), pos2(rect.right() - 2.0, y + 2.0)), 2.0, dim(theme::LINE2));
    painter.rect_filled(Rect::from_min_max(pos2(rect.left() + 2.0, y - 2.0), pos2(x, y + 2.0)), 2.0, dim(theme::ACCENT));
    let radius = if hot { R + 1.0 } else { R };
    painter.circle(pos2(x, y), radius, dim(theme::mix(Color32::WHITE, theme::ACCENT, 0.9)), Stroke::new(2.0, dim(theme::ACCENT)));
    let response = if enabled { response.on_hover_cursor(CursorIcon::PointingHand) } else { response };
    response.on_hover_text(tip);
    changed
}

/// A menu button (html `details.menu > summary.sm`): transparent in the bar, chevron after the text.
/// Placed by the layout. The caller opens the popup with `egui::Popup::menu(&response)`.
pub fn menu_flow(ui: &mut egui::Ui, icon: Option<glyph::Glyph>, text: &str, tip: &str) -> egui::Response {
    let chevron = 12.04;
    let size = vec2(width(ui, icon.is_some(), text) + chevron + GAP, HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    // disabled (no pages yet): 40 % opacity, no hover, no pointer, does not open
    let enabled = ui.is_enabled();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, ui.make_persistent_id(("menu", text)), sense);
    let open = enabled && egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    let fill = if open {
        theme::SURF3
    } else if enabled && response.hovered() {
        theme::SURF2
    } else {
        Color32::TRANSPARENT
    };
    let dim = |c: Color32| if enabled { c } else { theme::fade(c, 0.4) };
    let painter = ui.painter();
    painter.rect(rect, 8.0, fill, Stroke::new(1.0, dim(theme::LINE2)), StrokeKind::Inside);
    let lead = if icon.is_some() { ICON + GAP } else { 0.0 };
    let shown = painter.text(
        pos2(rect.center().x + (lead - chevron - GAP) / 2.0, rect.center().y),
        Align2::CENTER_CENTER,
        text,
        theme::regular(12.04),
        dim(theme::TEXT),
    );
    if let Some(icon) = icon {
        glyph::draw(painter, Rect::from_center_size(pos2(shown.left() - GAP - ICON / 2.0, rect.center().y), vec2(ICON, ICON)), icon, dim(theme::TEXT));
    }
    let down = Rect::from_center_size(pos2(shown.right() + GAP + chevron / 2.0, rect.center().y), vec2(chevron, chevron));
    glyph::draw(painter, down, glyph::Glyph::Down, dim(theme::fade(theme::TEXT, 0.65)));
    let response = if enabled { response.on_hover_cursor(CursorIcon::PointingHand) } else { response };
    if tip.is_empty() {
        response
    } else {
        response.on_hover_text(tip)
    }
}

/// The frame of a menu popup (html `.pop`): 12 px corners, 6 px padding, shadow.
pub fn pop_frame() -> egui::Frame {
    let shadow = egui::Shadow { offset: [0, 14], blur: 36, spread: 0, color: Color32::from_black_alpha(128) };
    egui::Frame::new().fill(theme::SURF2).stroke(Stroke::new(1.0, theme::LINE2)).corner_radius(12).inner_margin(egui::Margin::same(6)).shadow(shadow)
}

/// A row in a menu popup (html `.mi`): 38 px high, icon and text, grey fill on hover. True when clicked.
pub fn menu_item(ui: &mut egui::Ui, icon: Option<glyph::Glyph>, text: &str, tip: &str, enabled: bool) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, ui.make_persistent_id(("item", text)), sense);
    if enabled && response.hovered() {
        ui.painter().rect_filled(rect, 8.0, theme::SURF3);
    }
    let colour = if enabled { theme::TEXT } else { theme::fade(theme::TEXT, 0.4) };
    let mut x = rect.left() + 10.0;
    if let Some(icon) = icon {
        glyph::draw(ui.painter(), Rect::from_center_size(pos2(x + 8.0, rect.center().y), vec2(16.0, 16.0)), icon, colour);
        x += 26.0;
    }
    ui.painter().text(pos2(x, rect.center().y), Align2::LEFT_CENTER, text, theme::regular(14.4), colour);
    let response = if enabled { response.on_hover_cursor(CursorIcon::PointingHand) } else { response };
    let response = if tip.is_empty() { response } else { response.on_hover_text(tip) };
    response.clicked() && enabled
}

/// A one-line text box (html `input[type=text]`): 36 px high, 8 px corners, 10 px side padding, blue edge while
/// typing. `width` may be `f32::INFINITY` for the free width. `salt` tells boxes apart.
pub fn text_field(ui: &mut egui::Ui, salt: &str, text: &mut String, width: f32, limit: usize, hint: &str, password: bool) -> egui::Response {
    let width = if width.is_finite() { width } else { ui.available_width() };
    let (rect, _) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::hover());
    let id = ui.make_persistent_id(("text field", salt));
    let focus = ui.memory(|m| m.has_focus(id));
    let hover = ui.rect_contains_pointer(rect);
    let line = if focus {
        theme::ACCENT_TEXT
    } else if hover {
        theme::mix(theme::TEXT, theme::LINE2, 0.12)
    } else {
        theme::LINE2
    };
    ui.painter().rect(rect, 8.0, theme::SURF2, Stroke::new(1.0, line), StrokeKind::Inside);
    let inner = rect.shrink2(vec2(10.0, 0.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)));
    let mut edit = egui::TextEdit::singleline(text)
        .id(id)
        .frame(egui::Frame::new())
        .margin(Margin::ZERO)
        .desired_width(inner.width())
        .min_size(vec2(inner.width(), HEIGHT - 2.0))
        .align(egui::Align2::LEFT_CENTER)
        .font(theme::regular(14.0))
        .hint_text(hint)
        .password(password);
    if limit > 0 {
        edit = edit.char_limit(limit);
    }
    child.add(edit)
}

const CHIP_H: f32 = 28.0;
const CHIP_SEP: f32 = 16.0;

fn chip_galleys(ui: &egui::Ui, text: &str) -> Vec<std::sync::Arc<egui::Galley>> {
    text.split(" \u{b7} ")
        .enumerate()
        .map(|(i, part)| {
            let (font, colour) = if i == 0 { (theme::semibold(12.5), theme::TEXT) } else { (theme::regular(12.5), theme::MUTED) };
            ui.painter().layout_no_wrap(part.to_owned(), font, colour)
        })
        .collect()
}

/// The width of `chip` for this text.
pub fn chip_width(ui: &egui::Ui, text: &str) -> f32 {
    let parts = chip_galleys(ui, text);
    parts.iter().map(|g| g.size().x).sum::<f32>() + CHIP_SEP * parts.len().saturating_sub(1) as f32 + 24.0
}

/// A quiet read-only box for the settings now in force: parts split at ` \u{b7} `, the first one strongest,
/// a dot between parts, 1 px edge, 8 px corners.
pub fn chip(ui: &mut egui::Ui, text: &str, tip: &str) {
    let parts = chip_galleys(ui, text);
    let width = chip_width(ui, text);
    let (rect, response) = ui.allocate_exact_size(vec2(width, CHIP_H), Sense::hover());
    let painter = ui.painter();
    painter.rect(rect, 8.0, theme::SURF, Stroke::new(1.0, theme::LINE), StrokeKind::Inside);
    let mut x = rect.left() + 12.0;
    let last = parts.len().saturating_sub(1);
    for (i, g) in parts.into_iter().enumerate() {
        let w = g.size().x;
        let top = rect.center().y - g.size().y / 2.0;
        painter.galley(pos2(x, top), g, theme::TEXT);
        x += w;
        if i < last {
            painter.circle_filled(pos2(x + CHIP_SEP / 2.0, rect.center().y), 1.5, theme::LINE2);
            x += CHIP_SEP;
        }
    }
    response.on_hover_text(tip);
}

/// A thin rule between two groups.
pub fn divider(ui: &mut egui::Ui) {
    ui.add_space(10.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, theme::LINE);
    ui.add_space(10.0);
}

/// A drop-down box (html `select`): 36 px, shows `shown`, chevron right; the list opens under it as a menu with
/// the chosen row marked. Returns the index picked.
pub fn select(ui: &mut egui::Ui, salt: &str, width: f32, shown: &str, items: &[&str], chosen: usize) -> Option<usize> {
    let (rect, _) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::hover());
    let enabled = ui.is_enabled();
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, ui.make_persistent_id(("select", salt)), sense);
    let open = enabled && egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    let fill = if open || (enabled && response.hovered()) { theme::SURF3 } else { theme::SURF2 };
    let line = if open { theme::ACCENT_TEXT } else { theme::LINE2 };
    let painter = ui.painter();
    painter.rect(rect, 8.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    painter.text(pos2(rect.left() + 10.0, rect.center().y), Align2::LEFT_CENTER, shown, theme::regular(14.0), theme::TEXT);
    let down = Rect::from_center_size(pos2(rect.right() - 18.0, rect.center().y), vec2(12.0, 12.0));
    glyph::draw(painter, down, glyph::Glyph::Down, theme::fade(theme::TEXT, 0.65));
    let response = if enabled { response.on_hover_cursor(CursorIcon::PointingHand) } else { response };
    let mut picked = None;
    egui::Popup::menu(&response).frame(pop_frame()).width(width).show(|ui| {
        ui.set_min_width(width - 12.0);
        for (i, item) in items.iter().enumerate() {
            if menu_row(ui, item, "", i == chosen) {
                picked = Some(i);
            }
        }
    });
    picked
}

/// A small muted heading inside a menu popup.
pub fn menu_caption(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    ui.painter().text(pos2(rect.left() + 10.0, rect.center().y), Align2::LEFT_CENTER, text, theme::semibold(11.5), theme::MUTED);
}

/// A menu row with an optional muted second line; the chosen one gets a blue dot. True when clicked.
pub fn menu_row(ui: &mut egui::Ui, title: &str, sub: &str, chosen: bool) -> bool {
    let height = if sub.is_empty() { 38.0 } else { 50.0 };
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let response = ui.interact(rect, ui.make_persistent_id(("row", title, sub)), Sense::click());
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(rect, 8.0, theme::SURF3);
    }
    let colour = if chosen { theme::ACCENT_TEXT } else { theme::TEXT };
    if sub.is_empty() {
        painter.text(pos2(rect.left() + 10.0, rect.center().y), Align2::LEFT_CENTER, title, theme::regular(14.4), colour);
    } else {
        painter.text(pos2(rect.left() + 10.0, rect.top() + 17.0), Align2::LEFT_CENTER, title, theme::regular(14.4), colour);
        painter.text(pos2(rect.left() + 10.0, rect.top() + 35.0), Align2::LEFT_CENTER, sub, theme::regular(12.0), theme::MUTED);
    }
    if chosen {
        painter.circle_filled(pos2(rect.right() - 14.0, rect.center().y), 3.5, theme::ACCENT_TEXT);
    }
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}

/// A tick box with its text (html checkbox): 18 px, 5 px corners, blue when on. True when clicked.
pub fn check(ui: &mut egui::Ui, on: &mut bool, text: &str, tip: &str) -> bool {
    let width = ui.painter().layout_no_wrap(text.to_owned(), theme::regular(13.5), theme::TEXT).size().x + 30.0;
    let (rect, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
    let sense = if ui.is_enabled() { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, ui.make_persistent_id(("check", text)), sense);
    let clicked = response.clicked();
    if clicked {
        *on = !*on;
    }
    let boxr = Rect::from_min_size(pos2(rect.left(), rect.center().y - 9.0), vec2(18.0, 18.0));
    let painter = ui.painter();
    if *on {
        painter.rect(boxr, 5.0, theme::ACCENT, Stroke::new(1.0, theme::ACCENT_TEXT), StrokeKind::Inside);
        let at = |x: f32, y: f32| pos2(boxr.left() + x, boxr.top() + y);
        let stroke = Stroke::new(2.0, Color32::WHITE);
        painter.line_segment([at(4.5, 9.5), at(7.5, 12.5)], stroke);
        painter.line_segment([at(7.5, 12.5), at(13.5, 5.5)], stroke);
    } else {
        let line = if response.hovered() { theme::MUTED } else { theme::LINE2 };
        painter.rect(boxr, 5.0, theme::SURF2, Stroke::new(1.0, line), StrokeKind::Inside);
    }
    painter.text(pos2(rect.left() + 28.0, rect.center().y), Align2::LEFT_CENTER, text, theme::regular(13.5), theme::TEXT);
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip);
    clicked
}

/// A framed note under a setting: amber for a warning, muted otherwise.
pub fn note(ui: &mut egui::Ui, text: &str, warn: bool) {
    let colour = if warn { theme::WARN } else { theme::MUTED };
    egui::Frame::new()
        .fill(theme::mix(colour, theme::SURF2, 0.10))
        .stroke(Stroke::new(1.0, theme::mix(colour, theme::LINE2, 0.35)))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(text).font(theme::regular(12.5)).color(colour));
        });
}
