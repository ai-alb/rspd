//! The frame of the preview window and its tools (option A, the Acrobat layout): a top bar, a side panel and a bottom
//! strip that stay where they are, and the room that is left for the page. Nothing here moves with the page size.
//! Slice 1 (v9.58) uses it for the preview itself; the tools follow one by one.
//! Over 500 lines: the frame and its widgets share their sizes (a split is its own slice).

use std::sync::Arc;

use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{pos2, vec2, Align2, Color32, Context, CursorIcon, FontId, Galley, Painter, Rect, Sense, Stroke, StrokeKind, Ui};

use super::glyph::{self, Glyph};
use super::look::{self, Role};
use super::theme;

/// Height of the top bar.
pub const TOP_H: f32 = 52.0;
/// Height of the bottom strip.
pub const STRIP_H: f32 = 34.0;
/// Width of the side panel.
pub const PANEL_W: f32 = 264.0;
/// Width of the pages panel at the left of the preview.
pub const PAGES_W: f32 = 150.0;
/// Under this window width the panel is left out, so the page keeps its room.
const PANEL_MIN_SCREEN: f32 = 980.0;
/// Side of a flat button.
const BTN: f32 = 34.0;
/// Width of the title block (name and place) in the top bar.
const TITLE_W: f32 = 210.0;
const ICON: f32 = 16.0;
const GAP: f32 = 7.0;
const TAB_BOX: f32 = 40.0;
const TAB_PAD: f32 = 3.0;
const TAB_GAP: f32 = 2.0;
const TAB_ICON_W: f32 = 40.0;

/// The four zones of the window.
pub struct Zones {
    pub top: Rect,
    pub strip: Rect,
    pub panel: Option<Rect>,
    /// The pages panel at the left (preview only).
    pub left: Option<Rect>,
    /// What is left for the page.
    pub area: Rect,
}

/// The zones of a window `screen`. `want_left` / `want_panel` = the pages panel / the side panel is to be shown (both are
/// left out when the window is narrow).
pub fn zones(screen: Rect, want_left: bool, want_panel: bool) -> Zones {
    let top = Rect::from_min_max(screen.min, pos2(screen.right(), screen.top() + TOP_H));
    let strip = Rect::from_min_max(pos2(screen.left(), screen.bottom() - STRIP_H), screen.max);
    let panel = (want_panel && screen.width() >= PANEL_MIN_SCREEN)
        .then(|| Rect::from_min_max(pos2(screen.right() - PANEL_W, top.bottom()), pos2(screen.right(), strip.top())));
    let left = (want_left && screen.width() >= PANEL_MIN_SCREEN)
        .then(|| Rect::from_min_max(pos2(screen.left(), top.bottom()), pos2(screen.left() + PAGES_W, strip.top())));
    let right = panel.map_or(screen.right(), |p| p.left());
    let start = left.map_or(screen.left(), |p| p.right());
    let area = Rect::from_min_max(pos2(start, top.bottom()), pos2(right, strip.top()));
    Zones { top, strip, panel, left, area }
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
    if let Some(p) = z.left {
        painter.rect_filled(p, 0.0, theme::SURF);
        painter.line_segment([p.right_top(), p.right_bottom()], line);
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

/// One tool of the tab group in the top bar.
pub struct Tab<'a> {
    pub icon: Glyph,
    pub label: &'a str,
    /// What the tool does; when the tab is off, why it is off.
    pub tip: &'a str,
    pub enabled: bool,
    /// The tool that is open now.
    pub on: bool,
}

/// What the top bar shows.
pub struct Top<'a> {
    /// File name.
    pub title: &'a str,
    /// Where the page is: `Page 3 of 12`.
    pub place: String,
    pub can_prev: bool,
    pub can_next: bool,
    pub can_save: bool,
    pub tabs: &'a [Tab<'a>],
    /// A tool is open: Cancel instead of Close, no page arrows, no Save image.
    pub tool: bool,
    /// Auto-hide of the side panels, for its two buttons; `None` = no buttons.
    pub hide: Option<bool>,
}

/// What the person clicked in the top bar.
pub enum TopAct {
    /// Auto-hide on or off.
    Hide(bool),
    Close,
    Prev,
    Next,
    Save,
    /// The tab with this index.
    Tab(usize),
}

