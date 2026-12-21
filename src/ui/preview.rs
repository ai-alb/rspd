//! The page preview: one big page over a dark layer, caption, Save image / Prev / Next / Close
//! (html `dialog.pv`, 849-882, CSS 217-219). Esc and a click beside the page close it, Left and Right step.

use eframe::egui::{self, pos2, vec2, Align2, Color32, CursorIcon, Id, Key, Order, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use super::cropper::{self, CropEdit};
use super::splitter::{self, SplitEdit};
use super::straightener::{self, StraightenEdit};
use super::texteditor::{self, TextEdit};
use super::glyph::Glyph;
use super::grid::draw_thumb;
use super::look::Role;
use super::stage::{self, Btn};
use super::theme;
use crate::model::crop::Crop;
use crate::model::keep::Keep;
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
}

impl Default for PvView {
    fn default() -> Self {
        Self { zoom: 1.0, pan: Vec2::ZERO, crop: None, split: None, straighten: None, text: None }
    }
}

/// Largest zoom: the render of a page has no side over 4096 px (`thumbs.rs`).
const ZOOM_MAX: f32 = 4.0;
/// One key press or button click.
const STEP: f32 = 1.25;
/// Gap between the zoomed page and the caption.
const VIEW_GAP: f32 = 8.0;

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
}

const CAPTION_H: f32 = 20.0;
const BUTTON_H: f32 = 30.0;
const GAP: f32 = 12.0;

