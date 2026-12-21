//! "Match my fonts" (v9.56): the first line of the picked words is drawn in every installed font and the closest
//! three are named. All on this PC, off the UI thread.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use eframe::egui;
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::prelude::{FontRef, LocationRef, MetadataProvider, Size};
use skrifa::string::StringId;

use super::findfont;
use crate::model::page::Page;
use crate::textedit::catalog;
use crate::textedit::fontmatch::{Mask, Target};

/// Letter size of the drawn candidates, in pixels: finer than the grid they are compared on.
const PX: f32 = 96.0;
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
pub(super) struct Pen {
    pub(super) contours: Vec<Vec<(f32, f32)>>,
    pub(super) dx: f32,
    pub(super) last: (f32, f32),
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

/// Shown name, family name, bold, italic.
fn name(font: &FontRef<'_>) -> Option<(String, String, bool, bool)> {
    let get = |id| font.localized_strings(id).english_or_first().map(|s| s.chars().collect::<String>());
    let family = get(StringId::FAMILY_NAME)?;
    let style = get(StringId::SUBFAMILY_NAME).unwrap_or_default();
    let lower = style.to_ascii_lowercase();
    let shown = if style.is_empty() || style == "Regular" { family.clone() } else { format!("{family} {style}") };
    Some((shown, family, lower.contains("bold"), lower.contains("italic") || lower.contains("oblique")))
}

/// The three best names of all installed faces; `style` = only faces that are (bold, italic).
fn best(target: &Target, text: &str, style: Option<(bool, bool)>) -> Vec<(f32, String, Guess)> {
    let mut top: Vec<(f32, String, Guess)> = Vec::new();
    for path in catalog::files() {
        let Ok(data) = std::fs::read(&path) else { continue };
        // a plain font file has face 0 only; a collection ends at the first index it lacks
        for face in 0..64 {
            let Ok(font) = FontRef::from_index(&data, face) else { break };
            let Some(mask) = draw(&font, text) else { continue };
            let score = target.score(&mask);
            let Some((name, family, bold, italic)) = name(&font) else { continue };
            if style.is_some_and(|s| s != (bold, italic)) {
                continue;
            }
            let Some(id) = catalog::get().family_id(&family) else { continue };
            if top.iter().any(|t| t.1 == name && t.0 >= score) {
                continue;
            }
            top.retain(|t| t.1 != name);
            top.push((score, name, (id, bold, italic)));
            top.sort_by(|a, b| b.0.total_cmp(&a.0));
            top.truncate(3);
        }
    }
    top
}

/// The installed faces closest to the words in `area` of the page.
fn compare(page: &Page, area: [f32; 4], text: &str, style: Option<(bool, bool)>) -> Result<Vec<(f32, String, Guess)>, String> {
    // almost no margin: the lines above and below must stay out
    let img = findfont::word(page, area, 0.05)?;
    let luma: Vec<u8> = img.pixels().map(|p| ((u32::from(p.0[0]) * 299 + u32::from(p.0[1]) * 587 + u32::from(p.0[2]) * 114) / 1000) as u8).collect();
    let word = Mask::from_gray(img.width() as usize, img.height() as usize, &luma).ok_or_else(|| "No letters seen in the box.".to_owned())?;
    Ok(best(&Target::new(&word), text, style))
}

fn matched(page: &Page, area: [f32; 4], text: &str) -> Result<String, String> {
    let top = compare(page, area, text, None)?;
    if top.is_empty() {
        return Err("No installed font has all these letters.".to_owned());
    }
    let names: Vec<String> = top.iter().map(|(score, name, _)| format!("{name} ({:.0}%)", score * 100.0)).collect();
    Ok(format!("Closest installed fonts: {}", names.join(", ")))
}

/// Family id, bold, italic of an installed face.
pub(super) type Guess = (u16, bool, bool);

#[derive(Clone, Copy)]
enum Asked {
    Running,
    /// The answer, and whether it was handed out before.
    Done(Option<Guess>, bool),
}

/// The first line of the words in `area`, and the area of that line.
fn first_line(area: [f32; 4], text: &str, lines: usize) -> (String, [f32; 4]) {
    let first = text.lines().next().unwrap_or_default().trim().chars().take(MAX_CHARS).collect();
    let mut line = area;
    line[3] = area[1] + (area[3] - area[1]) / lines.max(1) as f32;
    (first, line)
}

/// The closest installed font for words whose font the PC does not have (v9.65). Call every frame: the first call starts
/// the comparison off the UI thread, `None` = not there yet. The flag is true the first time the answer is given.
pub(super) fn guess(ctx: &egui::Context, page: &Arc<Page>, area: [f32; 4], text: &str, lines: usize, style: Option<(bool, bool)>) -> Option<(Option<Guess>, bool)> {
    let id = egui::Id::unique(("font guess", Arc::as_ptr(page) as usize, area.map(f32::to_bits), style));
    match ctx.data_mut(|d| d.get_temp::<Asked>(id)) {
        Some(Asked::Running) => return None,
        Some(Asked::Done(found, told)) => {
            if !told {
                ctx.data_mut(|d| d.insert_temp(id, Asked::Done(found, true)));
            }
            return Some((found, !told));
        }
        None => {}
    }
    let (first, line) = first_line(area, text, lines);
    if first.chars().filter(|c| !c.is_whitespace()).count() < 2 {
        return Some((None, false));
    }
    if BUSY.swap(true, Ordering::AcqRel) {
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
        return None;
    }
    ctx.data_mut(|d| d.insert_temp(id, Asked::Running));
    let (ctx, page) = (ctx.clone(), page.clone());
    std::thread::spawn(move || {
        let _busy = Busy;
        let found = crate::guard::run(|| compare(&page, line, &first, style)).ok().and_then(Result::ok).and_then(|top| top.first().map(|t| t.2));
        ctx.data_mut(|d| d.insert_temp(id, Asked::Done(found, false)));
        ctx.request_repaint();
    });
    None
}

/// `area` = the box (x0, y0, x1, y1 as shares of the page), `text` its words in `lines` lines.
pub(super) fn start(ctx: &egui::Context, page: Arc<Page>, picked: Option<usize>, area: [f32; 4], text: &str, lines: usize) {
    let (first, line) = first_line(area, text, lines);
    if first.chars().filter(|c| !c.is_whitespace()).count() < 2 {
        findfont::say(ctx, picked, "Pick a box with at least two letters.".to_owned());
        return;
    }
    if BUSY.swap(true, Ordering::AcqRel) {
        findfont::say(ctx, picked, "Still comparing the last box. Try again in a moment.".to_owned());
        return;
    }
    findfont::say(ctx, picked, "Comparing with the installed fonts\u{2026}".to_owned());
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _busy = Busy;
        let text = matched(&page, line, &first).unwrap_or_else(|why| why);
        findfont::say(&ctx, picked, text);
    });
}