fn tab_w(ui: &Ui, t: &Tab, labels: bool) -> f32 {
    if labels {
        text_w(ui, t.label, theme::semibold(13.0)) + 28.0 + ICON + GAP
    } else {
        TAB_ICON_W
    }
}

fn group_w(ui: &Ui, tabs: &[Tab], labels: bool) -> f32 {
    tabs.iter().map(|t| tab_w(ui, t, labels)).sum::<f32>() + TAB_GAP * tabs.len().saturating_sub(1) as f32 + 2.0 * TAB_PAD
}

/// One tab: the open tool is blue, the others grey, a tool that is off is dimmed. True when clicked.
fn tab(ui: &mut Ui, rect: Rect, t: &Tab, labels: bool) -> bool {
    let sense = if t.enabled { Sense::click() } else { Sense::hover() };
    let response = ui.interact(rect, ui.make_persistent_id(("tab", t.label)), sense);
    let hover = t.enabled && response.hovered();
    let painter = ui.painter();
    if t.on {
        painter.rect(rect, 7.0, theme::ACCENT, Stroke::new(1.0, theme::ACCENT_TEXT), StrokeKind::Inside);
    } else if hover {
        painter.rect_filled(rect, 7.0, theme::SURF3);
    }
    let mut colour = if t.on { Color32::WHITE } else { theme::TEXT };
    if !t.enabled {
        colour = theme::fade(colour, 0.4);
    }
    if labels {
        let shown = painter.text(pos2(rect.center().x + (ICON + GAP) / 2.0, rect.center().y), Align2::CENTER_CENTER, t.label, theme::semibold(13.0), colour);
        glyph::draw(painter, Rect::from_center_size(pos2(shown.left() - GAP - ICON / 2.0, rect.center().y), vec2(ICON, ICON)), t.icon, colour);
    } else {
        glyph::draw(painter, Rect::from_center_size(rect.center(), vec2(ICON, ICON)), t.icon, colour);
    }
    let clicked = response.clicked() && t.enabled;
    let response = if t.enabled { response.on_hover_cursor(CursorIcon::PointingHand) } else { response };
    response.on_hover_text(t.tip);
    clicked
}

