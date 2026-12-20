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
pub(super) pub(super) fn typing_ui(ctx: &egui::Context, edit: &mut TextEdit, found: &Found, plain: &Page, fit: Rect) {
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
    egui::Area::new(Id::unique("text edit words")).order(Order::Tooltip).fixed_pos(pos2(left, top)).show(ctx, |ui| {
        egui::Frame::window(ui.style()).show(ui, |ui| {
            let field = ui.add(egui::TextEdit::multiline(&mut buf).desired_width((right - left).max(260.0)).desired_rows(rows.clamp(2, 12)));
            if fresh {
                field.request_focus();
            }
            ui.horizontal(|ui| {
                ok = ui.button("Set words").clicked();
                cancel = ui.button("Cancel").clicked();
                ui.add(egui::DragValue::new(&mut size).range(4.0..=400.0).speed(0.2).suffix(" pt"));
                for (a, label) in [(Align::Left, "Left"), (Align::Centre, "Centre"), (Align::Right, "Right")] {
                    ui.selectable_value(&mut align, a, label);
                }
                ui.toggle_value(&mut bold, RichText::new("B").strong());
                ui.toggle_value(&mut italic, RichText::new("I").italics());
                egui::ComboBox::from_id_salt("text edit family").selected_text(textedit::FAMILY_NAMES[usize::from(family.min(5))]).show_ui(ui, |ui| {
                    for (k, name) in textedit::FAMILY_NAMES.iter().enumerate() {
                        ui.selectable_value(&mut family, k as u8, *name);
                    }
                });
            });
            if at.is_some() {
                ui.horizontal(|ui| {
                    ui.label("Width");
                    ui.add(egui::DragValue::new(&mut wide).range(10.0..=2000.0).speed(1.0).suffix(" pt"));
                    ui.checkbox(&mut cover, "Cover what is under");
                    if cover {
                        ui.color_edit_button_srgb(&mut cover_rgb);
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.checkbox(&mut own, "Own colour");
                if own {
                    ui.color_edit_button_srgb(&mut rgb);
                }
            });
            ui.weak("Ctrl+Enter sets, Esc cancels. Lines wrap at the width of the box.");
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

