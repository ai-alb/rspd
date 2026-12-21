//! The words while they are typed: their letters are drawn here from the export's font, at the export's places.
//! The words field itself stays invisible.

use std::hash::{Hash, Hasher};

use eframe::egui::{self, pos2, vec2, Color32, Rect};
use skrifa::outline::DrawSettings;
use skrifa::prelude::{FontRef, LocationRef, MetadataProvider, Size};

use super::matchfont::Pen;
use crate::textedit::{self, Align};
use crate::ui::theme;

pub(super) struct Words<'a> {
    pub text: &'a str,
    /// Font key (`textedit::edit_key`); its file is the one the field was given.
    pub key: u32,
    /// Top left of the box on screen, and the letter size in screen points.
    pub at: (f32, f32),
    pub px: f32,
    /// Box width in screen points, lines wrap there (0 = no wrap).
    pub width: f32,
    pub align: Align,
    /// First baseline below the top, in sizes.
    pub base: f32,
    /// Colour of each inked char; the last one serves the rest.
    pub colours: &'a [[u8; 3]],
}

/// `text` with the space at each of the export's line breaks turned into a line end (the char count stays), so the unseen
/// field breaks where the drawn words do. egui by itself also wraps for a space at the end; the export does not.
/// `max` = box width in 1/1000 em, 0 = no wrap.
pub(super) fn broken(text: &str, key: u32, max: f64) -> Option<String> {
    let file = theme::edit_bytes(key)?;
    let font = FontRef::from_index(&file.data, file.index).ok()?;
    let ppem = 1000.0;
    let (charmap, metrics) = (font.charmap(), font.glyph_metrics(Size::new(ppem), LocationRef::default()));
    let advance = |c: char| charmap.map(c).and_then(|g| metrics.advance_width(g)).map_or(0.0, f64::from);
    let paragraphs: Vec<String> = text
        .split('\n')
        .map(|para| {
            let mut out: Vec<char> = para.chars().collect();
            let mut at = 0;
            let lines = textedit::lines(para, max, advance);
            for line in lines.iter().take(lines.len().saturating_sub(1)) {
                at += line.1.len();
                let spaces = out.iter().skip(at).take_while(|c| **c == ' ' || **c == '\t').count();
                at += spaces;
                if let Some(c) = at.checked_sub(1).filter(|_| spaces > 0).and_then(|i| out.get_mut(i)) {
                    *c = '\n';
                }
            }
            out.into_iter().collect()
        })
        .collect();
    Some(paragraphs.join("\n"))
}

