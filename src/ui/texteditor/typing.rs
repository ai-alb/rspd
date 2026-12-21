//! The words field of the text tool (E3c, E5): split out of `texteditor.rs`, no change in behaviour.

use eframe::egui::RichText;

use super::*;
use crate::textedit::catalog;

/// Width of the looks box in the side panel: the panel less its 16 pt sides and the 8 pt margin of the box.
const WIDTH: f32 = chrome::PANEL_W - 48.0;

/// The words being typed in a box (double click).
#[derive(Clone)]
pub(super) struct Typing {
    pub(super) i: usize,
    pub(super) buf: String,
    /// Font size in points and the alignment shown in the popup.
    pub(super) size: f32,
    pub(super) align: Align,
    /// Own colour: on or off, and the colour shown.
    pub(super) own: bool,
    pub(super) rgb: [u8; 3],
    /// Bold and italic toggles shown.
    pub(super) bold: bool,
    pub(super) italic: bool,
    /// Font family id (`textedit::catalog`), 0 = as the PDF has it (new boxes: Arial).
    pub(super) family: u16,
    /// A new box (E5): where it goes, in page points. `None` = the words of box `i`.
    pub(super) at: Option<(f64, f64)>,
    /// An added box being retyped: its index in `TextEdit::added`.
    pub(super) which: Option<usize>,
    /// Width of an added box in points, and the cover under it: on or off, and the colour (E6a).
    pub(super) wide: f32,
    pub(super) cover: bool,
    pub(super) cover_rgb: [u8; 3],
    /// A line the OCR reader found (E6c): its box on the page and whether its old picture is erased (filled with paper).
    pub(super) erase: Option<(textedit::Redact, bool)>,
    /// The field still has to take the focus.
    pub(super) fresh: bool,
    /// A new box (v9.35): its width fits the words and grows while they are typed; the right handle makes it fixed (it wraps then).
    pub(super) auto: bool,
}

