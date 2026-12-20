//! The words field of the text tool (E3c, E5): split out of `texteditor.rs`, no change in behaviour.

use eframe::egui::RichText;

use super::*;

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
    /// Font family index (`textedit::FAMILY_NAMES`).
    pub(super) family: u8,
    /// A new box (E5): where it goes, in page points. `None` = the words of box `i`.
    pub(super) at: Option<(f64, f64)>,
    /// An added box being retyped: its index in `TextEdit::added`.
    pub(super) which: Option<usize>,
    /// Width of an added box in points, and the cover under it: on or off, and the colour (E6a).
    pub(super) wide: f32,
    pub(super) cover: bool,
    pub(super) cover_rgb: [u8; 3],
    /// The field still has to take the focus.
    pub(super) fresh: bool,
}

/// The field over the box while its words are typed (double click): Ctrl+Enter or `Set words` keeps them, Esc or `Cancel` drops
/// them. The words are kept in the box's edit with its place and size (`BoxEdit::at`, `size`); the same text as the page's = no change.
pub(super) fn typing_ui(ctx: &egui::Context, edit: &mut TextEdit, found: &Found, plain: &Page, fit: Rect) {
    let Some(Typing { i, mut buf, mut size, mut align, mut own, mut rgb, mut bold, mut italic, mut family, at, which, mut wide, mut cover, mut cover_rgb, fresh }) = edit.typing.take() else { return };
    let b = found.boxes.get(i);
    let v = View { fit, w_pt: plain.w, h_pt: plain.h };
    let (left, right, top, rows) = match (b, at) {
        (Some(b), _) => {
            let q = quad(b, &matrix_of(&edit.edits, &b.calls), &v);
            let left = q.iter().map(|p| p.x).fold(f32::MAX, f32::min);
            let right = q.iter().map(|p| p.x).fold(f32::MIN, f32::max);
            let top = q.iter().map(|p| p.y).fold(f32::MAX, f32::min);
            (left, right, top, b.lines)
        }
        (None, Some(p)) => {
            let s = v.screen(p);
            (s.x, s.x + 260.0, s.y, 3)
        }
        (None, None) => return,
    };
    let (mut ok, mut cancel) = (false, false);
    let new_box = b.is_none();
    let (title, what) = if !new_box {
        ("Change the words", "Type the new words for this text box. The look below applies to all of it. Set words keeps them, Cancel drops them.")
    } else if which.is_some() {
        ("Change the new text", "Change the words or the look of the text you added. Set words keeps it, Cancel drops the change.")
    } else {
        ("New text box", "Type the words, choose how they look, then Set words. The text is added to the page here; drag it to move it, double click it to change it.")
    };
    // Nothing in here opens a popup (a list or a colour picker): it would open behind this layer. Fonts are buttons and
    // colours are swatches.
    egui::Area::new(Id::unique("text edit words")).order(Order::Tooltip).fixed_pos(pos2(left, top)).constrain(true).show(ctx, |ui| {
        egui::Frame::window(ui.style()).inner_margin(egui::Margin::same(12)).show(ui, |ui| {
            ui.set_width(((right - left).max(0.0)).clamp(380.0, 520.0));
            ui.strong(title);
            ui.add(egui::Label::new(RichText::new(what).weak().small()).wrap());
            ui.add_space(4.0);
            let field = ui.add(egui::TextEdit::multiline(&mut buf).desired_width(f32::INFINITY).desired_rows(rows.clamp(2, 12)));
            if fresh {
                field.request_focus();
            }
            ui.add_space(6.0);
            egui::Grid::new("text edit look").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("Font");
                ui.horizontal(|ui| {
                    for (k, name) in textedit::FAMILY_NAMES.iter().enumerate() {
                        let tip = if k == 0 { "Auto: the first of Arial, Segoe UI, Calibri that has the style" } else { "Use this Windows font; the letters used are stored in the file. Refused if it has no bold or italic when you ask for one." };
                        ui.selectable_value(&mut family, k as u8, *name).on_hover_text(tip);
                    }
                });
                ui.end_row();
                ui.label("Size");
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut size).range(4.0..=400.0).speed(0.2).suffix(" pt")).on_hover_text("Letter size in points. Drag or type.");
                    ui.toggle_value(&mut bold, RichText::new("B").strong()).on_hover_text("Bold");
                    ui.toggle_value(&mut italic, RichText::new("I").italics()).on_hover_text("Italic");
                });
                ui.end_row();
                ui.label("Align");
                ui.horizontal(|ui| {
                    for (a, label, tip) in [(Align::Left, "Left", "Lines start at the left edge of the box"), (Align::Centre, "Centre", "Lines are centred in the box"), (Align::Right, "Right", "Lines end at the right edge of the box")] {
                        ui.selectable_value(&mut align, a, label).on_hover_text(tip);
                    }
                });
                ui.end_row();
                ui.label("Colour");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut own, "Own colour").on_hover_text("Off: the colour the text has now (black for new text). On: pick one.");
                    if own {
                        swatches(ui, &mut rgb);
                    }
                });
                ui.end_row();
                if at.is_some() {
                    ui.label("Width");
                    ui.add(egui::DragValue::new(&mut wide).range(10.0..=2000.0).speed(1.0).suffix(" pt")).on_hover_text("Lines wrap at this width. 72 pt = 1 inch.");
                    ui.end_row();
                    ui.label("Cover");
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut cover, "Cover what is under").on_hover_text("Paints a rectangle under the text first, so old text or a scan under it is hidden (not removed from the file).");
                        if cover {
                            swatches(ui, &mut cover_rgb);
                        }
                    });
                    ui.end_row();
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.weak("Ctrl+Enter sets, Esc cancels.");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let set = egui::Button::new(RichText::new("Set words").color(Color32::WHITE)).fill(theme::ACCENT);
                    ok = ui.add(set).on_hover_text("Keep these words and this look (Ctrl+Enter)").clicked();
                    cancel = ui.button("Cancel").on_hover_text("Drop the change (Esc)").clicked();
                });
            });
        });
    });
    let (set, esc) = ctx.input(|i| (i.modifiers.command && i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    if (ok || set) && b.is_none() {
        // a new box (E5): empty words add nothing
        let text = buf.replace("\r\n", "\n");
        if let (Some(p), false) = (at, text.trim().is_empty()) {
            let (size, rgb, width, cover) = (f64::from(size), own.then_some(rgb), f64::from(wide), cover.then_some(cover_rgb));
            if let Some(old) = which.and_then(|k| edit.added.get_mut(k)) {
                // retyped: the place stays
                *old = NewBox { text, at: old.at, size, width, align, rgb, bold, italic, family, cover };
                edit.pick_new = which;
            } else {
                edit.added.push(NewBox { text, at: p, size, width, align, rgb, bold, italic, family, cover });
                edit.pick_new = Some(edit.added.len() - 1);
            }
        }
    } else if let (true, Some(b)) = (ok || set, b) {
        let text = buf.replace("\r\n", "\n");
        // a changed size or alignment counts even when the words are the same
        let same = text == b.text && (size - b.size * v.h_pt).abs() < 0.01 && align == Align::Left && !own && !bold && !italic && family == 0;
        let new = (!same).then_some(text);
        let r = bounds(b, &v);
        let (size, width, rgb) = (f64::from(size), r[2] - r[0], own.then_some(rgb));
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
            }
            None => {
                if new.is_some() {
                    edit.edits.push(BoxEdit { calls: b.calls.clone(), t: textedit::IDENTITY, keep: true, text: new, at: (r[0], r[1]), size, width, align, rgb, bold, italic, family });
                }
            }
        }
    } else if !(cancel || esc) {
        edit.typing = Some(Typing { i, buf, size, align, own, rgb, bold, italic, family, at, which, wide, cover, cover_rgb, fresh: false });
    }
}


/// Colours to pick from, and the three numbers of the colour for any other.
const SWATCHES: [[u8; 3]; 8] = [[0, 0, 0], [255, 255, 255], [200, 30, 30], [30, 140, 60], [30, 80, 200], [240, 200, 30], [120, 120, 120], [230, 120, 20]];

fn swatches(ui: &mut egui::Ui, rgb: &mut [u8; 3]) {
    for c in SWATCHES {
        let on = *rgb == c;
        let stroke = Stroke::new(if on { 2.0 } else { 1.0 }, if on { theme::ACCENT } else { Color32::from_gray(120) });
        let button = egui::Button::new("").fill(Color32::from_rgb(c[0], c[1], c[2])).stroke(stroke).min_size(vec2(18.0, 18.0));
        if ui.add(button).on_hover_text("Use this colour").clicked() {
            *rgb = c;
        }
    }
    for (v, name) in rgb.iter_mut().zip(["Red", "Green", "Blue"]) {
        ui.add(egui::DragValue::new(v).range(0.0..=255.0).speed(1.0)).on_hover_text(format!("{name}, 0 to 255"));
    }
}
