//! The frame of the preview window (the Acrobat layout): a top bar, a side panel and a bottom
//! strip that stay where they are, and the room that is left for the page. Nothing here moves with the page size.

use std::sync::Arc;

use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{pos2, vec2, Align2, Color32, CursorIcon, FontId, Galley, Painter, Rect, Sense, Stroke, StrokeKind, Ui};

use super::glyph::{self, Glyph};
use super::look::{self, Role};
use super::theme;

/// Height of the top bar.
pub const TOP_H: f32 = 52.0;
/// Height of the bottom strip.
pub const STRIP_H: f32 = 42.0;
/// Width of the side panel.
pub const PANEL_W: f32 = 264.0;
/// Under this window width the panel is left out, so the page keeps its room.
const PANEL_MIN_SCREEN: f32 = 980.0;
/// Side of a flat button.
const BTN: f32 = 34.0;
/// Room for `12 / 340` between the page arrows.
const COUNT_W: f32 = 92.0;
const ICON: f32 = 16.0;
const GAP: f32 = 7.0;
/// The four zones of the window.
pub struct Zones {
    pub top: Rect,
    pub strip: Rect,
    pub panel: Option<Rect>,
    /// What is left for the page.
    pub area: Rect,
}

/// The zones of a window `screen`. The side panel is left out when the window is narrow.
pub fn zones(screen: Rect) -> Zones {
    let top = Rect::from_min_max(screen.min, pos2(screen.right(), screen.top() + TOP_H));
    let strip = Rect::from_min_max(pos2(screen.left(), screen.bottom() - STRIP_H), screen.max);
    let panel = (screen.width() >= PANEL_MIN_SCREEN)
        .then(|| Rect::from_min_max(pos2(screen.right() - PANEL_W, top.bottom()), pos2(screen.right(), strip.top())));
    let right = panel.map_or(screen.right(), |p| p.left());
    let area = Rect::from_min_max(pos2(screen.left(), top.bottom()), pos2(right, strip.top()));
    Zones { top, strip, panel, area }
}

/// The fill and the edge lines of the bars and the panel.
pub fn paint_frame(painter: &Painter, z: &Zones) {
    let line = Stroke::new(1.0, theme::LINE);
    painter.rect_filled(z.top, 0.0, theme::SURF);
    painter.line_segment([z.top.left_bottom(), z.top.right_bottom()], line);
    painter.rect_filled(z.strip, 0.0, theme::SURF);
    painter.line_segment([z.strip.left_top(), z.strip.right_top()], line);
    if let Some(p) = z.panel {
        painter.rect_filled(p, 0.0, theme::SURF);
        painter.line_segment([p.left_top(), p.left_bottom()], line);
    }
}

/// One line of text that ends in an ellipsis when it is wider than `max_w`.
fn one_line(painter: &Painter, text: &str, font: FontId, colour: Color32, max_w: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, colour);
    job.wrap = TextWrapping::truncate_at_width(max_w.max(1.0));
    painter.layout_job(job)
}

fn text_w(ui: &Ui, text: &str, font: FontId) -> f32 {
    ui.painter().layout_no_wrap(text.to_owned(), font, theme::TEXT).size().x
}

/// Width of a flat button.
fn ghost_w(ui: &Ui, has_icon: bool, label: &str) -> f32 {
    if label.is_empty() {
        return BTN;
    }
    text_w(ui, label, theme::regular(13.0)) + 24.0 + if has_icon { ICON + GAP } else { 0.0 }
}

/// A flat button: no frame at rest, a grey box on hover. Icon and / or label. True when clicked.
fn ghost(ui: &mut Ui, rect: Rect, icon: Option<Glyph>, label: &str, tip: &str, enabled: bool) -> bool {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, ui.make_persistent_id(("ghost", label, tip)), sense);
    let hover = enabled && response.hovered();
    let down = enabled && response.is_pointer_button_down_on();
    let mut colour = theme::TEXT;
    if !enabled {
        colour = theme::fade(colour, 0.4);
    }
    let painter = ui.painter();
    // a box at rest too: words alone on the dark bar did not look like a button (v9.78)
    let (mut fill, mut line) = if down { (theme::SURF2, theme::ACCENT_TEXT) } else if hover { (theme::SURF4, theme::ACCENT_TEXT) } else { (theme::SURF3, theme::EDGE) };
    if !enabled {
        fill = theme::fade(fill, 0.4);
        line = theme::fade(line, 0.4);
    }
    painter.rect(rect, 8.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    let lead = if icon.is_some() && !label.is_empty() { ICON + GAP } else { 0.0 };
    let shown = painter.text(pos2(rect.center().x + lead / 2.0, rect.center().y), Align2::CENTER_CENTER, label, theme::regular(13.0), colour);
    if let Some(icon) = icon {
        let x = if label.is_empty() { rect.center().x } else { shown.left() - GAP - ICON / 2.0 };
        glyph::draw(painter, Rect::from_center_size(pos2(x, rect.center().y), vec2(ICON, ICON)), icon, colour);
    }
    let clicked = response.clicked() && enabled;
    let response = if enabled { response.on_hover_cursor(CursorIcon::PointingHand) } else { response };
    if !tip.is_empty() {
        response.on_hover_text(tip);
    }
    clicked
}

