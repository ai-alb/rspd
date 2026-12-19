//! The line icons of the html version, drawn from their 24 x 24 coordinates.

use eframe::egui::{pos2, Color32, Painter, Pos2, Rect, Shape, Stroke};

#[derive(Clone, Copy)]
pub enum Glyph {
    Layers,
    Upload,
    Trash,
}

/// Draws `glyph` filling `rect` (square), with the html's stroke width of 2 units in 24.
pub fn draw(painter: &Painter, rect: Rect, glyph: Glyph, color: Color32) {
    let unit = rect.width() / 24.0;
    let stroke = Stroke::new(2.0 * unit, color);
    let at = |(x, y): (f32, f32)| -> Pos2 { pos2(rect.left() + x * unit, rect.top() + y * unit) };
    let lines: &[&[(f32, f32)]] = match glyph {
        Glyph::Layers => &[
            &[(12.0, 2.0), (2.0, 7.0), (12.0, 12.0), (22.0, 7.0), (12.0, 2.0)],
            &[(2.0, 17.0), (12.0, 22.0), (22.0, 17.0)],
            &[(2.0, 12.0), (12.0, 17.0), (22.0, 12.0)],
        ],
        Glyph::Upload => &[
            &[(21.0, 15.0), (21.0, 19.0), (19.0, 21.0), (5.0, 21.0), (3.0, 19.0), (3.0, 15.0)],
            &[(17.0, 8.0), (12.0, 3.0), (7.0, 8.0)],
            &[(12.0, 3.0), (12.0, 15.0)],
        ],
        Glyph::Trash => &[
            &[(3.0, 6.0), (21.0, 6.0)],
            &[(19.0, 6.0), (19.0, 20.0), (18.41, 21.41), (17.0, 22.0), (7.0, 22.0), (5.59, 21.41), (5.0, 20.0), (5.0, 6.0)],
            &[(8.0, 6.0), (8.0, 4.0), (8.59, 2.59), (10.0, 2.0), (14.0, 2.0), (15.41, 2.59), (16.0, 4.0), (16.0, 6.0)],
        ],
    };
    for line in lines {
        painter.add(Shape::line(line.iter().map(|&p| at(p)).collect(), stroke));
    }
}
