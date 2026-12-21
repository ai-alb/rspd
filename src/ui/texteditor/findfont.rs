//! "Find this font" (v9.61): a web search for the font. Also the word picture `matchfont` compares.

use eframe::egui::{self, Id};

use crate::model::page::Page;

/// Sharp enough to compare letter shapes.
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

/// Opens a Google search for the PDF's font `name` (empty = for a font finder).
pub(super) fn start(ctx: &egui::Context, picked: Option<usize>, name: &str) {
    let words: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '+' }).collect();
    let words = if words.trim_matches('+').is_empty() { "font+finder".to_owned() } else { format!("{words}+font") };
    let url = format!("https://www.google.com/search?q={words}");
    // `explorer` loses the part after `?` of a web address: the URL handler takes it whole
    let text = match std::process::Command::new("rundll32").arg("url.dll,FileProtocolHandler").arg(&url).spawn() {
        Ok(_) => "Opened a web search in your browser.".to_owned(),
        Err(e) => format!("The browser could not be opened: {e}"),
    };
    say(ctx, picked, text);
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