/// What the top bar shows.
pub struct Top<'a> {
    /// File name.
    pub title: &'a str,
    /// Line under the name (`PDF page 5`), can be empty.
    pub detail: String,
    /// Where the page is: `3 / 12`.
    pub count: String,
    /// What the OCR reader is doing or did: the words and their colour.
    pub status: Option<(String, Color32)>,
    pub can_prev: bool,
    pub can_next: bool,
    pub can_save: bool,
}

/// What the person clicked in the top bar.
pub enum TopAct {
    Close,
    Prev,
    Next,
    Save,
}

/// The top bar: Close and file name at the left, page arrows in the middle (always at the same x), OCR state and Save
/// image at the right.
pub fn top_bar(ui: &mut Ui, z: &Zones, top: &Top) -> Option<TopAct> {
    let bar = z.top;
    let cy = bar.center().y;
    let mut out = None;

    let x0 = bar.left() + 12.0;
    let (close, close_tip) = ("Close", "Close the preview (Esc)");
    let cw = ghost_w(ui, true, close);
    if ghost(ui, Rect::from_center_size(pos2(x0 + cw / 2.0, cy), vec2(cw, BTN)), Some(Glyph::X), close, close_tip, true) {
        out = Some(TopAct::Close);
    }
    let div = x0 + cw + 10.0;
    ui.painter().line_segment([pos2(div, cy - 12.0), pos2(div, cy + 12.0)], Stroke::new(1.0, theme::LINE2));
    let tx = div + 12.0;
    let nav_w = 2.0 * BTN + COUNT_W;
    let nav_x = bar.center().x - nav_w / 2.0;
    {
        let painter = ui.painter();
        let room = nav_x - 16.0 - tx;
        let name = one_line(painter, top.title, theme::semibold(14.0), theme::TEXT, room);
        let y = if top.detail.is_empty() { cy - name.size().y / 2.0 } else { cy - 17.0 };
        painter.galley(pos2(tx, y), name, theme::TEXT);
        let detail = one_line(painter, &top.detail, theme::regular(12.0), theme::MUTED, room);
        painter.galley(pos2(tx, cy + 2.0), detail, theme::MUTED);
        painter.text(pos2(bar.center().x, cy), Align2::CENTER_CENTER, &top.count, theme::semibold(13.0), theme::TEXT);
    }
    let at = |x: f32| Rect::from_min_size(pos2(x, cy - BTN / 2.0), vec2(BTN, BTN));
    if ghost(ui, at(nav_x), Some(Glyph::Prev), "", "Previous page (Left arrow)", top.can_prev) {
        out = Some(TopAct::Prev);
    }
    if ghost(ui, at(nav_x + BTN + COUNT_W), Some(Glyph::Next), "", "Next page (Right arrow)", top.can_next) {
        out = Some(TopAct::Next);
    }
    let sw = look::width(ui, true, "Save image");
    let save = Rect::from_min_size(pos2(bar.right() - 12.0 - sw, cy - look::HEIGHT / 2.0), vec2(sw, look::HEIGHT));
    if look::button(ui, save, Role::Secondary, Some(Glyph::Download), "Save image", "Save this page as an image (Export settings format and sharpness)", top.can_save) {
        out = Some(TopAct::Save);
    }
    // between the arrows and Save image; left out when there is no room
    let room = save.left() - 12.0 - (nav_x + nav_w + 16.0) - 20.0;
    if let Some((words, colour)) = &top.status {
        if room >= 40.0 {
            let painter = ui.painter();
            let g = one_line(painter, words, theme::semibold(12.0), *colour, room);
            let w = g.size().x + 20.0;
            let pill = Rect::from_min_size(pos2(save.left() - 12.0 - w, cy - 13.0), vec2(w, 26.0));
            painter.rect(pill, 13.0, theme::SURF2, Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);
            painter.galley(pos2(pill.left() + 10.0, cy - g.size().y / 2.0), g, *colour);
            // the whole line, also when the pill cuts it short
            ui.interact(pill, ui.make_persistent_id("ocr pill"), Sense::hover()).on_hover_text(words.as_str());
        }
    }
    out
}

/// What the bottom strip shows.
pub struct Strip<'a> {
    /// One short line: what the person can do now.
    pub hint: &'a str,
    pub percent: String,
    pub can_out: bool,
    pub can_in: bool,
    pub can_fit: bool,
    /// The side panel and this bar slide away from a zoomed page; `None` = no choice shown.
    pub autohide: Option<bool>,
}

/// What the person clicked in the bottom strip.
pub enum StripAct {
    Out,
    In,
    Fit,
    AutoHide(bool),
}

