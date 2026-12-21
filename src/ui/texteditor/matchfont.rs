//! "Match my fonts" (v9.56): the first line of the picked words is drawn in every installed font and the closest
//! three are named. All on this PC, off the UI thread.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use eframe::egui;
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::prelude::{FontRef, LocationRef, MetadataProvider, Size};
use skrifa::string::StringId;

use super::findfont;
use crate::model::page::Page;
use crate::textedit::fontmatch::{Mask, Target};

/// Letter size of the drawn candidates, in pixels: finer than the grid they are compared on.
const PX: f32 = 96.0;
/// Larger files are skipped (huge CJK collections).
const MAX_FILE: u64 = 40 << 20;
/// More characters do not tell fonts apart better.
const MAX_CHARS: usize = 60;

/// One run at a time.
static BUSY: AtomicBool = AtomicBool::new(false);

/// Frees `BUSY` when the thread ends, also by a panic.
struct Busy;
impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

/// Glyph outlines as polygons, y down, moved right by `dx`.
struct Pen {
    contours: Vec<Vec<(f32, f32)>>,
    dx: f32,
    last: (f32, f32),
}

impl Pen {
    fn to(&mut self, x: f32, y: f32) {
        self.last = (x, y);
        if let Some(c) = self.contours.last_mut() {
            c.push((x + self.dx, -y));
        }
    }
}

impl OutlinePen for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        self.contours.push(Vec::new());
        self.to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.to(x, y);
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        let a = self.last;
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            let u = 1.0 - t;
            self.to(u * u * a.0 + 2.0 * u * t * cx0 + t * t * x, u * u * a.1 + 2.0 * u * t * cy0 + t * t * y);
        }
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let a = self.last;
        for i in 1..=12 {
            let t = i as f32 / 12.0;
            let u = 1.0 - t;
            let (k0, k1, k2, k3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.to(k0 * a.0 + k1 * cx0 + k2 * cx1 + k3 * x, k0 * a.1 + k1 * cy0 + k2 * cy1 + k3 * y);
        }
    }

    fn close(&mut self) {}
}

/// `text` in this face; `None` = a letter is missing or cannot be drawn.
fn draw(font: &FontRef<'_>, text: &str) -> Option<Mask> {
    let size = Size::new(PX);
    let (charmap, metrics) = (font.charmap(), font.glyph_metrics(size, LocationRef::default()));
    let outlines = font.outline_glyphs();
    let mut pen = Pen { contours: Vec::new(), dx: 0.0, last: (0.0, 0.0) };
    for c in text.chars() {
        let glyph = charmap.map(c)?;
        if !c.is_whitespace() {
            outlines.get(glyph)?.draw(DrawSettings::unhinted(size, LocationRef::default()), &mut pen).ok()?;
        }
        pen.dx += metrics.advance_width(glyph)?;
    }
    Mask::fill(&pen.contours)
}

fn name(font: &FontRef<'_>) -> Option<String> {
    let get = |id| font.localized_strings(id).english_or_first().map(|s| s.chars().collect::<String>());
    let family = get(StringId::FAMILY_NAME)?;
    Some(match get(StringId::SUBFAMILY_NAME) {
        Some(style) if style != "Regular" => format!("{family} {style}"),
        _ => family,
    })
}

fn files() -> Vec<PathBuf> {
    let system = std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from).join("Fonts");
    let own = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Fonts"));
    let mut out = Vec::new();
    for dir in std::iter::once(system).chain(own) {
        let Ok(list) = std::fs::read_dir(dir) else { continue };
        for entry in list.flatten() {
            let path = entry.path();
            let kind = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
            let small = entry.metadata().is_ok_and(|m| m.len() <= MAX_FILE);
            if small && matches!(kind.as_deref(), Some("ttf" | "otf" | "ttc")) {
                out.push(path);
            }
        }
    }
    out
}

/// The three best names of all installed faces.
fn best(target: &Target, text: &str) -> Vec<(f32, String)> {
    let mut top: Vec<(f32, String)> = Vec::new();
    for path in files() {
        let Ok(data) = std::fs::read(&path) else { continue };
        // a plain font file has face 0 only; a collection ends at the first index it lacks
        for face in 0..64 {
            let Ok(font) = FontRef::from_index(&data, face) else { break };
            let Some(mask) = draw(&font, text) else { continue };
            let score = target.score(&mask);
            let Some(name) = name(&font) else { continue };
            if top.iter().any(|t| t.1 == name && t.0 >= score) {
                continue;
            }
            top.retain(|t| t.1 != name);
            top.push((score, name));
            top.sort_by(|a, b| b.0.total_cmp(&a.0));
            top.truncate(3);
        }
    }
    top
}

fn matched(page: &Page, area: [f32; 4], text: &str) -> Result<String, String> {
    // almost no margin: the lines above and below must stay out
    let img = findfont::word(page, area, 0.05)?;
    let luma: Vec<u8> = img.pixels().map(|p| ((u32::from(p.0[0]) * 299 + u32::from(p.0[1]) * 587 + u32::from(p.0[2]) * 114) / 1000) as u8).collect();
    let word = Mask::from_gray(img.width() as usize, img.height() as usize, &luma).ok_or_else(|| "No letters seen in the box.".to_owned())?;
    let top = best(&Target::new(&word), text);
    if top.is_empty() {
        return Err("No installed font has all these letters.".to_owned());
    }
    let names: Vec<String> = top.iter().map(|(score, name)| format!("{name} ({:.0}%)", score * 100.0)).collect();
    Ok(format!("Closest installed fonts: {}", names.join(", ")))
}

/// `area` = the box (x0, y0, x1, y1 as shares of the page), `text` its words in `lines` lines.
pub(super) fn start(ctx: &egui::Context, page: Arc<Page>, picked: Option<usize>, area: [f32; 4], text: &str, lines: usize) {
    let first: String = text.lines().next().unwrap_or_default().trim().chars().take(MAX_CHARS).collect();
    if first.chars().filter(|c| !c.is_whitespace()).count() < 2 {
        findfont::say(ctx, picked, "Pick a box with at least two letters.".to_owned());
        return;
    }
    if BUSY.swap(true, Ordering::AcqRel) {
        findfont::say(ctx, picked, "Still comparing the last box. Try again in a moment.".to_owned());
        return;
    }
    let mut line = area;
    line[3] = area[1] + (area[3] - area[1]) / lines.max(1) as f32;
    findfont::say(ctx, picked, "Comparing with the installed fonts\u{2026}".to_owned());
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _busy = Busy;
        let text = matched(&page, line, &first).unwrap_or_else(|why| why);
        findfont::say(&ctx, picked, text);
    });
}
