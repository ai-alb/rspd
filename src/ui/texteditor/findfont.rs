//! "Find this font" (v9.54): the picked words as a picture on the clipboard and a font matcher page in the browser.
//! Nothing is uploaded by the app.

use std::borrow::Cow;
use std::sync::Arc;

use eframe::egui::{self, Id};

use crate::model::page::Page;

const SITE: &str = "https://www.fontspring.com/matcher";
/// Sharp enough for a matcher to see the letter shapes.
const DPI: u32 = 300;

fn id() -> Id {
    Id::unique("textedit_findfont")
}

/// What happened, for the line under the page, while box `picked` stays picked.
pub(super) fn note(ctx: &egui::Context, picked: Option<usize>) -> Option<String> {
    ctx.data(|d| d.get_temp::<(Option<usize>, String)>(id())).filter(|n| n.0 == picked).map(|n| n.1)
}

pub(super) fn say(ctx: &egui::Context, picked: Option<usize>, text: String) {
    ctx.data_mut(|d| d.insert_temp(id(), (picked, text)));
    ctx.request_repaint();
}

/// Cuts `area` (x0, y0, x1, y1 as shares of the page) out of `page`, off the UI thread.
pub(super) fn start(ctx: &egui::Context, page: Arc<Page>, picked: Option<usize>, area: [f32; 4]) {
    let ctx = ctx.clone();
    say(&ctx, picked, "Copying the words\u{2026}".to_owned());
    std::thread::spawn(move || {
        let text = match copy(&page, area) {
            Ok(path) => format!("Word image copied. Paste it on the site, or upload {path}"),
            Err(why) => why,
        };
        say(&ctx, picked, text);
    });
}

/// The picture of `area` of the page, with `margin` (share of its height) of paper around.
pub(super) fn word(page: &Page, area: [f32; 4], margin: f32) -> Result<image::RgbImage, String> {
    let img = crate::export::render::make_rgb(page, 0, DPI)?;
    let (w, h) = (img.width() as f32, img.height() as f32);
    let pad = (area[3] - area[1]) * h * margin;
    let at = |v: f32, max: f32| v.clamp(0.0, max) as u32;
    let (x0, y0) = (at(area[0] * w - pad, w), at(area[1] * h - pad, h));
    let (x1, y1) = (at(area[2] * w + pad, w), at(area[3] * h + pad, h));
    if x1 <= x0 || y1 <= y0 {
        return Err("The words are outside the page.".to_owned());
    }
    Ok(image::imageops::crop_imm(&img, x0, y0, x1 - x0, y1 - y0).to_image())
}

fn copy(page: &Page, area: [f32; 4]) -> Result<String, String> {
    // a little white around the letters
    let cut = word(page, area, 0.15)?;
    let path = std::env::temp_dir().join("rspdf-word.png");
    cut.save(&path).map_err(|e| format!("The word image could not be saved: {e}"))?;
    let bytes: Vec<u8> = cut.pixels().flat_map(|p| [p.0[0], p.0[1], p.0[2], 255]).collect();
    let data = arboard::ImageData { width: cut.width() as usize, height: cut.height() as usize, bytes: Cow::Owned(bytes) };
    arboard::Clipboard::new().and_then(|mut c| c.set_image(data)).map_err(|e| format!("The word image could not be copied: {e}"))?;
    std::process::Command::new("explorer").arg(SITE).spawn().map_err(|e| format!("The browser could not be opened: {e}"))?;
    Ok(path.display().to_string())
}
