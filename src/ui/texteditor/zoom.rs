//! Zoom and pan of the text tool (v7.0, design.md "window use + Edit text zoom"): the same behaviour as the page preview.
//! Zoom 1 = the page fits the window; down to 0.4 the page gets smaller, so the handles of a box at the edge show. The wheel or a pinch over the page, the keys + - 0 and the buttons zoom; a drag on
//! the empty page moves it while it is zoomed.

use super::*;

/// Largest zoom. The render of a page has no side over 4096 px (`thumbs.rs`): beyond that the picture is scaled up.
pub(super) const ZOOM_MAX: f32 = 10.0;
/// Smallest zoom: the page smaller than the window leaves room round it for the handles of a box at its edge (v7.9).
pub(super) const ZOOM_MIN: f32 = 0.4;
/// One step of a key or a button.
pub(super) const STEP: f32 = 1.25;

#[derive(Clone, Copy)]
pub(super) struct Zoom {
    pub k: f32,
    /// Where the page centre is, relative to its centre at zoom 1.
    pub pan: Vec2,
}

impl Default for Zoom {
    fn default() -> Self {
        Self { k: 1.0, pan: Vec2::ZERO }
    }
}

impl Zoom {
    pub fn zoomed(&self) -> bool {
        self.k > 1.0 + 1e-4
    }

    /// True when the page is not shown at the size that fits (zoomed in or out).
    pub fn changed(&self) -> bool {
        (self.k - 1.0).abs() > 1e-4
    }

    /// Zooms by `factor` around `at` (the view centre when none), keeping the point under `at` where it is.
    pub fn by(&mut self, factor: f32, at: Option<Pos2>, fit: Rect, area: Rect) {
        let old = self.k;
        let new = (old * factor).clamp(ZOOM_MIN, ZOOM_MAX);
        if (new - old).abs() < 1e-4 {
            return;
        }
        let focus = at.unwrap_or_else(|| area.center());
        let base = fit.center();
        let centre = focus + (base + self.pan - focus) * (new / old);
        self.k = new;
        self.pan = centre - base;
    }

    /// Keeps the page edges from leaving the view; a side that is smaller than the view stays centred.
    pub fn clamp(&mut self, fit: Rect, area: Rect) {
        let size = fit.size() * self.k;
        let centre = fit.center() + self.pan;
        let fix = |c: f32, full: f32, lo: f32, hi: f32, home: f32| if full <= hi - lo { home } else { c.clamp(hi - full / 2.0, lo + full / 2.0) };
        let cx = fix(centre.x, size.x, area.left(), area.right(), fit.center().x);
        let cy = fix(centre.y, size.y, area.top(), area.bottom(), fit.center().y);
        self.pan = vec2(cx - fit.center().x, cy - fit.center().y);
    }

    /// The page box on the screen.
    pub fn rect(&self, fit: Rect) -> Rect {
        Rect::from_center_size(fit.center() + self.pan, fit.size() * self.k)
    }

    /// Wheel, pinch and keys. `keys` = false while the words field has the keyboard (wheel and pinch still zoom). `extra` = a factor from a button.
    pub fn input(&mut self, ctx: &egui::Context, fit: Rect, area: Rect, keys: bool, extra: f32) {
        let over = ctx.input(|i| i.pointer.hover_pos()).filter(|p| area.contains(*p));
        let (scroll, pinch, plus, minus, zero) = ctx.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta(), i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals), i.key_pressed(Key::Minus), i.key_pressed(Key::Num0)));
        let mut factor = extra;
        if over.is_some() {
            factor *= pinch * (scroll * 0.0025).exp();
        }
        if keys && plus {
            factor *= STEP;
        }
        if keys && minus {
            factor /= STEP;
        }
        if keys && zero {
            *self = Self::default();
        } else if (factor - 1.0).abs() > f32::EPSILON {
            self.by(factor, over, fit, area);
        }
        self.clamp(fit, area);
    }
}