/// The words typed on the page itself (v8.2, design.md "v8.2"): a box at the place and width of the text, the letters at the
/// size they will have, and the looks in the panel at the right (v9.38). No dialog. Ctrl+Enter, `Done` or a
/// click outside keeps the words, Esc or `Cancel` drops them. The words are kept in the box's edit with its place and size
/// (`BoxEdit::at`, `size`); the same text as the page's = no change. The letters shown are the program's own font: the font
/// of the page shows after the words are kept.
/// `panel` = (the side panel, the y under its head): the looks of the words stand there.
pub(super) fn typing_ui(ctx: &egui::Context, edit: &mut TextEdit, found: &Found, plain: &Arc<Page>, fit: Rect, area: Rect, panel: (Rect, f32)) {
    let Some(Typing { i, mut buf, mut size, mut align, mut own, mut rgb, mut bold, mut italic, mut family, at, which, mut wide, mut cover, mut cover_rgb, mut erase, fresh, mut auto }) = edit.typing.take() else { return };
    let b = found.boxes.get(i);
    let v = View { fit, w_pt: plain.w, h_pt: plain.h };
    // screen pixels in one point of the page
    let k = fit.width() / plain.w.max(1.0);
    let px = (size * k).clamp(6.0, 240.0);
    // the installed font the PDF's name means (v9.61), the fonts were read with the boxes
    let pdf_font = b.map_or("", |b| b.font.as_str());
    let named = catalog::get().matching(pdf_font).map_or(0, |m| m.family);
    // not on this PC (or no name: a scan): the installed font that looks closest to the words (v9.65)
    let mut guessed = 0;
    let mut comparing = false;
    if family == 0 && named == 0 && which.is_none() {
        let asked = match (b, erase) {
            (Some(b), _) if !b.text.is_empty() => Some(matchfont::guess(ctx, plain, [b.x0, b.y0, b.x1, b.y1], &b.text, b.lines, Some(style_of(&b.font)))),
            (None, Some((r, _))) => {
                let pad = scan::ERASE_PAD;
                let (w, h) = (f64::from(plain.w.max(1.0)), f64::from(plain.h.max(1.0)));
                let area = [(r.at.0 + pad) / w, (r.at.1 + pad) / h, (r.at.0 + r.w - pad) / w, (r.at.1 + r.h - pad) / h].map(|v| v as f32);
                Some(matchfont::guess(ctx, plain, area, &buf, 1, None))
            }
            _ => None,
        };
        match asked {
            Some(Some((Some((id, gb, gi)), first))) => {
                // a scan line has no style of its own: take the match's, once
                if first && b.is_none() {
                    (bold, italic) = (gb, gi);
                }
                if catalog::get().face(id, bold, italic).is_some() {
                    guessed = id;
                }
            }
            Some(None) => comparing = true,
            _ => {}
        }
    }
    let same_as_pdf = if named != 0 { named } else { guessed };
    // a list open at the start of the frame: Esc closes it, not the words
    let listing = egui::Popup::is_any_open(ctx);
    // the font that is chosen, for real (v9.35): the file the export embeds, bold and italic at once
    let key = textedit::edit_key(if family == 0 { same_as_pdf } else { family }, bold, italic);
    let font = theme::edit_font(ctx, key, px);
    // a new box fits its words (or the hint while empty), up to the page edge: width in points from the export's own
    // advances, the screen font stands in until the file is read
    let auto_pt = |x: f64, buf: &str, size: f32| {
        let sample = if buf.is_empty() { "Type here" } else { buf };
        let em = theme::edit_bytes(key).and_then(|f| textedit::text_width(&f, sample));
        let words = em.map_or_else(|| ctx.fonts_mut(|f| f.layout_no_wrap(sample.to_owned(), font.clone(), Color32::WHITE).rect.width()) / k.max(1e-3), |em| em as f32 * size);
        (words + 0.1 * size).clamp(size, (plain.w - x as f32).max(size))
    };
    let (left, top, width_px, rows) = match (b, at) {
        (Some(b), _) => {
            let q = quad(bounds(b, &v), &matrix_of(&edit.edits, &b.calls), &v);
            let left = q.iter().map(|p| p.x).fold(f32::MAX, f32::min);
            let right = q.iter().map(|p| p.x).fold(f32::MIN, f32::max);
            let top = q.iter().map(|p| p.y).fold(f32::MAX, f32::min);
            (left, top, (right - left).max(80.0), b.lines)
        }
        (None, Some(p)) => {
            let s = v.screen(p);
            if auto {
                wide = auto_pt(p.0, &buf, size);
            }
            (s.x, s.y, wide * k, 1)
        }
        (None, None) => return,
    };
    let (mut ok, mut cancel) = (false, false);
    let new_box = b.is_none();
    // the words keep the colour they have on the page while they are typed
    let now = if own { rgb } else { b.and_then(|b| b.rgb).unwrap_or([0, 0, 0]) };
    let text_colour = Color32::from_rgb(now[0], now[1], now[2]);
    // a new box lets the page show through; the words of a box of the page hide the old words while they are typed
    // light words (on a dark page) would vanish on white paper
    let light = u32::from(now[0]) * 3 + u32::from(now[1]) * 6 + u32::from(now[2]) > 2000;
    let paper = if cover { Color32::from_rgb(cover_rgb[0], cover_rgb[1], cover_rgb[2]) } else if light { Color32::from_gray(70) } else { Color32::WHITE };
    let fill = if new_box && !cover { Color32::TRANSPARENT } else { paper };
    let mut field_id = None;
    let mut shown_rows = 1;
    // not pushed back into the window by egui: the field stays on its words, and what is past the page area is cut off,
    // so it never lies over the panel or the bar (v9.62)
    let editor = egui::Area::new(Id::unique("text edit inline")).order(Order::Foreground).constrain(false).fixed_pos(pos2(left - 3.0, top - 3.0)).show(ctx, |ui| {
        ui.set_clip_rect(area);
        let frame = egui::Frame::NONE.fill(fill).stroke(Stroke::new(1.5, theme::ACCENT)).inner_margin(egui::Margin::same(2));
        let shown = frame.show(ui, |ui| {
            ui.set_width(width_px);
            let hint = RichText::new("Type here").color(Color32::from_gray(150));
            let place = match align {
                Align::Left => egui::Align2::LEFT_TOP,
                Align::Centre => egui::Align2::CENTER_TOP,
                Align::Right => egui::Align2::RIGHT_TOP,
            };
            // while the width follows the words nothing wraps (a typed letter would wrap for one frame before the box grows)
            let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| {
                let wrap = if auto { f32::INFINITY } else { wrap };
                let mut job = egui::text::LayoutJob::simple(text.as_str().to_owned(), font.clone(), text_colour, wrap);
                if let Some(b) = b.filter(|b| !own && b.colours.len() > 1) {
                    job = coloured(text.as_str(), &b.tints, &b.colours, &font, wrap);
                }
                // the line step of the export
                for section in &mut job.sections {
                    section.format.line_height = Some(px * 1.2);
                }
                job.halign = place.x();
                ui.ctx().fonts_mut(|f| f.layout_job(job))
            };
            let out = egui::TextEdit::multiline(&mut buf)
                .font(font.clone())
                .layouter(&mut layouter)
                .text_color(text_colour)
                .frame(egui::Frame::NONE)
                .margin(egui::Margin::ZERO)
                .align(place)
                .hint_text(hint)
                .desired_width(width_px)
                .desired_rows(rows.clamp(1, 24))
                .show(ui);
            field_id = Some(out.response.id);
            shown_rows = out.galley.rows.len();
            if fresh {
                out.response.request_focus();
            }
        });
        let r = shown.response.rect;
        if at.is_some() {
            // the right edge is a handle: drag it to change the width the lines wrap at (Acrobat: drag a side handle)
            let grip = Rect::from_center_size(pos2(r.right(), r.center().y), vec2(10.0, 26.0_f32.min(r.height().max(14.0))));
            let drag = ui.interact(grip, Id::unique("text edit width"), Sense::drag());
            if drag.hovered() || drag.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }
            ui.painter().rect_filled(grip.shrink2(vec2(2.0, 0.0)), 3.0, theme::ACCENT);
            if drag.dragged() {
                wide = (wide + drag.drag_delta().x / k.max(1e-3)).clamp(20.0, 2000.0);
                auto = false;
            }
        }
        r
    });
    let box_rect = editor.inner;
    // the looks of the words: in the panel at the right (v9.38, as Acrobat)
    let mut bar_changed = false;
    let bar = egui::Area::new(Id::unique("text edit panel")).order(Order::Foreground).fixed_pos(pos2(panel.0.left() + 16.0, panel.1)).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(8)).show(ui, |ui| {
            ui.set_width(WIDTH);
            ui.label(RichText::new("Format text").strong());
            ui.add_space(6.0);
            ui.label("Font");
            if comparing {
                ui.label("Finding the closest font\u{2026}");
            }
            if !pdf_font.is_empty() {
                let note = if named == 0 { " (not installed)" } else { "" };
                ui.add(egui::Label::new(format!("In the PDF: {pdf_font}{note}")).wrap()).on_hover_text("The font name stored in the file. Find this font searches the web for it.");
            }
            bar_changed |= font_list(ui, &mut family, pdf_font, named, guessed);
            ui.add_space(6.0);
            ui.label("Size");
            ui.horizontal(|ui| {
                if ui.button("\u{2212}").on_hover_text("Smaller letters").clicked() {
                    size = (size - 1.0).max(4.0);
                    bar_changed = true;
                }
                bar_changed |= ui.add(egui::DragValue::new(&mut size).range(4.0..=400.0).speed(0.2).suffix(" pt")).on_hover_text("Letter size in points. Drag or type.").changed();
                if ui.button("+").on_hover_text("Larger letters").clicked() {
                    size = (size + 1.0).min(400.0);
                    bar_changed = true;
                }
            });
            ui.add_space(6.0);
            ui.label("Style and alignment");
            ui.horizontal(|ui| {
                bar_changed |= ui.toggle_value(&mut bold, RichText::new("B").strong()).on_hover_text("Bold").changed();
                bar_changed |= ui.toggle_value(&mut italic, RichText::new("I").italics()).on_hover_text("Italic").changed();
                ui.separator();
                for (a, tip) in [(Align::Left, "Lines start at the left edge of the box"), (Align::Centre, "Lines are centred in the box"), (Align::Right, "Lines end at the right edge of the box")] {
                    if align_button(ui, a, align == a).on_hover_text(tip).clicked() {
                        align = a;
                        bar_changed = true;
                    }
                }
            });
            ui.add_space(6.0);
            ui.label("Colour");
            ui.horizontal_wrapped(|ui| {
                let as_is = ui.selectable_label(!own, "Auto").on_hover_text("The colour the text has now (black for new text)");
                if as_is.clicked() {
                    own = false;
                    bar_changed = true;
                }
                if swatches(ui, &mut rgb, own) {
                    own = true;
                    bar_changed = true;
                }
            });
            if at.is_some() {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    bar_changed |= ui.checkbox(&mut cover, "Cover").on_hover_text("Paints a rectangle under the text first, so old text or a scan under it is hidden (not removed from the file).").changed();
                    if cover {
                        bar_changed |= ui.color_edit_button_srgb(&mut cover_rgb).on_hover_text("Colour of the rectangle").changed();
                    }
                });
                if let Some((_, on)) = erase.as_mut() {
                    bar_changed |= ui.checkbox(on, "Erase old picture").on_hover_text("Replaces the old picture of the line with the paper round it, in the page picture, so no old pixels stay under the new words. Text hidden under the line (an OCR layer) stays.").changed();
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                let set = egui::Button::new(RichText::new("Done").color(Color32::WHITE)).fill(theme::ACCENT);
                ok = ui.add(set).on_hover_text("Keep these words and this look (Ctrl+Enter, or click outside the box)").clicked();
                cancel = ui.button("Cancel").on_hover_text("Drop the change (Esc)").clicked();
            });
        });
    });
    if bar_changed {
        if let Some(id) = field_id {
            ctx.memory_mut(|m| m.request_focus(id));
        }
    }
    // a click outside the box and the bar keeps the words (not while a list of the panel is open, and not in the frame that opened the field)
    let outside = !fresh
        && !egui::Popup::is_any_open(ctx)
        && ctx.input(|i| i.pointer.primary_pressed() && i.pointer.interact_pos().is_some_and(|p| !box_rect.expand(8.0).contains(p) && !bar.response.rect.contains(p)));
    ok |= outside;
    let (set, esc) = ctx.input(|i| (i.modifiers.command && i.key_pressed(Key::Enter), i.key_pressed(Key::Escape) && !listing));
    if (ok || set) && b.is_none() {
        // a new box (E5): empty words add nothing
        let text = buf.replace("\r\n", "\n");
        if let (Some(p), false) = (at, text.trim().is_empty()) {
            // the words may have changed since the width was taken
            if auto {
                wide = auto_pt(p.0, &text, size);
            }
            let fixed = !auto;
            // the font the words were shown in
            let family = if family == 0 { guessed } else { family };
            let (size, rgb, width, cover) = (f64::from(size), own.then_some(rgb), f64::from(wide), cover.then_some(cover_rgb));
            let erase = erase.and_then(|(r, on)| on.then_some(r));
            if let Some(old) = which.and_then(|k| edit.added.get_mut(k)) {
                // retyped: the place stays
                *old = NewBox { text, at: old.at, size, width, fixed, rows: shown_rows, turn: old.turn, align, rgb, bold, italic, family, cover, erase };
                edit.pick_new = which;
            } else {
                edit.added.push(NewBox { text, at: p, size, width, fixed, rows: shown_rows, turn: 0.0, align, rgb, bold, italic, family, cover, erase });
                edit.pick_new = Some(edit.added.len() - 1);
            }
            // one box is picked at a time: a click that ended the typing may have picked a box of the page
            edit.picked = None;
        }
    } else if let (true, Some(b)) = (ok || set, b) {
        let text = buf.replace("\r\n", "\n");
        // a changed size, alignment or look counts even when the words are the same
        let same = text == b.text && (size - b.size * v.h_pt).abs() < 0.01 && align == Align::Left && !own && (bold, italic) == style_of(&b.font) && family == 0;
        let new = (!same).then_some(text);
        let r = bounds(b, &v);
        let (size, rgb) = (f64::from(size), own.then_some(rgb));
        // a little room, so that unchanged words do not wrap over a rounding
        let width = r[2] - r[0] + if align == Align::Left { 0.25 * size } else { 0.0 };
        // where the new words will lie: the outline follows them (v9.61)
        let shown_key = textedit::edit_key(if family == 0 { same_as_pdf } else { family }, bold, italic);
        let ext = new.as_ref().and_then(|t| textedit::extent(shown_key, t, size, width, align));
        // the guess alone is no change: it goes with new words only
        let family = if family == 0 && new.is_some() { guessed } else { family };
        match slot(&edit.edits, &b.calls) {
            Some(k) => {
                let e = &mut edit.edits[k];
                e.text = new;
                e.at = (r[0], r[1]);
                e.size = size;
                e.width = width;
                e.align = align;
                e.rgb = rgb;
                e.bold = bold;
                e.italic = italic;
                e.family = family;
                e.ext = ext;
            }
            None => {
                if new.is_some() {
                    edit.edits.push(BoxEdit { calls: b.calls.clone(), t: textedit::IDENTITY, keep: true, text: new, at: (r[0], r[1]), size, width, align, rgb, bold, italic, family, ext });
                }
            }
        }
    } else if !(cancel || esc) {
        edit.typing = Some(Typing { i, buf, size, align, own, rgb, bold, italic, family, at, which, wide, cover, cover_rgb, erase, fresh: false, auto });
    }
}