/// Draws the words. The picture is made again only when something changed.
pub(super) fn draw(ui: &egui::Ui, w: &Words) {
    let ctx = ui.ctx();
    let ppp = ctx.pixels_per_point();
    let ppem = w.px * ppp;
    let clip = ui.clip_rect();
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    (w.text, w.key, w.colours, w.align == Align::Centre, w.align == Align::Right).hash(&mut hash);
    for v in [w.at.0, w.at.1, ppem, w.width, w.base, clip.min.x, clip.min.y, clip.max.x, clip.max.y] {
        v.to_bits().hash(&mut hash);
    }
    let hash = hash.finish();
    let id = ui.scope_id().with("typed words");
    let kept = ctx.data(|d| d.get_temp::<(u64, egui::TextureHandle, Rect)>(id)).filter(|k| k.0 == hash);
    let (_, texture, rect) = match kept {
        Some(k) => k,
        None => {
            let Some((image, rect)) = render(w, ppp, clip) else { return };
            let made = (hash, ctx.load_texture("typed words", image, egui::TextureOptions::NEAREST), rect);
            ctx.data_mut(|d| d.insert_temp(id, made.clone()));
            made
        }
    };
    ui.painter().image(texture.id(), rect, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
}

/// The words as a picture, and the place on screen (whole pixels) it belongs to.
fn render(w: &Words, ppp: f32, clip: Rect) -> Option<(egui::ColorImage, Rect)> {
    let file = theme::edit_bytes(w.key)?;
    let font = FontRef::from_index(&file.data, file.index).ok()?;
    let ppem = w.px * ppp;
    let size = Size::new(ppem);
    let (charmap, metrics, outlines) = (font.charmap(), font.glyph_metrics(size, LocationRef::default()), font.outline_glyphs());
    let advance = |c: char| charmap.map(c).and_then(|g| metrics.advance_width(g)).map_or(0.0, |a| f64::from(a / ppem) * 1000.0);
    let max = f64::from(w.width / w.px) * 1000.0;
    let lines = textedit::lines(w.text, max, advance);
    let step = 1.2 * ppem;
    let widest = lines.iter().map(|l| l.0).fold(0.0, f64::max) as f32 / 1000.0 * ppem;
    let room = vec2(widest.max(w.width * ppp) + 2.0 * ppem, lines.len() as f32 * step + ppem);
    let full = Rect::from_min_size(pos2(w.at.0 - w.px, w.at.1 - 0.5 * w.px), room / ppp).intersect(clip);
    let (left, top) = ((full.min.x * ppp).floor(), (full.min.y * ppp).floor());
    let (width, height) = (((full.max.x * ppp).ceil() - left) as usize, ((full.max.y * ppp).ceil() - top) as usize);
    if !full.is_positive() || width == 0 || height == 0 || width > 4096 || height > 4096 {
        return None;
    }
    let mut rgba = vec![0u8; width * height * 4];
    for (row, (line, chars)) in lines.iter().enumerate() {
        let free = if max > 0.0 { (max - line).max(0.0) } else { 0.0 };
        let shift = match w.align {
            Align::Left => 0.0,
            Align::Centre => free / 2.0,
            Align::Right => free,
        };
        let base = w.at.1 * ppp - top + w.base * ppem + row as f32 * step;
        for &(c, x, ink) in chars {
            let Some(glyph) = charmap.map(c).and_then(|g| outlines.get(g)) else { continue };
            let x = w.at.0 * ppp - left + (shift + x) as f32 / 1000.0 * ppem;
            let mut pen = Pen { contours: Vec::new(), dx: 0.0, last: (0.0, 0.0) };
            if c.is_whitespace() || glyph.draw(DrawSettings::unhinted(size, LocationRef::default()), &mut pen).is_err() {
                continue;
            }
            for p in pen.contours.iter_mut().flatten() {
                *p = (p.0 + x, p.1 + base);
            }
            // only the glyph's own pixels are visited
            let points = || pen.contours.iter().flatten();
            let x0 = points().map(|p| p.0).fold(f32::INFINITY, f32::min).floor().max(0.0) as usize;
            let y0 = points().map(|p| p.1).fold(f32::INFINITY, f32::min).floor().max(0.0) as usize;
            let x1 = (points().map(|p| p.0).fold(0.0, f32::max).ceil() as usize).min(width);
            let y1 = (points().map(|p| p.1).fold(0.0, f32::max).ceil() as usize).min(height);
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            for p in pen.contours.iter_mut().flatten() {
                *p = (p.0 - x0 as f32, p.1 - y0 as f32);
            }
            let cover = textedit::coverage::coverage(&pen.contours, x1 - x0, y1 - y0);
            let [r, g, b] = w.colours.get(ink).or(w.colours.last()).copied().unwrap_or([0, 0, 0]);
            for (i, &a) in cover.iter().enumerate().filter(|p| *p.1 > 0) {
                let o = ((y0 + i / (x1 - x0)) * width + x0 + i % (x1 - x0)) * 4;
                let a = a.max(rgba[o + 3]);
                rgba[o..o + 4].copy_from_slice(&[r, g, b, a]);
            }
        }
    }
    let image = egui::ColorImage::from_rgba_unmultiplied([width, height], &rgba);
    Some((image, Rect::from_min_size(pos2(left / ppp, top / ppp), vec2(width as f32, height as f32) / ppp)))
}
