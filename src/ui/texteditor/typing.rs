//! The words field of the text tool (E3c, E5): split out of `texteditor.rs`, no change in behaviour.

use eframe::egui::RichText;

use super::*;
use crate::textedit::{catalog, embedded};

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
/// click outside or Esc keeps the words, `Cancel` drops them. The words are kept in the box's edit with its place and size
/// (`BoxEdit::at`, `size`); the same text as the page's = no change. The letters shown are the program's own font: the font
/// of the page shows after the words are kept.
/// `panel` = (the side panel, the y under its head): the looks of the words stand there.
pub(super) fn typing_ui(ctx: &egui::Context, edit: &mut TextEdit, found: &Found, plain: &Arc<Page>, fit: Rect, area: Rect, panel: (Rect, f32)) {
    let Some(Typing { i, mut buf, mut size, mut align, mut own, mut rgb, mut bold, mut italic, mut family, at, which, mut wide, mut cover, mut cover_rgb, mut erase, fresh, mut auto }) = edit.typing.take() else { return };
    let b = found.boxes.get(i);
    let v = View { fit, w_pt: plain.w, h_pt: plain.h };
    // screen pixels in one point of the page
    let k = fit.width() / plain.w.max(1.0);
    let px = (size * k).clamp(6.0, 1000.0);
    // words kept in the PDF's own font open as "as PDF" again
    if embedded::is(family) {
        family = 0;
    }
    // the installed font the PDF's name means (v9.61), the fonts were read with the boxes
    let pdf_font = b.map_or("", |b| b.font.as_str());
    let named = catalog::get().matching(pdf_font).map_or(0, |m| m.family);
    // not on this PC (or no name: a scan): the installed font that looks closest to the words (v9.65)
    let mut guessed = 0;
    let mut comparing = false;
    // not installed, but in the file with every letter typed so far (v9.72)
    let own_font = b.filter(|b| named == 0 && b.emb != 0 && (bold, italic) == style_of(&b.font) && embedded::covers(b.emb, &buf)).map_or(0, |b| b.emb);
    if own_font != 0 {
        guessed = own_font;
    } else if family == 0 && named == 0 && which.is_none() {
        let asked = match (b, erase) {
            (Some(b), _) if !b.text.is_empty() => {
                // one answer for one PDF font (v9.71): compare its largest words, whichever of its boxes is open
                let weight = |x: &TextBox| x.size * x.text.chars().count() as f32;
                let b = found.boxes.iter().filter(|x| !b.font.is_empty() && x.font == b.font).max_by(|x, y| weight(x).total_cmp(&weight(y))).unwrap_or(b);
                Some(matchfont::guess(ctx, plain, [b.x0, b.y0, b.x1, b.y1], &b.text, b.lines, Some(style_of(&b.font))))
            }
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
    // the field's own letters are never shown: `typed::draw` shows the words (s116)
    // no font file yet: the field's letters stay visible
    let hidden = theme::edit_bytes(key).is_some();
    // the words keep the colour they have on the page while they are typed
    let now = if own { rgb } else { b.and_then(|b| b.rgb).unwrap_or([0, 0, 0]) };
    let text_colour = Color32::from_rgb(now[0], now[1], now[2]);
    // a new box lets the page show through; the words of a box of the page hide the old words while they are typed
    // light words (on a dark page) would vanish on white paper
    let light = u32::from(now[0]) * 3 + u32::from(now[1]) * 6 + u32::from(now[2]) > 2000;
    let paper = if cover { Color32::from_rgb(cover_rgb[0], cover_rgb[1], cover_rgb[2]) } else if light { Color32::from_gray(70) } else { Color32::WHITE };
    let fill = if new_box && !cover { Color32::TRANSPARENT } else { paper };
    // hidden letters must wrap where the shown ones do: at the export's width and by its rule (0 = no wrap)
    let wrap_em = if auto {
        0.0
    } else {
        let pt = b.map_or(f64::from(wide), |b| {
            let r = bounds(b, &v);
            r[2] - r[0] + if align == Align::Left { 0.25 * f64::from(size) } else { 0.0 }
        });
        pt / f64::from(size.max(0.1)) * 1000.0
    };
    let mut field_id = None;
    let mut shown_rows = 1;
    // not pushed back into the window by egui: the field stays on its words, and what is past the page area is cut off,
    // so it never lies over the panel or the bar (v9.62)
    let editor = egui::Area::new(Id::unique("text edit inline")).order(Order::Foreground).constrain(false).fixed_pos(pos2(left - 3.0, top - 3.0)).show(ctx, |ui| {
        ui.set_clip_rect(area);
        // see through, or a selection would hide the words under the field
        ui.visuals_mut().selection.bg_fill = Color32::from_rgba_unmultiplied(0x25, 0x63, 0xeb, 0x55);
        // egui repaints selected letters in this colour, which would show the field's own letters
        if hidden {
            ui.visuals_mut().selection.stroke.color = Color32::TRANSPARENT;
        }
        let frame = egui::Frame::NONE.fill(fill).stroke(Stroke::new(1.5, theme::ACCENT)).inner_margin(egui::Margin::same(2));
        let shown = frame.show(ui, |ui| {
            ui.set_width(width_px);
            // the hint sets the height of the empty box, and the caret is cut to it: the words' own font
            let hint = RichText::new("Type here").font(font.clone()).color(Color32::from_gray(150));
            let place = match align {
                Align::Left => egui::Align2::LEFT_TOP,
                Align::Centre => egui::Align2::CENTER_TOP,
                Align::Right => egui::Align2::RIGHT_TOP,
            };
            // while the width follows the words nothing wraps (a typed letter would wrap for one frame before the box grows)
            let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, wrap: f32| {
                let broken = if hidden { typed::broken(text.as_str(), key, wrap_em) } else { None };
                let wrap = if auto || broken.is_some() { f32::INFINITY } else { wrap };
                let shown = broken.as_deref().unwrap_or(text.as_str());
                let mut job = egui::text::LayoutJob::simple(shown.to_owned(), font.clone(), if hidden { Color32::TRANSPARENT } else { text_colour }, wrap);
                if let Some(b) = b.filter(|b| !hidden && !own && b.colours.len() > 1) {
                    job = coloured(text.as_str(), &b.tints, &b.colours, &font, wrap);
                }
                // the line step of the export
                for section in &mut job.sections {
                    section.format.line_height = Some(px * 1.2);
                }
                // the export places letters by their own widths, without kerning. egui shapes one section at a time, so one
                // section per letter gives the same places: the caret, the selection and the wraps then fit the drawn words
                if hidden && !shown.is_empty() {
                    if let Some(format) = job.sections.first().map(|s| s.format.clone()) {
                        let mut apart = egui::text::LayoutJob::default();
                        apart.wrap = job.wrap.clone();
                        for (n, c) in shown.chars().enumerate() {
                            let mut format = format.clone();
                            // unseen (no background): only keeps neighbours from being joined into one section
                            format.expand_bg = 1.0 + (n % 2) as f32 * 0.01;
                            apart.append(c.encode_utf8(&mut [0; 4]), 0.0, format);
                        }
                        job = apart;
                    }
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
            if hidden {
                // the width the export wraps at
                let pt = b.map_or(f64::from(wide), |b| {
                    let r = bounds(b, &v);
                    r[2] - r[0] + if align == Align::Left { 0.25 * f64::from(size) } else { 0.0 }
                });
                let mut colours = vec![now];
                if let Some(b) = b.filter(|b| !own && b.colours.len() > 1) {
                    let mut last = b.tints.first().map_or(0, |o| o.1);
                    let mut tints = textedit::spread(&b.tints, &buf).into_iter();
                    colours = buf.chars().filter(|c| !c.is_whitespace()).map(|_| {
                        last = tints.next().unwrap_or(last);
                        b.colours.get(last).copied().unwrap_or([0, 0, 0])
                    }).collect();
                }
                let base = if b.is_none() { 0.93 } else { 0.8 };
                typed::draw(ui, &typed::Words { text: &buf, key, at: (left, top), px, width: (pt * f64::from(px / size.max(0.1))) as f32, align, base, colours: &colours });
            }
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
    // the looks of the words: in the panel at the right (v9.38, as Acrobat; flat sections and the foot since v9.68)
    let all = catalog::get();
    let auto_name = if named != 0 {
        format!("As PDF: {}", all.family_name(named).unwrap_or_default())
    } else if own_font != 0 {
        format!("As PDF: {pdf_font} (from the file)")
    } else if guessed != 0 {
        format!("Closest: {}", all.family_name(guessed).unwrap_or_default())
    } else if pdf_font.is_empty() {
        "Auto (Arial)".to_owned()
    } else {
        "Arial (stand-in)".to_owned()
    };
    let note = if comparing {
        "Finding the closest font\u{2026}".to_owned()
    } else if pdf_font.is_empty() {
        String::new()
    } else {
        let why = if named != 0 || own_font != 0 {
            ""
        } else if b.is_some_and(|b| b.emb != 0) {
            " (not installed; the copy in the file lacks a letter or style used here)"
        } else {
            " (not installed)"
        };
        format!("In the PDF: {pdf_font}{why}")
    };
    let bar = egui::Area::new(Id::unique("text edit panel")).order(Order::Foreground).fixed_pos(pos2(panel.0.left(), panel.1)).constrain(false).show(ctx, |ui| {
        ui.set_min_size(vec2(panel.0.width(), (panel.0.bottom() - panel.1).max(0.0)));
        let name = |id: u16| all.family_name(id).unwrap_or_default().to_owned();
        let before = style::Style { family: name(family), size, bold, italic, align, rgb: own.then_some(rgb) };
        let words = format::Words {
            families: &all.families,
            auto: &auto_name,
            note: &note,
            family: &mut family,
            size: &mut size,
            bold: &mut bold,
            italic: &mut italic,
            align: &mut align,
            own: &mut own,
            rgb: &mut rgb,
            cover: at.is_some().then_some((&mut cover, &mut cover_rgb)),
            erase: erase.as_mut().map(|e| &mut e.1),
        };
        let out = format::show(ui, panel.0, panel.1, words);
        style::note(&before, &style::Style { family: name(family), size, bold, italic, align, rgb: own.then_some(rgb) });
        out
    });
    // a press on the page layer below raises it over the field and the panel (all Foreground): put them back on top.
    // Not while a list or colour picker is open, it must stay above.
    if !listing && !egui::Popup::is_any_open(ctx) {
        ctx.move_to_top(editor.response.layer_id);
        ctx.move_to_top(bar.response.layer_id);
    }
    let (mut bar_changed, done, dropped) = (bar.inner.changed, bar.inner.done, bar.inner.cancel);
    ok |= done;
    cancel |= dropped;
    bar_changed &= !(done || dropped);
    if bar_changed {
        if let Some(id) = field_id {
            ctx.memory_mut(|m| m.request_focus(id));
        }
    }
    // a click outside the box and the panel keeps the words (not while a list of the panel is open, and not in the frame that opened the field)
    let outside = !fresh
        && !egui::Popup::is_any_open(ctx)
        && ctx.input(|i| i.pointer.primary_pressed() && i.pointer.interact_pos().is_some_and(|p| !box_rect.expand(8.0).contains(p) && !panel.0.contains(p)));
    ok |= outside;
    // Esc keeps the words too (user, v9.69): only Cancel drops them
    let (set, esc) = ctx.input(|i| (i.modifiers.command && i.key_pressed(Key::Enter), i.key_pressed(Key::Escape) && !listing));
    ok |= esc;
    // the words put into the lists, as `Done` does; `Some` = the added box picked from then on
    let apply = |edits: &mut Vec<BoxEdit>, added: &mut Vec<NewBox>| -> Option<Option<usize>> {
        let text = buf.replace("\r\n", "\n");
        let Some(b) = b else {
            // a new box (E5): empty words add nothing
            let Some(p) = at.filter(|_| !text.trim().is_empty()) else {
                // an added box whose words were all taken out is gone (Undo brings it back)
                let k = which.filter(|k| at.is_some() && *k < added.len())?;
                added.remove(k);
                return Some(None);
            };
            // the words may have changed since the width was taken
            let wide = if auto { auto_pt(p.0, &text, size) } else { wide };
            let fixed = !auto;
            // the font the words were shown in
            let family = if family == 0 { guessed } else { family };
            let (size, rgb, width, cover) = (f64::from(size), own.then_some(rgb), f64::from(wide), cover.then_some(cover_rgb));
            let erase = erase.and_then(|(r, on)| on.then_some(r));
            if let Some((k, old)) = which.and_then(|k| added.get_mut(k).map(|o| (k, o))) {
                // retyped: the place stays
                *old = NewBox { text, at: old.at, size, width, fixed, rows: shown_rows, turn: old.turn, align, rgb, bold, italic, family, cover, erase };
                return Some(Some(k));
            }
            added.push(NewBox { text, at: p, size, width, fixed, rows: shown_rows, turn: 0.0, align, rgb, bold, italic, family, cover, erase });
            return Some(Some(added.len() - 1));
        };
        // a changed size, alignment or look counts even when the words are the same
        let same = text == b.text && (size - b.size * v.h_pt).abs() < 0.01 && align == b.align && !own && (bold, italic) == style_of(&b.font) && family == 0;
        let new = (!same).then_some(text);
        let r = bounds(b, &v);
        let (size, rgb) = (f64::from(size), own.then_some(rgb));
        // a little room, so that unchanged words do not wrap over a rounding
        let width = r[2] - r[0] + if align == Align::Left { 0.25 * size } else { 0.0 };
        // where the new words will lie: the outline follows them (v9.61)
        let shown_key = textedit::edit_key(if family == 0 { same_as_pdf } else { family }, bold, italic);
        let ext = new.as_ref().and_then(|t| textedit::extent(shown_key, t, size, width, align));
        // the guess alone is no change: it goes with new words only
        // a letter typed in this very frame may be one the file's font lacks
        let guessed = if embedded::is(guessed) && !embedded::covers(guessed, new.as_deref().unwrap_or("")) { 0 } else { guessed };
        let family = if family == 0 && new.is_some() { guessed } else { family };
        match slot(&*edits, &b.calls) {
            Some(k) => {
                let e = &mut edits[k];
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
                    edits.push(BoxEdit { calls: b.calls.clone(), t: textedit::IDENTITY, keep: true, text: new, at: (r[0], r[1]), size, width, align, rgb, bold, italic, family, ext });
                }
            }
        }
        None
    };
    if ok || set {
        if let Some(pick) = apply(&mut edit.edits, &mut edit.added) {
            edit.pick_new = pick;
            // one box is picked at a time: a click that ended the typing may have picked a box of the page
            if pick.is_some() {
                edit.picked = None;
            }
        }
    } else if !cancel {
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
