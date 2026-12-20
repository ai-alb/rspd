//! The help window (html `.help-pop`, CSS 73-98, markup 313-335): how it works, file types, shortcuts, two notes.
//! Opened by the Help button, the Help key or F1; closed by the same, the X or Esc. Only says what this build does.
//! `Edit shortcuts` (design S3): click a key cap, press the new key. Esc steps back: listening, editing, window.

use eframe::egui::{self, vec2, Align, Align2, Color32, Layout, Margin, RichText, Sense, Stroke};

use super::glyph::{self, Glyph};
use super::look::{self, Role};
use super::theme;
use crate::keys::{self, Act, KeyMap};

/// What the window remembers while it is open.
#[derive(Default)]
pub struct HelpState {
    /// The shortcut list is being edited.
    edit: bool,
    /// The action that waits for a key.
    listen: Option<Act>,
    /// A refused key: the action it was for and what to tell.
    note: Option<(Act, String)>,
    /// `Reset keys and settings` was clicked once.
    armed: bool,
    /// Frames shown: a click outside closes only after the first (the click that opened the window must not).
    age: u32,
}

impl HelpState {
    /// True while a key press is meant for a shortcut (the Help key must not close the window then).
    pub fn listening(&self) -> bool {
        self.listen.is_some()
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// What the window asks the app to do.
pub struct Out {
    pub close: bool,
    /// Reset keys and settings was confirmed.
    pub reset: bool,
}

/// Rows of the shortcut list: the key caps (`+` is drawn as plain text) and what they do.
fn rows(km: &KeyMap) -> Vec<(Vec<String>, String)> {
    let k = |a: Act| keys::label(km.get(a));
    let own = |text: &str| text.to_owned();
    let all_arrows = [Act::Left, Act::Right, Act::Up, Act::Down].iter().all(|&a| km.is_default_for(a));
    let arrows: Vec<String> = if all_arrows { vec![own("Arrows")] } else { [Act::Left, Act::Right, Act::Up, Act::Down].iter().map(|&a| k(a)).collect() };
    let alt_arrows: Vec<String> = if all_arrows { vec![own("Alt"), own("+"), own("Arrows")] } else { vec![own("Alt"), own("+"), k(Act::Left), k(Act::Right)] };
    let ctrl = |a: Act| vec![own("Ctrl"), own("+"), k(a)];
    vec![
        (vec![own("Drag")], own("on empty space: select pages")),
        (vec![own("Drag")], own("a page: move it (all selected pages together)")),
        (vec![own("Shift"), own("+"), own("Click")], own("select a range")),
        (vec![own("Ctrl"), own("+"), own("Click")], own("add or remove one page")),
        (arrows, own("move between pages")),
        (vec![k(Act::Select)], own("select the page in focus")),
        (alt_arrows, own("move the page in focus")),
        (vec![k(Act::Delete)], own("remove selected pages")),
        (vec![k(Act::Rotate)], format!("rotate right (Shift+{}: left)", k(Act::Rotate))),
        (vec![k(Act::Duplicate)], own("duplicate selected pages")),
        (ctrl(Act::All), own("select all")),
        (ctrl(Act::Undo), format!("undo (Ctrl+{}: redo)", k(Act::Redo))),
        (vec![own("Ctrl"), own("+"), own("V")], own("paste copied files or a picture")),
        (ctrl(Act::Export), own("create the PDF")),
        (vec![own("Ctrl"), own("+"), own("Wheel")], own("thumbnails bigger or smaller")),
        (vec![own("Preview")], own("preview a page (arrows, Esc)")),
        (vec![own("Wheel")], own("zoom the open preview (+ - 0)")),
        (vec![own("Crop")], own("in the preview: keep part of a picture (the rest is cut away); Auto trim puts the rectangle on the content. On a PDF page, Mode: Hide only hides the rest (it stays in the file), Mode: Remove deletes it from the exported file, Mode: Picture turns the page into a picture first (its text is lost) and crops that (Enter: apply, Esc: cancel). Select menu: Trim pages does it for many")),
        (vec![own("Split")], own("in the preview: cut a picture or a PDF page in two pages; Auto fold puts the line on the fold; on a PDF page Mode: Hide or Remove as for Crop (Enter, Esc)")),
        (vec![own("Straighten")], own("in the preview: turn a tilted picture straight, by hand or Auto (Enter, Esc). Select menu: Straighten pages does it for many, PDF pages too (there only the Select menu)")),
        (vec![own("Edit text")], own("in the preview, PDF pages: outlines the text boxes of the page, click one to see it, double click it to change its words, size, alignment, colour, bold / italic and font (typed on the page with a bar of looks above it: Ctrl+Enter or a click outside keeps it, Esc cancels), Add text then a click on the page puts a new box (drag it, double click it, Delete removes it), drag it to move it, drag a corner to scale it, drag the round handle to turn it (Shift: 15\u{b0} steps), Delete removes it, Read text finds the lines of a scanned page (needs the OCR files): double click a line to change its words (Erase old picture, on by default, fills the old picture of the line with the paper round it when you apply; text hidden under the line stays), Black box: drag on the page to draw a black box, click one and Delete removes it (Apply removes what lies under a box from the file: text, hidden text, parts of pictures (the picture becomes an RGB picture), lines and shapes, links, or stops and says why; bookmark titles and font files are not changed), Apply keeps the edit (Esc closes)")),
        (vec![own("Esc")], own("cancel a drag, clear the selection")),
        (vec![k(Act::Help)], own("this help")),
        (vec![own("F1")], own("this help")),
    ]
}

/// A key was pressed for `act`: take it, or say why not.
fn capture(st: &mut HelpState, km: &mut KeyMap, act: Act, key: egui::Key) {
    if act.with_ctrl() && key == egui::Key::V {
        st.note = Some((act, "Ctrl+V is paste. Press another key.".to_owned()));
    } else if !keys::allowed(act, key) {
        st.note = Some((act, format!("{} cannot be a shortcut. Press another key.", keys::label(key))));
    } else {
        match km.set(act, key) {
            Ok(()) => {
                st.listen = None;
                st.note = None;
            }
            Err(other) => st.note = Some((act, format!("{} is already used by: {}", keys::label(key), other.title()))),
        }
    }
}

/// Draws the window. `out.close` when it should close, `out.reset` when everything should go back to the defaults.
pub fn show(ctx: &egui::Context, st: &mut HelpState, km: &mut KeyMap) -> Out {
    let mut out = Out { close: false, reset: false };
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        if st.armed {
            st.armed = false;
        } else if st.listen.is_some() {
            st.listen = None;
            st.note = None;
        } else if st.edit {
            st.edit = false;
            st.note = None;
        } else {
            out.close = true;
        }
    }
    // a focused key cap would click again on Space, so the cap is not read in the frame that took a key
    let mut fresh = false;
    if let Some(act) = st.listen {
        let key = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key { key, pressed: true, repeat: false, .. } if *key != egui::Key::Escape => Some(*key),
                _ => None,
            })
        });
        if let Some(key) = key {
            capture(st, km, act, key);
            fresh = true;
        }
    }
    let shadow = egui::Shadow { offset: [0, 14], blur: 36, spread: 0, color: Color32::from_black_alpha(128) };
    let frame = egui::Frame::new()
        .fill(theme::SURF2)
        .stroke(Stroke::new(1.0, theme::LINE2))
        .corner_radius(12)
        .inner_margin(Margin::symmetric(18, 16))
        .shadow(shadow);
    // a box in the middle, not the whole window height: html `.help-pop` is max-height min(80vh, 640px); the header, the
    // reset button and the frame margins take about 112 px of that, the rest scrolls
    let screen = ctx.content_rect();
    let tall = ((screen.height() * 0.8).min(640.0) - 112.0).max(160.0);
    let wide = (screen.width() - 48.0).clamp(320.0, 600.0);
    let shown = egui::Window::new("Help")
        .id(egui::Id::unique("help window"))
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(wide);
            ui.horizontal(|ui| {
                ui.label(RichText::new("How it works").font(theme::semibold(16.8)).color(theme::TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if close_button(ui) {
                        out.close = true;
                    }
                    badge(ui, "Private \u{b7} runs on your device");
                });
            });
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(tall).auto_shrink([false, true]).show(ui, |ui| {
                steps(ui);
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    for kind in ["PDF", "JPG", "PNG", "WebP", "GIF", "BMP", "AVIF"] {
                        chip(ui, kind);
                    }
                });
                ui.add_space(6.0);
                ui.label(RichText::new("Scans: Export settings, OCR adds invisible searchable text to pages without text (English).").font(theme::regular(12.5)).color(theme::MUTED));
                ui.label(RichText::new("PDF: Export settings, Document info sets the title, author, subject and keywords of the file, or removes them all.").font(theme::regular(12.5)).color(theme::MUTED));
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("SHORTCUTS").font(theme::semibold(11.2)).color(theme::MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (text, tip) = if st.edit { ("Done", "Back to the list (Esc)") } else { ("Edit shortcuts", "Choose other keys") };
                        if look::flow(ui, Role::Secondary, None, text, tip, true) {
                            st.edit = !st.edit;
                            st.listen = None;
                            st.note = None;
                        }
                    });
                });
                ui.add_space(6.0);
                if st.edit {
                    edit_rows(ui, st, km, fresh);
                } else {
                    egui::Grid::new("help keys").num_columns(2).spacing([14.0, 8.0]).show(ui, |ui| {
                        for (caps, what) in rows(km) {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                for cap in &caps {
                                    if cap == "+" {
                                        ui.label(RichText::new("+").font(theme::regular(13.0)).color(theme::MUTED));
                                    } else {
                                        kbd(ui, cap);
                                    }
                                }
                            });
                            ui.label(RichText::new(what).font(theme::regular(13.0)).color(theme::MUTED));
                            ui.end_row();
                        }
                    });
                }
                ui.add_space(4.0);
                callout(ui, theme::ACCENT_TEXT, "New files land after the selected page, or at the end if nothing is selected.");
                callout(ui, Color32::from_rgb(0xf5, 0xb9, 0x4a), "Password-protected PDF? You are asked for the password when you add it.");
            });
            ui.add_space(10.0);
            let (text, tip) = if st.armed {
                ("Click again to reset", "Keys, thumbnail size and every remembered option go back to the defaults (Esc: no)")
            } else {
                ("Reset keys and settings", "Keys, thumbnail size and every remembered option; asks once more")
            };
            if look::flow(ui, Role::Danger, None, text, tip, true) {
                if st.armed {
                    out.reset = true;
                    st.clear();
                } else {
                    st.armed = true;
                }
            }
        });
    // a click outside the window closes it (not on the frame it opened, not while a key waits for its cap)
    if let Some(window) = shown {
        let outside = ctx.input(|i| i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|p| !window.response.rect.contains(p)));
        if outside && st.age > 0 && st.listen.is_none() {
            out.close = true;
        }
    }
    st.age = st.age.saturating_add(1);
    out
}