/// Bold and italic of the PDF's font: of the installed face it means, else by the words of its name.
pub(super) fn style_of(pdf_font: &str) -> (bool, bool) {
    if let Some(m) = catalog::get().matching(pdf_font) {
        return (m.bold, m.italic);
    }
    let name = pdf_font.to_ascii_lowercase();
    (name.contains("bold"), name.contains("italic") || name.contains("oblique"))
}

/// The words in the colours their letters had (v9.65), given out as the export does (`textedit::tint_of`).
fn coloured(text: &str, old: &[(char, usize)], colours: &[[u8; 3]], font: &egui::FontId, wrap: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap;
    let mut tints = textedit::spread(old, text).into_iter();
    let mut last = old.first().map_or(0, |o| o.1);
    let mut buf = [0u8; 4];
    for c in text.chars() {
        if !c.is_whitespace() {
            last = tints.next().unwrap_or(last);
        }
        let [r, g, b] = colours.get(last).copied().unwrap_or([0, 0, 0]);
        job.append(c.encode_utf8(&mut buf), 0.0, egui::TextFormat::simple(font.clone(), Color32::from_rgb(r, g, b)));
    }
    job
}

/// All installed font families, with a field that filters them (v9.61). Arrows move, Enter picks (v9.65). True when
/// another one was chosen.
fn font_list(ui: &mut egui::Ui, family: &mut u16, pdf_font: &str, named: u16, guessed: u16) -> bool {
    let all = catalog::get();
    let auto = if named != 0 {
        format!("As PDF: {}", all.family_name(named).unwrap_or_default())
    } else if guessed != 0 {
        format!("Closest: {}", all.family_name(guessed).unwrap_or_default())
    } else if pdf_font.is_empty() {
        "Auto (Arial)".to_owned()
    } else {
        "Arial (stand-in)".to_owned()
    };
    let name = all.family_name(*family).unwrap_or(&auto).to_owned();
    let mut chosen = false;
    let state_id = Id::unique("text edit font filter");
    egui::ComboBox::from_id_salt("text edit family")
        .selected_text(name)
        .width(WIDTH)
        .height(360.0)
        // a click into the filter field must not close the list
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let frame = ui.ctx().cumulative_frame_nr();
            // filter, highlighted row, last frame the list was drawn
            let (mut filter, mut at, last): (String, usize, u64) = ui.ctx().data_mut(|d| d.get_temp(state_id)).unwrap_or_default();
            let opened = last + 1 < frame;
            if opened {
                filter.clear();
            }
            // taken before the field sees them
            let [down, up, page_down, page_up, enter] = ui.input_mut(|i| [Key::ArrowDown, Key::ArrowUp, Key::PageDown, Key::PageUp, Key::Enter].map(|k| i.consume_key(egui::Modifiers::NONE, k)));
            let field = ui.add(egui::TextEdit::singleline(&mut filter).hint_text("Type to find a font"));
            if opened {
                field.request_focus();
            }
            let want = filter.to_lowercase();
            let found = all.families.iter().enumerate().filter(|(_, n)| n.to_lowercase().contains(&want)).map(|(k, _)| (k + 1) as u16);
            let ids: Vec<u16> = want.is_empty().then_some(0).into_iter().chain(found).collect();
            if opened {
                at = ids.iter().position(|id| *id == *family).unwrap_or(0);
            } else if field.changed() {
                at = 0;
            }
            if down {
                at += 1;
            }
            if page_down {
                at += 10;
            }
            if up {
                at = at.saturating_sub(1);
            }
            if page_up {
                at = at.saturating_sub(10);
            }
            at = at.min(ids.len().saturating_sub(1));
            let moved = opened || field.changed() || down || up || page_down || page_up;
            let mut pick = if enter { ids.get(at).copied() } else { None };
            egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                for (n, &id) in ids.iter().enumerate() {
                    let row = ui.selectable_label(n == at, all.family_name(id).unwrap_or(&auto));
                    if n == at && moved {
                        row.scroll_to_me(Some(egui::Align::Center));
                    }
                    if row.clicked() {
                        pick = Some(id);
                    }
                }
            });
            if let Some(id) = pick {
                *family = id;
                chosen = true;
                ui.close();
            }
            ui.ctx().data_mut(|d| d.insert_temp(state_id, (filter, at, frame)));
        });
    chosen
}

