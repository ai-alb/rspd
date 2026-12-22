//! The page preview: one big page over a dark layer between a top bar (Close, name, page arrows, Save image), a
//! side panel (facts of the page, text) and a bottom strip (hint, zoom): `chrome.rs`. Esc and a click beside the
//! page close it, Left and Right step. (html `dialog.pv`, 849-882, CSS 217-219.)

use eframe::egui::{self, vec2, Align2, Color32, CursorIcon, Id, Key, Order, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use super::chrome::{self, StripAct, TopAct};
use super::pvselect::Select;
use super::grid::draw_thumb;
use super::theme;
use crate::model::page::{Item, PageSrc};
use crate::thumbs::{bucket, Thumbs, MAX_SIDE};

/// Zoom and pan of the open page. Zoom 1 = the page fits the window (the layout without zoom).
#[derive(Clone)]
pub struct PvView {
    pub zoom: f32,
    /// Where the page centre is, relative to its centre at zoom 1.
    pub pan: Vec2,
    /// The selection of text on this page (v9.74): kept while the zoom is reset.
    pub select: Option<Select>,
    /// The hidden side panel is shown because the pointer went to the right edge.
    peek: bool,
}

impl Default for PvView {
    fn default() -> Self {
        Self { zoom: 1.0, pan: Vec2::ZERO, select: None, peek: false }
    }
}

/// Back to the fit, the selection of text stays.
fn reset_view(view: &mut PvView) {
    let keep = view.select.take();
    *view = PvView::default();
    view.select = keep;
}

/// Largest zoom (400 %). The page bitmap has no side over 4096 px (`thumbs.rs`): beyond that it is scaled up.
const ZOOM_MAX: f32 = 4.0;
/// One key press or button click.
const STEP: f32 = 1.25;
/// Seconds the side panel takes to slide out or back.
const SLIDE: f32 = 0.18;

/// What the person did this frame.
pub enum Answer {
    Waiting,
    Close,
    /// Another page: -1 earlier, 1 later (the app keeps the number inside the list).
    Step(i64),
    Save,
}

/// Empty room between the page and the bars / the panel.
const MARGIN: f32 = 28.0;
/// How close to the right edge of the window the pointer calls the hidden side panel back.
const EDGE: f32 = 16.0;

/// What the side panel shows while no tool is open: the facts of the page.
fn page_panel(painter: &egui::Painter, panel: Rect, item: &Item, pw: f32, ph: f32) -> f32 {
    let page = &item.page;
    let mut y = chrome::section(painter, panel, panel.top() + 8.0, "DETAILS");
    let kind = match &page.src {
        PageSrc::Pdf { .. } => "PDF page",
        PageSrc::Image { .. } => "Picture",
        PageSrc::Blank { .. } => "Blank page",
    };
    // the file name in full, on as many lines as it takes
    painter.text(egui::pos2(panel.left() + 16.0, y), Align2::LEFT_TOP, "File", theme::regular(13.0), theme::MUTED);
    let mut job = egui::text::LayoutJob::simple(page.name().to_owned(), theme::regular(13.0), theme::TEXT, panel.width() - 32.0 - 48.0);
    job.halign = egui::Align::RIGHT;
    let name = painter.layout_job(job);
    let high = name.size().y;
    painter.galley(egui::pos2(panel.right() - 16.0, y), name, theme::TEXT);
    y += (high + 9.0).max(26.0);
    y = chrome::row(painter, panel, y, "Kind", kind, None);
    if matches!(page.src, PageSrc::Image { .. }) {
        y = chrome::row(painter, panel, y, "Size", &format!("{pw:.0} \u{d7} {ph:.0} px"), None);
    } else {
        y = chrome::row(painter, panel, y, "Size", &format!("{pw:.0} \u{d7} {ph:.0} pt"), None);
        y = chrome::row(painter, panel, y, "", &format!("{:.0} \u{d7} {:.0} mm", pw * 25.4 / 72.0, ph * 25.4 / 72.0), None);
    }
    y
}

/// Zooms by `factor` around `at` (the view centre when none), keeping the point under `at` where it is.
fn zoom_by(view: &mut PvView, factor: f32, at: Option<Pos2>, fit: Rect, area: Rect) {
    let old = view.zoom;
    let new = (old * factor).clamp(1.0, ZOOM_MAX);
    if (new - old).abs() < 1e-4 {
        return;
    }
    let focus = at.unwrap_or_else(|| area.center());
    let base = fit.center();
    let centre = focus + (base + view.pan - focus) * (new / old);
    view.zoom = new;
    view.pan = centre - base;
}

/// Keeps the page edges from leaving the view; a side that is smaller than the view stays centred.
fn clamp_pan(view: &mut PvView, fit: Rect, area: Rect) {
    let size = fit.size() * view.zoom;
    let centre = fit.center() + view.pan;
    let fix = |c: f32, full: f32, lo: f32, hi: f32, home: f32| if full <= hi - lo { home.max(lo + full / 2.0).min(hi - full / 2.0) } else { c.clamp(hi - full / 2.0, lo + full / 2.0) };
    let cx = fix(centre.x, size.x, area.left(), area.right(), fit.center().x);
    let cy = fix(centre.y, size.y, area.top(), area.bottom(), fit.center().y);
    view.pan = vec2(cx - fit.center().x, cy - fit.center().y);
}

/// Draws the preview of `item` (card `index` of `total`) over the whole window. `view` is the zoom and pan of this
/// page; the caller resets it when another page opens.
pub fn show(ctx: &egui::Context, thumbs: &mut Thumbs, items: &[Item], index: usize, saving: bool, reading: Option<String>, autohide: &mut bool, view: &mut PvView) -> Answer {
    let (item, total) = (&items[index], items.len());
    let screen = ctx.content_rect();
    let page = &item.page;
    let detail = page.pdf_page_no().map_or_else(String::new, |n| format!("PDF page {n}"));
    let count = format!("{} / {}", index + 1, total);
    // top bar, bottom strip and side panel keep their place; the page takes the room between them
    let zones = chrome::zones(screen);
    // the fit is always made for the room beside the panel: the page does not move when the panel slides
    let room = zones.area;
    let turned = item.rot % 180 == 90;
    let (pw, ph) = if turned { (page.h, page.w) } else { (page.w, page.h) };
    let avail = vec2((room.width() - 2.0 * MARGIN).max(1.0), (room.height() - 2.0 * MARGIN).max(1.0));
    let k = (avail.x / pw.max(1.0)).min(avail.y / ph.max(1.0));
    let size = vec2((pw * k).max(1.0), (ph * k).max(1.0));
    let fit = Rect::from_center_size(room.center(), size);

    // auto-hide: the panel is out of the way while the zoomed page reaches past its left edge
    let edge = zones.panel.map(|p| p.left());
    let reaches = |v: &PvView, on: bool| on && edge.is_some_and(|e| fit.center().x + v.pan.x + fit.width() * v.zoom / 2.0 > e + 0.5);
    let covered = reaches(view, *autohide);
    // hidden, it comes back when the pointer is at the right edge and stays while the pointer is over it; a drag
    // that runs into the edge does not call it
    let (pointer, down) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.primary_down()));
    view.peek = covered && zones.panel.zip(pointer).is_some_and(|(panel, p)| if view.peek { p.x >= panel.left() } else { !down && p.x >= screen.right() - EDGE });
    let hide = covered && !view.peek;
    let slid = ctx.animate_bool_with_time(Id::unique("preview panel slide"), hide, SLIDE);
    // the bottom bar goes the same way, and is back while the pointer is where it was
    let low = |v: &PvView, on: bool| on && fit.center().y + v.pan.y + fit.height() * v.zoom / 2.0 > zones.strip.top() + 0.5;
    let near = ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| p.y >= zones.strip.top());
    let sink = low(view, *autohide) && !near;
    let sunk = ctx.animate_bool_with_time(Id::unique("preview strip slide"), sink, SLIDE);
    let strip = zones.strip.translate(vec2(0.0, sunk * zones.strip.height()));
    let bottom = strip.top();
    let panel = zones.panel.filter(|_| slid < 1.0).map(|p| Rect::from_min_max(p.min, egui::pos2(p.right(), bottom)).translate(vec2(slid * p.width(), 0.0)));
    let right = zones.panel.map_or(room.right(), |p| p.left() + slid * p.width());
    let area = Rect::from_min_max(room.min, egui::pos2(right, bottom));
    let zones = chrome::Zones { panel, area, strip, ..zones };

    // zoom from the wheel and pinch (over the page only) and the keys + - 0
    let over = ctx.input(|i| i.pointer.hover_pos()).filter(|p| area.contains(*p));
    let (scroll, pinch, plus, minus, zero) = ctx.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta(), i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals), i.key_pressed(Key::Minus), i.key_pressed(Key::Num0)));
    let mut factor = 1.0_f32;
    if over.is_some() {
        factor *= pinch * (scroll * 0.0025).exp();
    }
    if plus {
        factor *= STEP;
    }
    if minus {
        factor /= STEP;
    }
    if zero {
        reset_view(view);
    } else if (factor - 1.0).abs() > f32::EPSILON {
        zoom_by(view, factor, over, fit, area);
    }
    clamp_pan(view, fit, area);
    // this frame's zoom changed the answer: draw again so the panel starts to move
    if reaches(view, *autohide) != covered || (!near && low(view, *autohide) != sink) {
        ctx.request_repaint();
    }
    let image = Rect::from_center_size(fit.center() + view.pan, fit.size() * view.zoom);

    // the picture: rendered at the pixels the box has on the screen (one big texture at a time)
    let blank = matches!(page.src, PageSrc::Blank { .. });
    if !blank {
        let unturned_w = if turned { image.height() } else { image.width() };
        thumbs.keep_only(page.key);
        // no wider than the bitmap cap gives: a higher zoom must not render the same bitmap again
        let shape = if turned { ph / pw.max(1.0) } else { pw / ph.max(1.0) };
        let cap = MAX_SIDE * shape.min(1.0);
        thumbs.want(&[(page.clone(), bucket((unturned_w * ctx.pixels_per_point()).min(cap)))]);
    }
    let thumb = if blank { None } else { thumbs.get(page.key) };
    let failed = !blank && thumbs.failed(page.key);

    // the words of the page and the selection (v9.74)
    let mut select = view.select.take().unwrap_or_else(|| Select::new(page));
    select.tick(ctx, page, item.rot);
    let can_select = select.has_text();
    let mut answer = Answer::Waiting;
    let mut button_zoom = 1.0_f32;
    let mut fit_again = false;
    let mut dragged = Vec2::ZERO;
    let zoom_now = view.zoom;
    // read before the menu gets the keys: it closes on Esc without using the key up (R111)
    let menu_open = egui::Popup::is_any_open(ctx);
    egui::Area::new(Id::unique("preview area")).order(Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let (rect, bg) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
        let painter = ui.painter().clone();
        let popup = egui::Popup::is_any_open(ui.ctx());
        painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(5, 7, 10, 250));
        let clipped = painter.with_clip_rect(area);
        clipped.rect(image, 0.0, Color32::WHITE, Stroke::new(1.0, theme::LINE2), StrokeKind::Outside);
        match thumb {
            Some(t) => draw_thumb(&clipped, image, t, item.rot),
            None if failed => {
                painter.text(fit.center(), Align2::CENTER_CENTER, "Could not render the preview.", theme::regular(14.0), Color32::from_rgb(0xb0, 0x30, 0x30));
            }
            None if !blank => {
                painter.text(fit.center(), Align2::CENTER_CENTER, "Rendering\u{2026}", theme::regular(14.0), Color32::from_gray(120));
            }
            None => {}
        }
        // select text: drag over the words, double / triple click, Ctrl+A, Ctrl+C
        let (selecting, on_text) = select.interact(ui.ctx(), &bg, &clipped, image, item.rot, area);
        chrome::paint_frame(&painter, &zones);
        // the page can be dragged while it is zoomed
        if zoom_now > 1.0 && over.is_some() && !selecting && !on_text {
            ui.ctx().set_cursor_icon(if bg.dragged() { CursorIcon::Grabbing } else { CursorIcon::Grab });
        }
        if bg.dragged() && zoom_now > 1.0 && !selecting && bg.interact_pointer_pos().is_some_and(|p| area.contains(p)) {
            dragged = bg.drag_delta();
        }

        let percent = format!("{}%", (zoom_now * 100.0).round() as u32);
        let zoomed = zoom_now > 1.0 + 1e-4;
        let mut status = select.scan_status().map(|(words, done)| (words, if done { theme::ACCENT_TEXT } else { theme::MUTED }));
        if let Some(run) = reading {
            status = Some(match status {
                Some((words, colour)) => (format!("{words} \u{b7} {run}"), colour),
                None => (run, theme::MUTED),
            });
        }
        let top = chrome::Top { title: page.name(), detail, count, status, can_prev: index > 0, can_next: index + 1 < total, can_save: !saving };
        match chrome::top_bar(ui, &zones, &top) {
            Some(TopAct::Close) => answer = Answer::Close,
            Some(TopAct::Prev) => answer = Answer::Step(-1),
            Some(TopAct::Next) => answer = Answer::Step(1),
            Some(TopAct::Save) => answer = Answer::Save,
            None => {}
        }
        let hint = match (zoomed, can_select) {
            (true, true) => "Drag over text to select it, elsewhere to move the page. Ctrl+C copies. Wheel or + / - zooms, 0 fits.",
            (true, false) => "Drag the page to move it. Wheel or + / - zooms, 0 fits the page.",
            (false, true) => "Drag over text to select it, Ctrl+C copies. Wheel or + / - zooms. Left / Right: other page. Esc closes.",
            (false, false) => "Wheel or + / - zooms. Left / Right arrows: other page. Esc closes.",
        };
        let strip = chrome::Strip { hint, percent, can_out: zoomed, can_in: zoom_now < ZOOM_MAX - 1e-4, can_fit: zoomed, autohide: Some(*autohide) };
        match chrome::strip(ui, &zones, &strip) {
            Some(StripAct::Out) => button_zoom = 1.0 / STEP,
            Some(StripAct::In) => button_zoom = STEP,
            Some(StripAct::Fit) => fit_again = true,
            Some(StripAct::AutoHide(on)) => {
                *autohide = on;
                ui.ctx().request_repaint();
            }
            None => {}
        }
        if let Some(panel) = zones.panel {
            let below = page_panel(&painter, panel, item, pw, ph);
            select.panel(ui, ctx, panel, below + 8.0, page, item.rot);
        }
        // a click on the empty room beside the page closes (html: the click must hit the dialog itself)
        if bg.clicked() && !popup && matches!(answer, Answer::Waiting) {
            if let Some(p) = bg.interact_pointer_pos() {
                if area.contains(p) && !image.contains(p) {
                    answer = Answer::Close;
                }
            }
        }
    });
    view.select = Some(select);
    // buttons and drag change the view for the next frame
    if fit_again {
        reset_view(view);
        ctx.request_repaint();
    } else if (button_zoom - 1.0).abs() > f32::EPSILON {
        zoom_by(view, button_zoom, None, fit, area);
        ctx.request_repaint();
    }
    if dragged != Vec2::ZERO {
        view.pan += dragged;
        clamp_pan(view, fit, area);
    }
    if matches!(answer, Answer::Waiting) {
        let (esc, left, right) = ctx.input(|i| (i.key_pressed(egui::Key::Escape), i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
        if esc && menu_open {
            // that press was for the menu
        } else if esc {
            // Esc first drops a selection of text, then closes
            if !view.select.as_mut().is_some_and(Select::clear) {
                answer = Answer::Close;
            }
        } else if left {
            answer = Answer::Step(-1);
        } else if right {
            answer = Answer::Step(1);
        }
    }
    answer
}
