//! Draws one page card: frame, thumbnail, name, badge, tick box and hover strip. Child of `grid.rs`.

use super::*;

/// Draws one card. Returns the frame around its page.
pub(super) fn card(ui: &mut egui::Ui, rect: Rect, cell: &Cell, item: &Item, thumb_img: Option<Thumb>, action: &mut Option<Action>, started: &mut Option<usize>) -> Rect {
    let (m, index, show_orig) = (cell.m, cell.index, cell.show_orig);
    let page = &item.page;
    let id = Id::unique(("card", page.id));
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let hovered = cell.hovered;
    if response.drag_started_by(PointerButton::Primary) {
        *started = Some(index);
    }
    if response.clicked() {
        let (ctrl, shift) = ui.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift));
        *action = Some(Action::Click { index, ctrl, shift });
    }
    // right click: the page in the preview window (v9.49)
    if response.secondary_clicked() {
        *action = Some(Action::Preview(index));
    }
    let mut painter = ui.painter().clone();
    if cell.faded {
        painter.multiply_opacity(drag::DRAG_OPACITY);
    }
    let thumb = Rect::from_min_size(rect.min + vec2(PAD, PAD), vec2(m.card_w - 2.0 * PAD, m.thumb_h));
    // the page as fitted in the thumb box: frame, tint and tick follow it
    let sheet = thumb_img.as_ref().map_or(thumb, |img| fit(thumb, img, item.rot));
    if let Some(img) = thumb_img {
        draw_thumb(&painter, thumb, img, item.rot);
    } else {
        painter.rect_filled(thumb, 4.0, theme::BG);
        if let Some(no) = page.pdf_page_no() {
            // no thumbnail yet: a PDF card shows its page number, like the html before the render
            painter.text(thumb.center(), Align2::CENTER_CENTER, no.to_string(), theme::regular(22.4), theme::MUTED);
        } else if matches!(page.src, PageSrc::Blank { .. }) {
            // html: the thumb box of a blank page says "Blank"
            painter.text(thumb.center(), Align2::CENTER_CENTER, "Blank", theme::regular(22.4), theme::MUTED);
        }
    }
    if item.sel {
        painter.rect_filled(sheet, 0.0, Color32::from_rgba_unmultiplied(30, 110, 235, 44));
    }
    // one line only: blue when selected or under the keys (thicker under the keys)
    let frame = sheet.expand(FRAME);
    let line = if cell.ring {
        Stroke::new(2.5, theme::ACCENT_TEXT)
    } else if item.sel {
        Stroke::new(1.5, theme::ACCENT_TEXT)
    } else if hovered {
        Stroke::new(1.0, theme::MUTED)
    } else {
        Stroke::new(1.0, theme::LINE2)
    };
    painter.rect_stroke(frame, 8.0, line, StrokeKind::Inside);
    if item.sel {
        tick_box(&painter, sheet.min + vec2(6.0, 6.0));
    }

    // file name, then the page number right under it
    let name_w = m.card_w - 2.0 * PAD - 4.0;
    let galley = name_galley(&painter, page, name_w);
    let name_box = Rect::from_min_size(pos2(rect.left() + PAD + 2.0, thumb.bottom() + INNER_GAP), vec2(name_w, galley.size().y));
    painter.galley(pos2(rect.center().x, name_box.top()), galley, theme::TEXT);
    let number_at = pos2(rect.center().x, name_box.bottom() + LINE_H / 2.0);
    let number_colour = if item.sel { theme::ACCENT_TEXT } else { theme::TEXT };
    painter.text(number_at, Align2::CENTER_CENTER, (cell.number + 1).to_string(), theme::semibold(12.5), number_colour);

    // original file type and size, bottom left of the thumb: a picture's own file, or the biggest picture of a PDF page
    if show_orig {
        let text = match &page.src {
            PageSrc::Image { source } => match &source.kind {
                SourceKind::Image { info, .. } => {
                    let tip = format!("Original picture: {} \u{b7} {} \u{d7} {} px \u{b7} {}", info.kind.label(), info.w, info.h, fmt_size(source.bytes));
                    Some((Cow::Owned(format!("{} \u{b7} {}", info.kind.label(), fmt_size(source.bytes))), Cow::Owned(tip)))
                }
                _ => None,
            },
            // read from the page, not cloned: the tip is only copied when it is shown (R44)
            PageSrc::Pdf { .. } => page.badge.get().and_then(|b| b.as_ref()).map(|(t, tip)| (Cow::Borrowed(t.as_str()), Cow::Borrowed(tip.as_str()))),
            PageSrc::Blank { .. } => None,
        };
        if let Some((text, tip)) = text {
            let g = painter.layout_no_wrap(text.into_owned(), theme::semibold(10.88), Color32::from_rgb(0xdb, 0xe3, 0xf0));
            let badge = Rect::from_min_size(pos2(sheet.left() + 6.0, sheet.bottom() - 6.0 - 22.0), vec2(g.size().x + 14.0, 22.0));
            painter.rect_filled(badge, 11.0, Color32::from_rgba_unmultiplied(15, 17, 21, 209));
            painter.galley(badge.center() - g.size() / 2.0, g, theme::TEXT);
            ui.interact(badge, id.with("badge"), Sense::hover()).on_hover_ui(|ui| {
                ui.label(&*tip);
            });
        }
    }

    ui.interact(name_box, id.with("name"), Sense::hover()).on_hover_ui(|ui| {
        ui.label(card_tip(page));
    });
    frame
}

