//! The page preview: one big page over a dark layer between a top bar (Close, name, page arrows, tool tabs, Save image), a
//! side panel (facts of the page) and a bottom strip (hint, zoom): `chrome.rs`. Esc and a click beside the
//! page close it, Left and Right step. (html `dialog.pv`, 849-882, CSS 217-219.)
//! Over 500 lines: one frame of the window shares its answer, selection and picked mark (a split is its own slice).

use eframe::egui::{self, vec2, Align2, Color32, CursorIcon, Id, Key, Order, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::ui::autohide::{self, Side};
use super::chrome::{self, StripAct, TopAct};
use super::cropper::{self, CropEdit};
use super::splitter::{self, SplitEdit};
use super::straightener::{self, StraightenEdit};
use super::texteditor::{self, Start, TextEdit};
use super::glyph::Glyph;
use super::pvmarks::{self, Act};
use super::pvshape;
use super::pvpages;
use super::pvselect::Select;
use super::grid::draw_thumb;
use super::theme;
use crate::model::crop::Crop;
use crate::model::keep::Keep;
use crate::model::mark::{self, Mark, Marks};
use crate::model::page::{Item, PageSrc};
use crate::thumbs::{bucket, Thumbs};

/// Zoom and pan of the open page. Zoom 1 = the page fits the window (the layout without zoom).
#[derive(Clone)]
pub struct PvView {
    pub zoom: f32,
    /// Where the page centre is, relative to its centre at zoom 1.
    pub pan: Vec2,
    /// The crop tool is open on this page (I12).
    pub crop: Option<CropEdit>,
    /// The split tool is open on this page (I12).
    pub split: Option<SplitEdit>,
    /// The straighten tool is open on this page.
    pub straighten: Option<StraightenEdit>,
    /// The text tool is open on this page.
    pub text: Option<TextEdit>,
    /// The selection of text on this page (v9.74): kept while the zoom is reset.
    pub select: Option<Select>,
    /// The mark picked with a click (its number in the page's list, v9.79).
    pub mark: Option<usize>,
}

impl Default for PvView {
    fn default() -> Self {
        Self { zoom: 1.0, pan: Vec2::ZERO, crop: None, split: None, straighten: None, text: None, select: None, mark: None }
    }
}

/// Back to the fit, the selection of text and the picked mark stay.
fn reset_view(view: &mut PvView) {
    let (keep, mark) = (view.select.take(), view.mark);
    *view = PvView::default();
    view.select = keep;
    view.mark = mark;
}

/// Largest zoom. The render of a page has no side over 4096 px (`thumbs.rs`): beyond that the picture is scaled up.
const ZOOM_MAX: f32 = 10.0;
/// One key press or button click.
const STEP: f32 = 1.25;

/// What the person did this frame.
pub enum Answer {
    Waiting,
    Close,
    /// Another page: -1 earlier, 1 later (the app keeps the number inside the list).
    Step(i64),
    Save,
    /// Crop applied: the part of the picture to keep, `None` = the whole picture (no crop).
    Crop(Option<Crop>),
    /// Crop applied on a PDF page: the part of the page to keep (the rest is hidden), `None` = the whole page.
    Keep(Option<Keep>),
    /// Split applied: the two parts of the picture, the earlier page first.
    Split(Crop, Crop),
    /// Split applied on a PDF page: the two parts, the earlier page first.
    SplitKeep(Keep, Keep),
    /// Crop applied on a PDF page in Picture mode: the part to keep (`None` = the whole page); the page becomes a picture.
    Flatten(Option<Keep>),
    /// Straighten applied: the angle in hundredths of a degree (0 = not turned).
    Straighten(i16),
    /// Text edits applied: the edits of the page, `None` = none (the page as it is).
    Text(Option<std::sync::Arc<crate::textedit::TextEdits>>),
    /// Marks changed (v9.79): the marks of the page, `None` = none.
    Marks(Option<Marks>),
    /// The Undo button (`true`) or Redo button (`false`) of the panel.
    History(bool),
    /// Something asked for in the pages panel.
    Pages(pvpages::Act),
}

/// Empty room between the page and the bars / the panel.
const MARGIN: f32 = 28.0;

/// What the side panel shows while no tool is open: the facts of the page and what was changed on it.
fn page_panel(painter: &egui::Painter, panel: Rect, item: &Item, pw: f32, ph: f32) -> f32 {
    let page = &item.page;
    let mut y = chrome::panel_head(painter, panel, "This page", "Pick a tool at the top to change it. Its options appear here.");
    y = chrome::section(painter, panel, y, "DETAILS");
    let kind = match &page.src {
        PageSrc::Pdf { .. } => "PDF page",
        PageSrc::Image { .. } => "Picture",
        PageSrc::Blank { .. } => "Blank page",
    };
    y = chrome::row(painter, panel, y, "File", page.name(), None);
    y = chrome::row(painter, panel, y, "Kind", kind, None);
    let unit = if matches!(page.src, PageSrc::Image { .. }) { "px" } else { "pt" };
    y = chrome::row(painter, panel, y, "Size", &format!("{:.0} \u{d7} {:.0} {}", pw, ph, unit), None);
    y = chrome::section(painter, panel, y + 8.0, "CHANGES");
    let blue = Some(theme::ACCENT_TEXT);
    let mut any = false;
    if page.crop.is_some() || page.keep.is_some() {
        y = chrome::row(painter, panel, y, "Crop", "Set", blue);
        any = true;
    }
    if page.skew != 0 {
        y = chrome::row(painter, panel, y, "Straighten", &format!("{:.2}\u{b0}", page.skew_deg()), blue);
        any = true;
    }
    if page.edits.is_some() {
        y = chrome::row(painter, panel, y, "Text", "Edited", blue);
        any = true;
    }
    if let Some(m) = &page.marks {
        y = chrome::row(painter, panel, y, "Marks", &m.len().to_string(), blue);
        any = true;
    }
    if item.rot != 0 {
        y = chrome::row(painter, panel, y, "Turn", &format!("{}\u{b0}", item.rot), blue);
        any = true;
    }
    if !any {
        y = chrome::row(painter, panel, y, "None yet", "", None);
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
    let fix = |c: f32, full: f32, lo: f32, hi: f32, home: f32| if full <= hi - lo { home } else { c.clamp(hi - full / 2.0, lo + full / 2.0) };
    let cx = fix(centre.x, size.x, area.left(), area.right(), fit.center().x);
    let cy = fix(centre.y, size.y, area.top(), area.bottom(), fit.center().y);
    view.pan = vec2(cx - fit.center().x, cy - fit.center().y);
}

/// Draws the preview of `item` (card `index` of `total`) over the whole window. `view` is the zoom and pan of this
/// page; the caller resets it when another page opens.
pub fn show(ctx: &egui::Context, thumbs: &mut Thumbs, small: &mut Thumbs, items: &[Item], index: usize, saving: bool, steps: (bool, bool), hide: &mut bool, view: &mut PvView) -> Answer {
    let (item, total) = (&items[index], items.len());
    // the crop tool takes the whole window while it is open
    if let Some(edit) = view.crop.as_mut() {
        return match cropper::show(ctx, thumbs, item, edit) {
            cropper::Outcome::Stay => Answer::Waiting,
            cropper::Outcome::Cancel => {
                view.crop = None;
                Answer::Waiting
            }
            cropper::Outcome::Apply(crop) => {
                view.crop = None;
                Answer::Crop(crop)
            }
            cropper::Outcome::ApplyKeep(keep) => {
                view.crop = None;
                Answer::Keep(keep)
            }
            cropper::Outcome::ApplyPicture(keep) => {
                view.crop = None;
                Answer::Flatten(keep)
            }
        };
    }
    // so does the split tool
    if let Some(edit) = view.split.as_mut() {
        return match splitter::show(ctx, thumbs, item, edit) {
            splitter::Outcome::Stay => Answer::Waiting,
            splitter::Outcome::Cancel => {
                view.split = None;
                Answer::Waiting
            }
            splitter::Outcome::Apply(first, second) => {
                view.split = None;
                Answer::Split(first, second)
            }
            splitter::Outcome::ApplyKeep(first, second) => {
                view.split = None;
                Answer::SplitKeep(first, second)
            }
        };
    }
    // and the straighten tool
    if let Some(edit) = view.straighten.as_mut() {
        return match straightener::show(ctx, thumbs, item, edit) {
            straightener::Outcome::Stay => Answer::Waiting,
            straightener::Outcome::Cancel => {
                view.straighten = None;
                Answer::Waiting
            }
            straightener::Outcome::Apply(angle) => {
                view.straighten = None;
                Answer::Straighten(angle)
            }
        };
    }
    // and the text tool
    if let Some(edit) = view.text.as_mut() {
        return match texteditor::show(ctx, thumbs, item, edit) {
            texteditor::Outcome::Stay => Answer::Waiting,
            texteditor::Outcome::Close => {
                view.text = None;
                Answer::Waiting
            }
            texteditor::Outcome::Apply(edits) => {
                view.text = None;
                Answer::Text(edits)
            }
        };
    }
    let screen = ctx.content_rect();
    let page = &item.page;
    let place = match page.pdf_page_no() {
        Some(n) => format!("Page {} of {} \u{b7} PDF p.{}", index + 1, total, n),
        None => format!("Page {} of {}", index + 1, total),
    };
    // top bar, bottom strip and side panel keep their place; the page takes the room between them
    // with auto-hide the page is laid out over the full width and the panel opens over it, so the page stays put
    let pages_open = autohide::open(ctx, *hide, Side::Left, pvpages::dragging(ctx));
    let zones = chrome::zones(screen, pages_open, autohide::open(ctx, *hide, Side::Right, false));
    let area = zones.area;
    let room = chrome::zones(screen, !*hide, !*hide).area;
    let turned = item.rot % 180 == 90;
    let (pw, ph) = if turned { (page.h, page.w) } else { (page.w, page.h) };
    let avail = vec2((room.width() - 2.0 * MARGIN).max(1.0), (room.height() - 2.0 * MARGIN).max(1.0));
    let k = (avail.x / pw.max(1.0)).min(avail.y / ph.max(1.0));
    let size = vec2((pw * k).max(1.0), (ph * k).max(1.0));
    let fit = Rect::from_center_size(room.center(), size);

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
    let image = Rect::from_center_size(fit.center() + view.pan, fit.size() * view.zoom);

    // the picture: rendered at the pixels the box has on the screen (one big texture at a time)
    let blank = matches!(page.src, PageSrc::Blank { .. });
    if !blank {
        let unturned_w = if turned { image.height() } else { image.width() };
        thumbs.keep_only(page.key);
        thumbs.want(&[(page.clone(), bucket(unturned_w * ctx.pixels_per_point()))]);
    }
    let thumb = if blank { None } else { thumbs.get(page.key) };
    let failed = !blank && thumbs.failed(page.key);

    // the words of the page and the selection (v9.74)
    let mut select = view.select.take().unwrap_or_else(|| Select::new(page));
    select.tick(ctx, page);
    let can_select = select.has_text();
    // marks (v9.79): shown and made on a PDF page whose picture is the stored page
    let marks_on = select.ok() && matches!(page.src, PageSrc::Pdf { .. });
    let marks_len = pvmarks::list(page).len();
    let mut picked = view.mark.filter(|k| *k < marks_len);
    let mut answer = Answer::Waiting;
    let mut button_zoom = 1.0_f32;
    let mut fit_again = false;
    let mut open_crop = false;
    let mut open_split = false;
    let mut open_straighten = false;
    let mut open_text = false;
    let mut open_black = false;
    let mut dragged = Vec2::ZERO;
    let zoom_now = view.zoom;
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
        if marks_on {
            let marks = pvmarks::shown(ui.ctx(), page, image, item.rot);
            let marks = marks.as_ref().map_or(&[][..], |m| m.as_slice());
            pvmarks::draw(&clipped, marks, picked, image, item.rot);
            pvshape::draw_handles(&clipped, marks, picked, image, item.rot);
        }
        // select text: drag over the words, double / triple click, Ctrl+A, Ctrl+C
        // while a shape tool is chosen a drag draws: no text selection, no panning
        let shape = pvmarks::tool().filter(|_| marks_on);
        let erasing = marks_on && pvmarks::erasing();
        // a shape is taken by its body or a handle before anything else gets the drag
        let mut held = false;
        if marks_on && !erasing && shape != Some(mark::MarkKind::Draw) {
            let (busy, new) = pvshape::drag(ui.ctx(), &bg, page, &mut picked, image, item.rot, shape.is_some());
            held = busy;
            if let (Some(all), true) = (new, matches!(answer, Answer::Waiting)) {
                answer = Answer::Marks(all);
            }
        }
        let (selecting, on_text) = match shape {
            _ if held => (true, false),
            Some(kind) => {
                if let Some(made) = pvmarks::draw_drag(ui.ctx(), &bg, &clipped, kind, image, item.rot) {
                    if let (Some(all), true) = (mark::added(&page.marks, made), matches!(answer, Answer::Waiting)) {
                        answer = Answer::Marks(all);
                        picked = Some(marks_len);
                    }
                }
                (true, false)
            }
            None if erasing => {
                if let Some(left) = pvmarks::erase_drag(ui.ctx(), &bg, &clipped, page, image, item.rot) {
                    if matches!(answer, Answer::Waiting) {
                        answer = Answer::Marks(left);
                        picked = None;
                    }
                }
                (true, false)
            }
            None => {
                // a right click picks the mark under it, for Remove mark in the menu
                if marks_on && bg.secondary_clicked() {
                    picked = bg.interact_pointer_pos().filter(|p| area.contains(*p) && image.contains(*p)).and_then(|p| pvmarks::hit(pvmarks::list(page), p, image, item.rot));
                }
                let removable = marks_on && !pvmarks::targets(pvmarks::list(page), &select.line_boxes(), picked).is_empty();
                select.interact(ui.ctx(), &bg, &clipped, image, item.rot, area, removable)
            }
        };
        if marks_on {
            // a click picks the mark under it, a click elsewhere drops the pick; Delete removes it
            if bg.clicked() && !erasing {
                picked = bg.interact_pointer_pos().filter(|p| area.contains(*p) && image.contains(*p)).and_then(|p| pvmarks::hit(pvmarks::list(page), p, image, item.rot));
            }
            // Delete, or Remove mark in the right click menu
            let gone = pvmarks::targets(pvmarks::list(page), &select.line_boxes(), picked);
            let asked = select.take_unmark() || (!gone.is_empty() && ui.ctx().input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Delete)));
            if asked {
                if let Some(left) = mark::without(&page.marks, &gone) {
                    answer = Answer::Marks(left);
                    picked = None;
                }
            }
        }
        chrome::paint_frame(&painter, &zones);
        if *hide && zones.panel.is_none() {
            painter.rect_filled(autohide::edge(screen, Side::Right), 0.0, theme::SURF3);
        }
        if *hide && zones.left.is_none() {
            painter.rect_filled(autohide::edge(screen, Side::Left), 0.0, theme::SURF3);
        }
        if let Some(left) = zones.left {
            if let (Some(act), true) = (pvpages::show(ui, left, small, items, index), matches!(answer, Answer::Waiting)) {
                answer = Answer::Pages(act);
            }
        }

        // the page can be dragged while it is zoomed
        if zoom_now > 1.0 && over.is_some() && !selecting && !on_text {
            ui.ctx().set_cursor_icon(if bg.dragged() { CursorIcon::Grabbing } else { CursorIcon::Grab });
        }
        if bg.dragged() && zoom_now > 1.0 && !selecting && bg.interact_pointer_pos().is_some_and(|p| area.contains(p)) {
            dragged = bg.drag_delta();
        }

        let percent = format!("{}%", (zoom_now * 100.0).round() as u32);
        let zoomed = zoom_now > 1.0 + 1e-4;
        let is_picture = matches!(page.src, PageSrc::Image { .. });
        let is_pdf = matches!(page.src, PageSrc::Pdf { .. });
        let cut_ok = (is_picture || (is_pdf && page.edits.is_none())) && !saving;
        let busy = "A job is running. Wait until it is done.";
        let cut_off = if saving { busy } else if is_pdf { "Not for a PDF page with text edits." } else { "Not for a blank page." };
        let text_ok = is_pdf && page.keep.is_none() && !saving;
        let text_off = if saving { busy } else if is_pdf { "This PDF page is cropped: take the crop off first." } else { "Only for PDF pages." };
        let tabs = [
            chrome::Tab { icon: Glyph::Expand, label: "View", tip: "Look at the page. Pick a tool to change it", enabled: true, on: true },
            chrome::Tab { icon: Glyph::Crop, label: "Crop", tip: if cut_ok { "Keep only a part of this page. A picture: the rest is cut away. A PDF page: the rest is only hidden, it stays in the file" } else { cut_off }, enabled: cut_ok, on: false },
            chrome::Tab { icon: Glyph::Cols, label: "Split", tip: if cut_ok { "Cut this page in two pages, for a scan of two book pages. A picture: the rest is cut away. A PDF page: choose hide or remove mode" } else { cut_off }, enabled: cut_ok, on: false },
            chrome::Tab { icon: Glyph::Level, label: "Straighten", tip: if !matches!(page.src, PageSrc::Blank { .. }) && !saving { "Turn a tilted scan straight: set the angle by hand or let the program find it" } else if saving { busy } else { "Not for a blank page." }, enabled: !matches!(page.src, PageSrc::Blank { .. }) && !saving, on: false },
            chrome::Tab { icon: Glyph::Text, label: "Edit text", tip: if text_ok { "E: move, turn, scale, delete or change the text boxes of this PDF page, or add new text" } else { text_off }, enabled: text_ok, on: false },
            chrome::Tab { icon: Glyph::Redact, label: "Black box", tip: if text_ok { "Draw black boxes on this PDF page to hide what is under them: the text, pictures and lines under a box are removed from the file" } else { text_off }, enabled: text_ok, on: false },
        ];
        let top = chrome::Top { title: page.name(), place, can_prev: index > 0, can_next: index + 1 < total, can_save: !saving, tabs: &tabs, tool: false, hide: Some(*hide) };
        match chrome::top_bar(ui, &zones, &top) {
            Some(TopAct::Close) => answer = Answer::Close,
            Some(TopAct::Hide(on)) => {
                *hide = on;
                ui.ctx().request_repaint();
            }
            Some(TopAct::Prev) => answer = Answer::Step(-1),
            Some(TopAct::Next) => answer = Answer::Step(1),
            Some(TopAct::Save) => answer = Answer::Save,
            Some(TopAct::Tab(1)) => open_crop = true,
            Some(TopAct::Tab(2)) => open_split = true,
            Some(TopAct::Tab(3)) => open_straighten = true,
            Some(TopAct::Tab(4)) => open_text = true,
            Some(TopAct::Tab(5)) => open_black = true,
            Some(TopAct::Tab(_)) | None => {}
        }
        let hint = match (zoomed, can_select) {
            (true, true) => "Drag over text to select it, elsewhere to move the page. Ctrl+C copies. Wheel or + / - zooms, 0 fits.",
            (true, false) => "Drag the page to move it. Wheel or + / - zooms, 0 fits the page. E edits text.",
            (false, true) => "Drag over text to select it, Ctrl+C copies. Wheel or + / - zooms. Left / Right: other page. Esc closes.",
            (false, false) => "Wheel or + / - zooms. Left / Right arrows: other page. E edits text. Esc closes.",
        };
        let strip = chrome::Strip { hint, percent, can_out: zoomed, can_in: zoom_now < ZOOM_MAX - 1e-4, can_fit: zoomed, zoom: true };
        match chrome::strip(ui, &zones, &strip) {
            Some(StripAct::Out) => button_zoom = 1.0 / STEP,
            Some(StripAct::In) => button_zoom = STEP,
            Some(StripAct::Fit) => fit_again = true,
            None => {}
        }
        if let Some(panel) = zones.panel {
            let below = page_panel(&painter, panel, item, pw, ph);
            let under = select.panel(ui, ctx, panel, below + 8.0, page);
            if marks_on {
                let boxes = select.line_boxes();
                let gone = pvmarks::targets(pvmarks::list(page), &boxes, picked);
                let act = match pvmarks::panel(ui, panel, under, !boxes.is_empty(), pvmarks::list(page), picked, !gone.is_empty(), steps) {
                    Some(Act::Add(kind)) => Some(kind),
                    Some(Act::Remove) => {
                        if let (Some(left), true) = (mark::without(&page.marks, &gone), matches!(answer, Answer::Waiting)) {
                            answer = Answer::Marks(left);
                            picked = None;
                        }
                        None
                    }
                    Some(Act::RemoveAll) => {
                        if matches!(answer, Answer::Waiting) {
                            answer = Answer::Marks(None);
                            picked = None;
                        }
                        None
                    }
                    Some(a @ (Act::Undo | Act::Redo)) => {
                        answer = Answer::History(matches!(a, Act::Undo));
                        None
                    }
                    Some(Act::Colour(k, c)) => {
                        if let (Some(all), true) = (mark::recoloured(&page.marks, k, c), matches!(answer, Answer::Waiting)) {
                            answer = Answer::Marks(all);
                        }
                        None
                    }
                    None => None,
                };
                // a mark from the panel or from the right click menu
                if let (Some(kind), true) = (act.or_else(|| select.take_mark()), matches!(answer, Answer::Waiting)) {
                    if let Some(all) = mark::added(&page.marks, Mark { kind, colour: mark::chosen(kind), boxes: select.line_boxes() }) {
                        answer = Answer::Marks(all);
                        select.clear();
                        picked = None;
                    }
                }
            }
        }
        // E: the text tool (v9.62)
        if text_ok && ui.ctx().input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::E)) {
            open_text = true;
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
    view.mark = picked;
    // buttons and drag change the view for the next frame
    if open_crop {
        *view = PvView::default();
        view.crop = CropEdit::start(page).or_else(|| CropEdit::start_pdf(page));
        ctx.request_repaint();
    } else if open_split {
        *view = PvView::default();
        view.split = SplitEdit::start(page).or_else(|| SplitEdit::start_pdf(page));
        ctx.request_repaint();
    } else if open_straighten {
        *view = PvView::default();
        view.straighten = StraightenEdit::start(page);
        ctx.request_repaint();
    } else if open_text || open_black {
        // the zoom stays, in the tool and back in the preview (v9.62)
        let start = (zoom_now > 1.0 + 1e-4).then(|| if item.rot % 360 == 0 { Start::At(image) } else { Start::Factor(zoom_now) });
        view.text = TextEdit::start(page, open_black).map(|t| match start {
            Some(s) => t.starting_at(s),
            None => t,
        });
        ctx.request_repaint();
    } else if fit_again {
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
        if esc {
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
