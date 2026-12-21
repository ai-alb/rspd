//! The lines the OCR reader finds on a scanned page, in the text tool (E6b2, design.md E6b): read on a thread, drawn as
//! outlines; a double click on one opens the words field with its words, its size, its width and the paper colour as
//! the cover, so `Done` adds a box that hides the old picture of the line and draws the new words.

use super::*;
use crate::export::ocr::{self, ScanLine};

/// Points the erased box reaches past the line box on every side.
pub(super) const ERASE_PAD: f64 = 1.0;

/// The reader on its own thread.
pub(super) enum Scan {
    Idle,
    Running,
    Done(Arc<Vec<ScanLine>>),
    Failed(String),
}

pub(super) fn lock_scan(m: &Mutex<Scan>) -> MutexGuard<'_, Scan> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Starts reading `plain` with the OCR options the person remembered (Export settings, OCR). `have` = the text boxes the
/// page already has (left, top, right, bottom in points): a line read inside one of them is dropped, its words can be
/// edited there.
pub(super) fn begin(ctx: &egui::Context, plain: &Arc<Page>, scan: &Arc<Mutex<Scan>>, have: Vec<[f64; 4]>) {
    let prefs = crate::settings::load();
    let model = if prefs.ocr_medium { ocr::Model::Medium } else { ocr::Model::Small };
    let cfg = match ocr::find(model, !prefs.ocr_cpu) {
        Ok(cfg) => cfg,
        Err(why) => {
            *lock_scan(scan) = Scan::Failed(format!("{why} Download them in Export settings, OCR."));
            return;
        }
    };
    *lock_scan(scan) = Scan::Running;
    let (plain, scan, again) = (plain.clone(), scan.clone(), ctx.clone());
    std::thread::spawn(move || {
        let answer = crate::guard::run(|| ocr::read_scan(&cfg, &plain));
        *lock_scan(&scan) = match answer {
            Ok(Ok(mut lines)) => {
                lines.retain(|l| {
                    let (x, y) = (l.at.0 + l.width / 2.0, l.at.1 + l.height / 2.0);
                    !l.text.trim().is_empty() && !have.iter().any(|r| (r[0]..=r[2]).contains(&x) && (r[1]..=r[3]).contains(&y))
                });
                Scan::Done(Arc::new(lines))
            }
            Ok(Err(why)) => Scan::Failed(why),
            Err(e) => Scan::Failed(format!("The OCR reader failed ({e}).")),
        };
        again.request_repaint();
    });
}

fn line_rect(l: &ScanLine, v: &View) -> Rect {
    Rect::from_two_pos(v.screen(l.at), v.screen((l.at.0 + l.width, l.at.1 + l.height)))
}

/// The line under screen point `p`.
pub(super) fn line_at(lines: &[ScanLine], p: Pos2, v: &View) -> Option<usize> {
    lines.iter().position(|l| line_rect(l, v).contains(p))
}

/// Outlines of the lines; the one under the pointer is filled.
pub(super) fn draw(clip: &egui::Painter, lines: &[ScanLine], under: Option<usize>, v: &View) {
    let teal = Color32::from_rgb(0x00, 0x90, 0xa0);
    for (k, l) in lines.iter().enumerate() {
        let r = line_rect(l, v);
        if under == Some(k) {
            clip.rect_filled(r, 0.0, teal.gamma_multiply(0.2));
        }
        clip.rect_stroke(r, 0.0, Stroke::new(1.0, teal), StrokeKind::Inside);
    }
}

/// The words field for line `l`: its words, a size from its height, its width, the paper colour as the cover.
pub(super) fn typing_for(l: &ScanLine) -> Typing {
    Typing {
        i: usize::MAX,
        buf: l.text.clone(),
        size: textedit::size_for(l.height) as f32,
        align: Align::Left,
        own: false,
        rgb: [0, 0, 0],
        bold: false,
        italic: false,
        family: 0,
        at: Some(l.at),
        which: None,
        wide: l.width as f32,
        cover: true,
        cover_rgb: l.paper,
        // the soft edge of the old ink reaches a little past the line box
        erase: Some((textedit::Redact { at: (l.at.0 - ERASE_PAD, l.at.1 - ERASE_PAD), w: l.width + 2.0 * ERASE_PAD, h: l.height + 2.0 * ERASE_PAD, white: false }, true)),
        fresh: true,
        auto: false,
    }
}

/// What to add to the caption: the state of the reader.
pub(super) fn note(scan: &Scan) -> String {
    match scan {
        Scan::Idle => String::new(),
        Scan::Running => " Reading the scan (the first time loads the models)\u{2026}".to_owned(),
        Scan::Done(l) if l.is_empty() => " No scanned words to read: text on this page is in the blue boxes.".to_owned(),
        Scan::Done(l) => format!(" {} scanned line{} found: double click one to change its words.", l.len(), if l.len() == 1 { "" } else { "s" }),
        Scan::Failed(why) => format!(" {why}"),
    }
}