/// The file name, then page number or pixel size in muted text: centred, on two lines at most inside `width`, ending
/// in an ellipsis when it is longer. Shared by the card and the dragged card.
pub(super) fn name_galley(painter: &egui::Painter, page: &Page, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    job.wrap = TextWrapping { max_width: width.max(1.0), max_rows: 2, ..Default::default() };
    job.halign = egui::Align::Center;
    let font = theme::regular(12.48);
    job.append(page.name(), 0.0, TextFormat { font_id: font.clone(), color: theme::TEXT, ..Default::default() });
    job.append(&name_suffix(page), 0.0, TextFormat { font_id: font, color: theme::MUTED, ..Default::default() });
    painter.layout_job(job)
}

/// Muted text after the file name on the card: page number of a PDF page, pixel size of a picture.
fn name_suffix(page: &Page) -> String {
    match &page.src {
        PageSrc::Pdf { index, .. } => format!(" \u{b7} p.{}", index + 1),
        PageSrc::Image { .. } => format!(" \u{b7} {}\u{d7}{}", page.w as u32, page.h as u32),
        PageSrc::Blank { .. } => String::new(),
    }
}

/// Tooltip of a card (name and size), built only while the pointer is on it (R44).
fn card_tip(page: &Page) -> String {
    let name = page.name();
    match &page.src {
        PageSrc::Pdf { index, .. } => format!(
            "{} \u{b7} page {} \u{b7} {} \u{d7} {} pt ({} \u{d7} {} mm)",
            name,
            index + 1,
            page.w.round(),
            page.h.round(),
            (page.w * 25.4 / 72.0).round(),
            (page.h * 25.4 / 72.0).round()
        ),
        PageSrc::Image { .. } => format!("{} \u{b7} {} \u{d7} {} px", name, page.w as u32, page.h as u32),
        PageSrc::Blank { .. } => name.to_owned(),
    }
}

/// Where the strip goes: right of the frame; where the grid ends there, left of it, so that it does not cover the page.
pub(super) fn strip_rect(frame: Rect, area: Rect) -> Rect {
    let right = frame.right() + STRIP_OFF;
    let x = if right + STRIP_W <= area.right() { right } else { (frame.left() - STRIP_OFF - STRIP_W).max(area.left()) };
    let h = 5.0 * STRIP_BTN + 2.0 * STRIP_PAD;
    // a low page in the last row: the strip moves up, so that delete is not cut off
    let y = frame.top().min(area.bottom() - h).max(area.top());
    Rect::from_min_size(pos2(x, y), vec2(STRIP_W, h))
}

/// Rotate clockwise, rotate counter-clockwise, preview, duplicate, delete last (user s160). Nothing lies on the page
/// itself.
pub(super) fn strip(ui: &mut egui::Ui, at: Rect, index: usize, page: u64, action: &mut Option<Action>) {
    let id = Id::unique(("strip", page));
    // takes the pointer from whatever lies under the strip
    ui.interact(at, id, Sense::click_and_drag());
    ui.painter().rect(at, 5.0, theme::SURF, Stroke::new(1.0, theme::LINE2), StrokeKind::Inside);
    let set: [(&str, Glyph, &str); 5] = [
        ("rotr", Glyph::RotR, "Rotate clockwise"),
        ("rotl", Glyph::RotL, "Rotate counter-clockwise"),
        ("expand", Glyph::Expand, "Preview"),
        ("copy", Glyph::Copy, "Duplicate page"),
        ("x", Glyph::Trash, "Remove"),
    ];
    let mut y = at.top() + STRIP_PAD;
    for (name, icon, tip) in set {
        let rect = Rect::from_min_size(pos2(at.center().x - STRIP_BTN / 2.0, y), vec2(STRIP_BTN, STRIP_BTN));
        // delete is red at rest (destructive buttons rule)
        if button(ui, rect, id.with(name), icon, tip, name == "x") {
            *action = Some(match name {
                "rotr" => Action::Rotate(index, 1),
                "rotl" => Action::Rotate(index, 3),
                "x" => Action::Remove(index),
                "expand" => Action::Preview(index),
                _ => Action::Duplicate(index),
            });
        }
        y += STRIP_BTN;
    }
}

/// One button of the strip: a plain icon. Hover: blue tint and white icon; delete is red at rest, with a red tint on
/// hover.
fn button(ui: &mut egui::Ui, rect: Rect, id: Id, icon: Glyph, tip: &str, danger: bool) -> bool {
    let response = ui.interact(rect, id, Sense::click());
    let painter = ui.painter();
    let (mut fill, mut line, mut colour) = (Color32::TRANSPARENT, Color32::TRANSPARENT, if danger { theme::ERR } else { theme::TEXT });
    if response.hovered() {
        if danger {
            (fill, line, colour) = (theme::mix(theme::ERR, theme::SURF2, 0.22), theme::ERR, theme::ERR);
        } else {
            (fill, line, colour) = (theme::mix(theme::ACCENT, theme::SURF2, 0.38), theme::ACCENT_TEXT, Color32::WHITE);
        }
    }
    painter.rect(rect, 8.0, fill, Stroke::new(1.0, line), StrokeKind::Inside);
    glyph::draw_with(painter, Rect::from_center_size(rect.center(), vec2(STRIP_ICON, STRIP_ICON)), icon, colour, 1.6);
    let clicked = response.clicked();
    response.on_hover_cursor(CursorIcon::PointingHand).on_hover_text(tip);
    clicked
}

/// The tick box of a selected page: blue rounded square with a white tick, 16 px, top left at `at`.
fn tick_box(painter: &egui::Painter, at: egui::Pos2) {
    painter.rect_filled(Rect::from_min_size(at, vec2(16.0, 16.0)), 3.0, theme::ACCENT);
    let p = |x: f32, y: f32| at + vec2(x, y);
    painter.add(egui::Shape::line(vec![p(3.5, 8.5), p(6.5, 11.5), p(12.5, 4.5)], Stroke::new(2.0, Color32::WHITE)));
}
