//! One look for all buttons: three roles, one rule for rest, hover, pressed and disabled.
//! Primary = solid blue, one per card. Secondary = neutral box.
//! Danger = red, removes or resets.

use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, Rect, Sense, Stroke, StrokeKind};

use super::{glyph, theme};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Primary,
    Secondary,
    Danger,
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
    use theme::{mix, ACCENT, ERR, LINE2, SURF2, SURF3, TEXT};
    let s = state as usize;
    match role {
        Role::Primary => {
            let fill = [ACCENT, mix(Color32::WHITE, ACCENT, 0.12), mix(Color32::BLACK, ACCENT, 0.15)][s];
            (fill, mix(Color32::WHITE, fill, 0.10), Color32::WHITE)
        }
        Role::Secondary => (
            [SURF2, SURF3, mix(Color32::BLACK, SURF2, 0.2)][s],
            mix(TEXT, LINE2, [0.0, 0.12, 0.2][s]),
            TEXT,
        ),
        Role::Danger => (mix(ERR, SURF2, [0.0, 0.14, 0.24][s]), mix(ERR, LINE2, [0.45, 0.7, 0.8][s]), ERR),
    }
}

/// The width a button needs for this text and icon.
pub fn width(ui: &egui::Ui, icon: bool, text: &str) -> f32 {
    let font = theme::regular(12.04);
    let text = ui.painter().layout_no_wrap(text.to_owned(), font, theme::TEXT).size().x;
    text + 24.0 + if icon { ICON + GAP } else { 0.0 }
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
    let lead = if icon.is_some() { ICON + GAP } else { 0.0 };
    let shown = painter.text(pos2(rect.center().x + lead / 2.0, rect.center().y), Align2::CENTER_CENTER, text, font, colour);
    if let Some(icon) = icon {
        let place = Rect::from_center_size(pos2(shown.left() - GAP - ICON / 2.0, rect.center().y), vec2(ICON, ICON));
        glyph::draw(painter, place, icon, colour);
    }
    let response = if enabled { response.on_hover_cursor(CursorIcon::PointingHand) } else { response };
    let response = if tip.is_empty() { response } else { response.on_hover_text(tip) };
    response.clicked() && enabled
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