/// Colours to pick from, and the colour picker of egui for any other.
const SWATCHES: [[u8; 3]; 6] = [[0, 0, 0], [255, 255, 255], [200, 30, 30], [30, 140, 60], [30, 80, 200], [240, 200, 30]];

/// Round colour buttons and a picker button. True when a colour was chosen.
fn swatches(ui: &mut egui::Ui, rgb: &mut [u8; 3], own: bool) -> bool {
    let mut chosen = false;
    for c in SWATCHES {
        let on = own && *rgb == c;
        let stroke = Stroke::new(if on { 2.0 } else { 1.0 }, if on { theme::ACCENT } else { Color32::from_gray(120) });
        let button = egui::Button::new("").fill(Color32::from_rgb(c[0], c[1], c[2])).stroke(stroke).corner_radius(9.0).min_size(vec2(18.0, 18.0));
        if ui.add(button).on_hover_text("Use this colour").clicked() {
            *rgb = c;
            chosen = true;
        }
    }
    chosen |= ui.color_edit_button_srgb(rgb).on_hover_text("Any other colour").changed();
    chosen
}

/// An alignment button: three short lines, left, centred or right.
fn align_button(ui: &mut egui::Ui, a: Align, on: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(24.0, 22.0), Sense::click());
    let visuals = ui.style().interact_selectable(&response, on);
    ui.painter().rect(rect, 4.0, visuals.weak_bg_fill, visuals.bg_stroke, StrokeKind::Inside);
    for (n, len) in [11.0_f32, 7.0, 11.0].into_iter().enumerate() {
        let y = rect.top() + 6.0 + n as f32 * 4.5;
        let x0 = match a {
            Align::Left => rect.left() + 6.0,
            Align::Centre => rect.center().x - len / 2.0,
            Align::Right => rect.right() - 6.0 - len,
        };
        ui.painter().line_segment([pos2(x0, y), pos2(x0 + len, y)], Stroke::new(1.5, visuals.fg_stroke.color));
    }
    response
}