/// The bottom strip: the hint at the left, `- 100% + Fit` at the right.
pub fn strip(ui: &mut Ui, z: &Zones, s: &Strip) -> Option<StripAct> {
    const SMALL_W: f32 = 30.0;
    const SMALL_H: f32 = 26.0;
    const PCT_W: f32 = 52.0;
    let bar = z.strip;
    let cy = bar.center().y;
    let mut out = None;
    let fw = ghost_w(ui, true, "Fit");
    let fit_x = bar.right() - 12.0 - fw;
    let plus_x = fit_x - 6.0 - SMALL_W;
    let pct_x = plus_x - 4.0 - PCT_W;
    let minus_x = pct_x - 4.0 - SMALL_W;
    let at = |x: f32, w: f32| Rect::from_min_size(pos2(x, cy - SMALL_H / 2.0), vec2(w, SMALL_H));
    if ghost(ui, at(minus_x, SMALL_W), Some(Glyph::Minus), "", "Zoom out (- key, or the mouse wheel over the page)", s.can_out) {
        out = Some(StripAct::Out);
    }
    ui.painter().text(pos2(pct_x + PCT_W / 2.0, cy), Align2::CENTER_CENTER, &s.percent, theme::semibold(12.5), theme::TEXT);
    if ghost(ui, at(plus_x, SMALL_W), Some(Glyph::Plus), "", "Zoom in (+ key, or the mouse wheel over the page). Drag the page to move it", s.can_in) {
        out = Some(StripAct::In);
    }
    if ghost(ui, at(fit_x, fw), Some(Glyph::Fit), "Fit", "Fit the page to the window (0 key)", s.can_fit) {
        out = Some(StripAct::Fit);
    }
    // the two panel choices, left of the zoom buttons: one small button each, the chosen one filled
    let mut right = minus_x;
    if let Some(on) = s.autohide {
        right -= 10.0;
        for (hide, label, tip) in [(true, "Auto-hide", "The side panel and this bar slide away when the zoomed page reaches them. Move the pointer to the right edge to get the panel back, to the bottom edge for the bar"), (false, "Keep", "The side panel and this bar always stay")] {
            let w = text_w(ui, label, theme::regular(12.0)) + 18.0;
            right -= w + 4.0;
            let rect = at(right, w);
            let response = ui.interact(rect, ui.make_persistent_id(("panels", label)), Sense::click());
            let (fill, line) = if on == hide { (theme::ACCENT, theme::ACCENT) } else if response.hovered() { (theme::SURF4, theme::ACCENT_TEXT) } else { (theme::SURF3, theme::EDGE) };
            let colour = if on == hide { Color32::WHITE } else { theme::TEXT };
            ui.painter().rect(rect, 7.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, label, theme::regular(12.0), colour);
            if response.clicked() {
                out = Some(StripAct::AutoHide(hide));
            }
            response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip);
        }
    }
    let painter = ui.painter();
    let hint = one_line(painter, s.hint, theme::regular(12.5), theme::MUTED, right - 24.0 - (bar.left() + 16.0));
    painter.galley(pos2(bar.left() + 16.0, cy - hint.size().y / 2.0), hint, theme::MUTED);
    out
}

/// A small heading over a group of rows. Returns the next y.
pub fn section(painter: &Painter, panel: Rect, y: f32, title: &str) -> f32 {
    painter.text(pos2(panel.left() + 16.0, y + 6.0), Align2::LEFT_TOP, title, theme::semibold(11.0), theme::MUTED);
    y + 28.0
}

/// A row: the name at the left, the value at the right (`colour` = the value's colour, `None` = normal). Returns the next y.
pub fn row(painter: &Painter, panel: Rect, y: f32, name: &str, value: &str, colour: Option<Color32>) -> f32 {
    let colour = colour.unwrap_or(theme::TEXT);
    painter.text(pos2(panel.left() + 16.0, y), Align2::LEFT_TOP, name, theme::regular(13.0), theme::MUTED);
    let g = one_line(painter, value, theme::regular(13.0), colour, panel.width() - 32.0 - 80.0);
    painter.galley(pos2(panel.right() - 16.0 - g.size().x, y), g, colour);
    y + 26.0
}

/// A full-width option button in the panel. Returns whether it was clicked and the y under it.
pub fn action(ui: &mut Ui, panel: Rect, y: f32, label: &str, tip: &str, enabled: bool) -> (bool, f32) {
    let r = Rect::from_min_size(pos2(panel.left() + 16.0, y), vec2(panel.width() - 32.0, 34.0));
    (look::button(ui, r, Role::Secondary, None, label, tip, enabled), y + 42.0)
}

/// A few lines of text in the panel, wrapped to its width. Returns the y under it.
pub fn note(painter: &Painter, panel: Rect, y: f32, text: &str) -> f32 {
    let g = painter.layout(text.to_owned(), theme::regular(13.0), theme::TEXT, panel.width() - 32.0);
    let below = y + g.size().y + 14.0;
    painter.galley(pos2(panel.left() + 16.0, y), g, theme::TEXT);
    below
}