/// The X of the window header: 28 px square, muted cross, lit on hover (own look, the 36 px toolbar icon was too big for the title line).
fn close_button(ui: &mut egui::Ui) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
    let response = ui.interact(rect, ui.make_persistent_id("help close"), Sense::click());
    let hover = response.hovered();
    if hover {
        ui.painter().rect_filled(rect, 8.0, theme::SURF3);
    }
    glyph::draw(ui.painter(), rect.shrink(7.0), Glyph::X, if hover { theme::TEXT } else { theme::MUTED });
    let clicked = response.clicked();
    response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Close (Esc)");
    clicked
}

/// The edit list: one row per action with its key cap and a Reset link when the key is not the shipped one.
fn edit_rows(ui: &mut egui::Ui, st: &mut HelpState, km: &mut KeyMap, fresh: bool) {
    egui::Grid::new("help edit").num_columns(3).spacing([14.0, 8.0]).show(ui, |ui| {
        for act in keys::ALL {
            ui.label(RichText::new(act.title()).font(theme::regular(13.0)).color(theme::MUTED));
            let listening = st.listen == Some(act);
            let bad = matches!(&st.note, Some((a, _)) if *a == act);
            let text = if listening { "Press a key".to_owned() } else { keys::label(km.get(act)) };
            let (line, ink) = if bad {
                (theme::ERR, theme::ERR)
            } else if listening {
                (theme::ACCENT_TEXT, theme::ACCENT_TEXT)
            } else {
                (theme::LINE2, theme::TEXT)
            };
            let cap = egui::Button::new(RichText::new(text).font(theme::semibold(12.0)).color(ink))
                .fill(theme::SURF3)
                .stroke(Stroke::new(1.0, line))
                .corner_radius(6)
                .min_size(vec2(96.0, 24.0));
            if ui.add(cap).on_hover_text("Click, then press the new key").clicked() && !fresh {
                st.listen = Some(act);
                st.note = None;
            }
            if km.is_default_for(act) {
                ui.label("");
            } else {
                let link = egui::Button::new(RichText::new("Reset").font(theme::regular(12.5)).color(theme::ACCENT_TEXT)).frame(false);
                if ui.add(link).on_hover_text(format!("Back to {}", keys::label(act.default_key()))).clicked() && !fresh {
                    match km.reset(act) {
                        Ok(()) => {
                            st.note = None;
                            if st.listen == Some(act) {
                                st.listen = None;
                            }
                        }
                        Err(other) => st.note = Some((act, format!("{} is already used by: {}", keys::label(act.default_key()), other.title()))),
                    }
                }
            }
            ui.end_row();
        }
    });
    if let Some((_, text)) = &st.note {
        ui.add_space(6.0);
        ui.label(RichText::new(text.as_str()).font(theme::regular(13.0)).color(theme::ERR));
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if look::flow(ui, Role::Danger, None, "Reset all keys", "Every shortcut back to the shipped key", !km.is_default()) {
            km.reset_all();
            st.listen = None;
            st.note = None;
        }
    });
    ui.add_space(6.0);
    ui.label(RichText::new("Fixed: Esc, Enter, Backspace (remove), F1 (help), Ctrl+V (paste), Ctrl+Shift+Z (redo), Ctrl+Wheel, mouse.").font(theme::regular(12.5)).color(theme::MUTED));
}