/// The top bar: Close, file name and place with the page arrows at the left (always at the same x), the tool tabs in the
/// middle, Save image at the right. Tabs lose their labels when the window is too narrow for them.
pub fn top_bar(ui: &mut Ui, z: &Zones, top: &Top) -> Option<TopAct> {
    let bar = z.top;
    let cy = bar.center().y;
    let mut out = None;

    let x0 = bar.left() + 12.0;
    let (close, close_tip) = if top.tool { ("Cancel", "Leave the tool, nothing changes (Esc)") } else { ("Close", "Close the preview (Esc)") };
    let cw = ghost_w(ui, true, close);
    if ghost(ui, Rect::from_center_size(pos2(x0 + cw / 2.0, cy), vec2(cw, BTN)), Some(Glyph::X), close, close_tip, true) {
        out = Some(TopAct::Close);
    }
    let div = x0 + cw + 10.0;
    ui.painter().line_segment([pos2(div, cy - 12.0), pos2(div, cy + 12.0)], Stroke::new(1.0, theme::LINE2));
    let tx = div + 12.0;
    {
        let painter = ui.painter();
        let name = one_line(painter, top.title, theme::semibold(14.0), theme::TEXT, TITLE_W);
        painter.galley(pos2(tx, cy - 17.0), name, theme::TEXT);
        let place = one_line(painter, &top.place, theme::regular(12.0), theme::MUTED, TITLE_W);
        painter.galley(pos2(tx, cy + 2.0), place, theme::MUTED);
    }
    let px = tx + TITLE_W + 6.0;
    let (left_end, save_left) = if top.tool {
        (tx + TITLE_W, bar.right() - 12.0)
    } else {
        if ghost(ui, Rect::from_min_size(pos2(px, cy - BTN / 2.0), vec2(BTN, BTN)), Some(Glyph::Prev), "", "Previous page (Left arrow)", top.can_prev) {
            out = Some(TopAct::Prev);
        }
        if ghost(ui, Rect::from_min_size(pos2(px + BTN + 2.0, cy - BTN / 2.0), vec2(BTN, BTN)), Some(Glyph::Next), "", "Next page (Right arrow)", top.can_next) {
            out = Some(TopAct::Next);
        }
        let sw = look::width(ui, true, "Save image");
        let save = Rect::from_min_size(pos2(bar.right() - 12.0 - sw, cy - look::HEIGHT / 2.0), vec2(sw, look::HEIGHT));
        if look::button(ui, save, Role::Secondary, Some(Glyph::Download), "Save image", "Save this page as an image (Export settings format and sharpness)", top.can_save) {
            out = Some(TopAct::Save);
        }
        let mut right = save.left();
        if let Some(hide) = top.hide {
            const W: f32 = 196.0;
            // `choice` leaves 16 px at each side and pads 3 px
            let room = Rect::from_min_size(pos2(save.left() - 8.0 - W - 16.0, cy), vec2(W + 32.0, 0.0));
            let kinds = [("Show panels", "The panels stay beside the page"), ("Auto-hide", "A panel opens when the pointer is at its edge of the window")];
            if let (Some(n), _) = choice(ui, room, cy - 18.0, &kinds, usize::from(hide)) {
                out = Some(TopAct::Hide(n == 1));
            }
            right = room.left() + 16.0;
        }
        (px + 2.0 * BTN + 2.0, right)
    };

    let mut labels = true;
    let mut total = group_w(ui, top.tabs, true);
    let mut x = (bar.center().x - total / 2.0).max(left_end + 24.0);
    if x + total > save_left - 24.0 {
        labels = false;
        total = group_w(ui, top.tabs, false);
        x = (bar.center().x - total / 2.0).max(left_end + 12.0);
    }
    let boxr = Rect::from_min_size(pos2(x, cy - TAB_BOX / 2.0), vec2(total, TAB_BOX));
    ui.painter().rect(boxr, 10.0, theme::SURF2, Stroke::new(1.0, theme::EDGE), StrokeKind::Inside);
    let mut tx = boxr.left() + TAB_PAD;
    for (i, t) in top.tabs.iter().enumerate() {
        let w = tab_w(ui, t, labels);
        let r = Rect::from_min_size(pos2(tx, boxr.top() + TAB_PAD), vec2(w, TAB_BOX - 2.0 * TAB_PAD));
        if tab(ui, r, t, labels) && !t.on {
            out = Some(TopAct::Tab(i));
        }
        tx += w + TAB_GAP;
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
    /// Show the zoom controls (the tools have none).
    pub zoom: bool,
}

/// What the person clicked in the bottom strip.
pub enum StripAct {
    Out,
    In,
    Fit,
}

/// The bottom strip: the hint at the left, `- 100% + Fit` at the right.
pub fn strip(ui: &mut Ui, z: &Zones, s: &Strip) -> Option<StripAct> {
    const SMALL_W: f32 = 30.0;
    const SMALL_H: f32 = 26.0;
    const PCT_W: f32 = 52.0;
    let bar = z.strip;
    let cy = bar.center().y;
    let mut out = None;
    if !s.zoom {
        let painter = ui.painter();
        let hint = one_line(painter, s.hint, theme::regular(12.5), theme::MUTED, bar.width() - 32.0);
        painter.galley(pos2(bar.left() + 16.0, cy - hint.size().y / 2.0), hint, theme::MUTED);
        return None;
    }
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
    let painter = ui.painter();
    let hint = one_line(painter, s.hint, theme::regular(12.5), theme::MUTED, minus_x - 24.0 - (bar.left() + 16.0));
    painter.galley(pos2(bar.left() + 16.0, cy - hint.size().y / 2.0), hint, theme::MUTED);
    out
}

/// Title and one line under it, at the top of the side panel. Returns the y where the contents start.
pub fn panel_head(painter: &Painter, panel: Rect, title: &str, sub: &str) -> f32 {
    let x = panel.left() + 16.0;
    painter.text(pos2(x, panel.top() + 16.0), Align2::LEFT_TOP, title, theme::semibold(16.0), theme::TEXT);
    let g = painter.layout(sub.to_owned(), theme::regular(12.5), theme::MUTED, panel.width() - 32.0);
    let y = panel.top() + 42.0;
    let below = y + g.size().y + 14.0;
    painter.galley(pos2(x, y), g, theme::MUTED);
    painter.line_segment([pos2(panel.left() + 16.0, below), pos2(panel.right() - 16.0, below)], Stroke::new(1.0, theme::LINE));
    below + 10.0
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

/// The zones of a tool: the side panel is always there, because Apply and Cancel live in it.
pub fn tool_zones(screen: Rect) -> Zones {
    let top = Rect::from_min_max(screen.min, pos2(screen.right(), screen.top() + TOP_H));
    let strip = Rect::from_min_max(pos2(screen.left(), screen.bottom() - STRIP_H), screen.max);
    let panel = Rect::from_min_max(pos2((screen.right() - PANEL_W).max(screen.left()), top.bottom()), pos2(screen.right(), strip.top()));
    let area = Rect::from_min_max(pos2(screen.left(), top.bottom()), pos2(panel.left(), strip.top()));
    Zones { top, strip, panel: Some(panel), left: None, area }
}

/// Where a picture of `w` x `h` goes in a tool: as large as fits in the area with the margin, centred. Returns the box and the zones.
pub fn tool_layout(ctx: &Context, w: f32, h: f32) -> (Rect, Zones) {
    const MARGIN: f32 = 28.0;
    let z = tool_zones(ctx.content_rect());
    let avail = vec2((z.area.width() - 2.0 * MARGIN).max(1.0), (z.area.height() - 2.0 * MARGIN).max(1.0));
    let k = (avail.x / w.max(1.0)).min(avail.y / h.max(1.0));
    let fit = Rect::from_center_size(z.area.center(), vec2((w * k).max(1.0), (h * k).max(1.0)));
    (fit, z)
}

/// The tabs of the top bar while tool `current` (1 = Crop ... 5 = Black box) is open: it is blue, View leaves the tool,
/// the others wait until the tool is applied or cancelled.
pub fn tool_tabs(current: usize) -> Vec<Tab<'static>> {
    const ALL: [(Glyph, &str); 6] = [(Glyph::Expand, "View"), (Glyph::Crop, "Crop"), (Glyph::Cols, "Split"), (Glyph::Level, "Straighten"), (Glyph::Text, "Edit text"), (Glyph::Redact, "Black box")];
    ALL.iter()
        .enumerate()
        .map(|(i, &(icon, label))| {
            let tip = if i == 0 { "Leave the tool, nothing changes" } else if i == current { "The tool that is open" } else { "Apply or cancel the open tool first" };
            Tab { icon, label, tip, enabled: i == 0 || i == current, on: i == current }
        })
        .collect()
}

/// What `tool_frame` hands back.
pub struct ToolFrame {
    /// The person left the tool with Cancel or the View tab.
    pub leave: bool,
    pub panel: Rect,
    /// Where the options in the panel start.
    pub y: f32,
}

/// The zoom controls a tool shows at the right of the bottom strip (Edit text, v9.63).
pub struct ToolZoom {
    pub percent: String,
    pub can_out: bool,
    pub can_in: bool,
    pub can_fit: bool,
}

/// Frame of a tool window: bars over the page, hint in the strip, the tool's name and what it does at the top of the panel.
/// Draw it after the picture and what is drawn on it.
pub fn tool_frame(ui: &mut Ui, z: &Zones, page_name: &str, current: usize, hint: &str, about: &str) -> ToolFrame {
    tool_frame_zoom(ui, z, page_name, current, hint, about, None).0
}

/// As `tool_frame`, with the zoom controls in the strip when `zoom` is given. Also returns what was clicked there.
pub fn tool_frame_zoom(ui: &mut Ui, z: &Zones, page_name: &str, current: usize, hint: &str, about: &str, zoom: Option<ToolZoom>) -> (ToolFrame, Option<StripAct>) {
    let painter = ui.painter().clone();
    paint_frame(&painter, z);
    let name = ["View", "Crop", "Split", "Straighten", "Edit text", "Black box"].get(current).copied().unwrap_or("Tool");
    let tabs = tool_tabs(current);
    let top = Top { title: page_name, place: format!("{name} tool"), can_prev: false, can_next: false, can_save: false, tabs: &tabs, tool: true, hide: None };
    let leave = matches!(top_bar(ui, z, &top), Some(TopAct::Close | TopAct::Tab(0)));
    let act = match zoom {
        Some(zm) => strip(ui, z, &Strip { hint, percent: zm.percent, can_out: zm.can_out, can_in: zm.can_in, can_fit: zm.can_fit, zoom: true }),
        None => strip(ui, z, &Strip { hint, percent: String::new(), can_out: false, can_in: false, can_fit: false, zoom: false }),
    };
    let panel = z.panel.unwrap_or(z.area);
    let y = panel_head(&painter, panel, name, about);
    (ToolFrame { leave, panel, y }, act)
}

/// Cancel and Apply side by side at the foot of the panel. `Some(true)` = Apply, `Some(false)` = Cancel.
pub fn foot(ui: &mut Ui, panel: Rect, apply_tip: &str, apply_ok: bool) -> Option<bool> {
    const H: f32 = 38.0;
    let w = (panel.width() - 32.0 - 8.0) / 2.0;
    let y = panel.bottom() - 16.0 - H;
    let cancel = Rect::from_min_size(pos2(panel.left() + 16.0, y), vec2(w, H));
    let apply = Rect::from_min_size(pos2(panel.left() + 24.0 + w, y), vec2(w, H));
    let mut out = None;
    if look::button(ui, cancel, Role::Secondary, Some(Glyph::X), "Cancel", "Leave the tool, nothing changes (Esc)", true) {
        out = Some(false);
    }
    if look::button(ui, apply, Role::Primary, Some(Glyph::Check), "Apply", apply_tip, apply_ok) {
        out = Some(true);
    }
    out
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

/// One button of a row in the panel.
pub struct PanelBtn<'a> {
    pub icon: Option<Glyph>,
    /// Empty = icon only.
    pub label: &'a str,
    pub tip: &'a str,
    pub role: Role,
    pub enabled: bool,
}

/// Buttons side by side over the width of the panel, all the same width. Returns the index clicked and the y under the row.
pub fn row_of(ui: &mut Ui, panel: Rect, y: f32, items: &[PanelBtn]) -> (Option<usize>, f32) {
    const H: f32 = 34.0;
    const SPACE: f32 = 8.0;
    let n = items.len().max(1) as f32;
    let w = (panel.width() - 32.0 - SPACE * (n - 1.0)) / n;
    let mut out = None;
    for (i, b) in items.iter().enumerate() {
        let r = Rect::from_min_size(pos2(panel.left() + 16.0 + i as f32 * (w + SPACE), y), vec2(w, H));
        if look::button(ui, r, b.role, b.icon, b.label, b.tip, b.enabled) {
            out = Some(i);
        }
    }
    (out, y + H + 8.0)
}

/// One button per choice side by side over the width of the panel, the chosen one blue (v9.64: no button changes its
/// meaning when clicked). `items` = (label, tip). Returns the index of another choice clicked and the y under the row.
pub fn choice(ui: &mut Ui, panel: Rect, y: f32, items: &[(&str, &str)], chosen: usize) -> (Option<usize>, f32) {
    const PAD: f32 = 3.0;
    const H: f32 = 30.0;
    let outer = Rect::from_min_size(pos2(panel.left() + 16.0, y), vec2(panel.width() - 32.0, H + 2.0 * PAD));
    ui.painter().rect(outer, 10.0, theme::SURF2, Stroke::new(1.0, theme::EDGE), StrokeKind::Inside);
    let n = items.len().max(1) as f32;
    let w = (outer.width() - 2.0 * PAD - TAB_GAP * (n - 1.0)) / n;
    let mut clicked = None;
    for (i, (text, tip)) in items.iter().enumerate() {
        let r = Rect::from_min_size(pos2(outer.left() + PAD + i as f32 * (w + TAB_GAP), outer.top() + PAD), vec2(w, H));
        let response = ui.interact(r, ui.make_persistent_id(("choice", *text, *tip)), Sense::click());
        let (on, hover) = (i == chosen, response.hovered());
        let painter = ui.painter();
        if on {
            painter.rect(r, 7.0, theme::ACCENT, Stroke::new(1.0, theme::ACCENT_TEXT), StrokeKind::Inside);
        } else if hover {
            painter.rect_filled(r, 7.0, theme::SURF3);
        }
        let colour = if on { Color32::WHITE } else { theme::TEXT };
        painter.text(r.center(), Align2::CENTER_CENTER, *text, theme::semibold(12.5), colour);
        if response.clicked() && !on {
            clicked = Some(i);
        }
        response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(*tip);
    }
    (clicked, outer.bottom() + 8.0)
}