/// What a button of the row does.
#[derive(Clone, Copy)]
enum Act {
    Save,
    Step(i64),
    Close,
    ZoomOut,
    ZoomIn,
    Fit,
    Crop,
    Split,
    Straighten,
    Text,
    Black,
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
pub fn show(ctx: &egui::Context, thumbs: &mut Thumbs, item: &Item, index: usize, total: usize, saving: bool, view: &mut PvView) -> Answer {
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
    let caption = match page.pdf_page_no() {
        Some(n) => format!("{} \u{b7} p.{}  ({} of {})", page.name(), n, index + 1, total),
        None => format!("{}  ({} of {})", page.name(), index + 1, total),
    };
    // the page as turned, as large as fits above the caption and the buttons (html: 92 % x 78 % of the window)
    let turned = item.rot % 180 == 90;
    let (pw, ph) = if turned { (page.h, page.w) } else { (page.w, page.h) };
    let avail = super::stage::avail(screen);
    let k = (avail.x / pw.max(1.0)).min(avail.y / ph.max(1.0));
    let size = vec2((pw * k).max(1.0), (ph * k).max(1.0));
    let block = size.y + GAP + CAPTION_H + GAP + BUTTON_H;
    let top = (screen.center().y - block / 2.0).max(screen.top() + 4.0);
    let fit = Rect::from_min_size(pos2(screen.center().x - size.x / 2.0, top), size);
    let cap_y = fit.bottom() + GAP;
    // where the zoomed page shows: everything above the caption
    let area = Rect::from_min_max(screen.min, pos2(screen.right(), cap_y - VIEW_GAP));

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
        *view = PvView::default();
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
        painter.text(pos2(screen.center().x, cap_y), Align2::CENTER_TOP, caption, theme::regular(14.0), Color32::WHITE);

        // the page can be dragged while it is zoomed
        if zoom_now > 1.0 && over.is_some() {
            ui.ctx().set_cursor_icon(if bg.dragged() { CursorIcon::Grabbing } else { CursorIcon::Grab });
        }
        if bg.dragged() && zoom_now > 1.0 {
            dragged = bg.drag_delta();
        }

        // html order: Save image, Prev, Next, then the zoom buttons (new), Close
        let percent = format!("{}%", (zoom_now * 100.0).round() as u32);
        let zoomed = zoom_now > 1.0 + 1e-4;
        let is_picture = matches!(page.src, PageSrc::Image { .. });
        let is_pdf = matches!(page.src, PageSrc::Pdf { .. });
        let row: [(&str, Option<Glyph>, &str, bool, Act); 12] = [
            ("Save image", Some(Glyph::Download), "Save this page as an image (Export settings format and sharpness)", !saving, Act::Save),
            ("", Some(Glyph::Prev), "Previous page (Left arrow)", index > 0, Act::Step(-1)),
            ("", Some(Glyph::Next), "Next page (Right arrow)", index + 1 < total, Act::Step(1)),
            ("", Some(Glyph::Minus), "Zoom out (- key, or the mouse wheel over the page)", zoomed, Act::ZoomOut),
            (percent.as_str(), None, "Fit the page to the window (0 key)", zoomed, Act::Fit),
            ("", Some(Glyph::Plus), "Zoom in (+ key, or the mouse wheel over the page). Drag the page to move it", zoom_now < ZOOM_MAX - 1e-4, Act::ZoomIn),
            ("Crop", Some(Glyph::Crop), "Keep only a part of this page. A picture: the rest is cut away. A PDF page: the rest is only hidden, it stays in the file (not for a page with text edits)", (is_picture || (is_pdf && page.edits.is_none())) && !saving, Act::Crop),
            ("Split", Some(Glyph::Cols), "Cut this page in two pages, for a scan of two book pages. A picture: the rest is cut away. A PDF page: choose hide or remove mode (not for a page with text edits)", (is_picture || (is_pdf && page.edits.is_none())) && !saving, Act::Split),
            ("Straighten", Some(Glyph::Level), "Turn a tilted scan straight: set the angle by hand or let the program find it", !matches!(page.src, PageSrc::Blank { .. }) && !saving, Act::Straighten),
            ("Edit text", Some(Glyph::Text), "Move, turn, scale, delete or change the text boxes of this PDF page, or add new text (not on a cropped PDF page: take the crop off first)", matches!(page.src, PageSrc::Pdf { .. }) && page.keep.is_none() && !saving, Act::Text),
            ("Black box", Some(Glyph::Redact), "Draw black boxes on this PDF page to hide what is under them: the text, pictures and lines under a box are removed from the file (not on a cropped PDF page: take the crop off first)", matches!(page.src, PageSrc::Pdf { .. }) && page.keep.is_none() && !saving, Act::Black),
            ("Close", Some(Glyph::X), "Close the preview (Esc)", true, Act::Close),
        ];
        let y = cap_y + CAPTION_H + GAP;
        // groups: save | pages | zoom | page tools | content tools | close
        let mut rest = row.into_iter();
        let (mut groups, mut acts): (Vec<Vec<Btn>>, Vec<Act>) = (Vec::new(), Vec::new());
        for count in [1, 2, 3, 3, 2, 1] {
            groups.push(rest.by_ref().take(count).map(|(label, icon, tip, enabled, act)| {
                acts.push(act);
                Btn { label, icon, tip, role: Role::Secondary, enabled }
            }).collect());
        }
        let refs: Vec<&[Btn]> = groups.iter().map(Vec::as_slice).collect();
        if let Some(act) = stage::button_groups(ui, screen, cap_y, &refs).and_then(|k| acts.into_iter().nth(k)) {
            match act {
                Act::Save => answer = Answer::Save,
                Act::Step(d) => answer = Answer::Step(d),
                Act::Close => answer = Answer::Close,
                Act::ZoomOut => button_zoom = 1.0 / STEP,
                Act::ZoomIn => button_zoom = STEP,
                Act::Fit => fit_again = true,
                Act::Crop => open_crop = true,
                Act::Split => open_split = true,
                Act::Straighten => open_straighten = true,
                Act::Text => open_text = true,
                Act::Black => open_black = true,
            }
        }
        // a click beside the page and the buttons closes (html: the click must hit the dialog itself)
        if bg.clicked() && matches!(answer, Answer::Waiting) {
            if let Some(p) = bg.interact_pointer_pos() {
                if !image.contains(p) && p.y < y {
                    answer = Answer::Close;
                }
            }
        }
    });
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
    } else if open_text {
        *view = PvView::default();
        view.text = TextEdit::start(page, false);
        ctx.request_repaint();
    } else if open_black {
        *view = PvView::default();
        view.text = TextEdit::start(page, true);
        ctx.request_repaint();
    } else if fit_again {
        *view = PvView::default();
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
            answer = Answer::Close;
        } else if left {
            answer = Answer::Step(-1);
        } else if right {
            answer = Answer::Step(1);
        }
    }
    answer
}