/// The three steps side by side (html `.steps`).
fn steps(ui: &mut egui::Ui) {
    let set: [(Glyph, &str, &str); 3] = [
        (Glyph::Upload, "1 \u{b7} Add", "Drop, pick or paste PDFs, images or a folder."),
        (Glyph::Grid, "2 \u{b7} Arrange", "Drag to reorder, rotate, delete, duplicate."),
        (Glyph::FileP, "3 \u{b7} Save", "One PDF (Ctrl+S), or each page as an image."),
    ];
    ui.columns(3, |columns| {
        for (column, (icon, title, text)) in columns.iter_mut().zip(set) {
            egui::Frame::new()
                .fill(theme::SURF)
                .stroke(Stroke::new(1.0, theme::LINE))
                .corner_radius(12)
                .inner_margin(Margin::same(10))
                .show(column, |ui| {
                    ui.set_width(ui.available_width());
                    let (rect, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
                    ui.painter().rect_filled(rect, 10.0, theme::fade(theme::ACCENT, 0.2));
                    glyph::draw(ui.painter(), rect.shrink(8.0), icon, theme::ACCENT_TEXT);
                    ui.add_space(4.0);
                    ui.label(RichText::new(title).font(theme::semibold(13.6)).color(theme::TEXT));
                    ui.label(RichText::new(text).font(theme::regular(12.5)).color(theme::MUTED));
                });
        }
    });
}

/// The green pill (html `.badge`).
fn badge(ui: &mut egui::Ui, text: &str) {
    let green = Color32::from_rgb(0x5f, 0xd3, 0x8a);
    egui::Frame::new()
        .fill(theme::mix(green, theme::SURF2, 0.13))
        .stroke(Stroke::new(1.0, theme::mix(green, theme::SURF2, 0.35)))
        .corner_radius(99)
        .inner_margin(Margin::symmetric(10, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).font(theme::semibold(12.0)).color(green));
        });
}

/// A file type tag (html `.chips span`).
fn chip(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(theme::SURF)
        .stroke(Stroke::new(1.0, theme::LINE2))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).font(theme::semibold(11.5)).color(theme::MUTED));
        });
}

/// A key cap (html `kbd`).
fn kbd(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(theme::SURF3)
        .stroke(Stroke::new(1.0, theme::LINE2))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(7, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).font(theme::semibold(12.0)).color(theme::TEXT));
        });
}

/// A note box tinted with `colour` (html `.cal`).
fn callout(ui: &mut egui::Ui, colour: Color32, text: &str) {
    ui.add_space(6.0);
    egui::Frame::new()
        .fill(theme::mix(colour, theme::SURF2, 0.11))
        .stroke(Stroke::new(1.0, theme::mix(colour, theme::SURF2, 0.32)))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(11, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(text).font(theme::regular(13.0)).color(theme::TEXT));
        });
}
