#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod app;
mod blank;
mod dupes;
mod dupescan;
mod export;
mod guard;
mod io;
mod keys;
mod model;
mod settings;
mod straighten;
mod textedit;
mod thumbs;
mod ui;

use eframe::egui;

const NAME: &str = "PDF Page Sorter";

/// The window has no console. A panic a worker catches (`guard.rs`) is only kept in `%APPDATA%\rspdf\crash.txt`;
/// any other panic says what happened first, keeps the text there too, and closes the app.
fn crash_hook() {
    std::panic::set_hook(Box::new(|info| {
        let text = info.to_string();
        let mut note = String::new();
        if let Some(dir) = std::env::var_os("APPDATA").map(|d| std::path::PathBuf::from(d).join("rspdf")) {
            let file = dir.join("crash.txt");
            if std::fs::create_dir_all(&dir).is_ok() && std::fs::write(&file, &text).is_ok() {
                note = format!("\n\nThe text is also in {}", file.display());
            }
        }
        if crate::guard::guarded() {
            return;
        }
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(NAME)
            .set_description(format!("{NAME} hit an error and has to close. Unsaved work is lost.\n\n{text}{note}"))
            .show();
        std::process::exit(1);
    }));
}

fn main() -> eframe::Result {
    crash_hook();
    let vb = egui::ViewportBuilder::default()
        .with_title(NAME)
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([800.0, 500.0])
        .with_drag_and_drop(true);
    // the window and taskbar icon (the file icon of the exe comes from build.rs)
    let vb = match image::load_from_memory(include_bytes!("../assets/icon.png")) {
        Ok(img) => {
            let img = img.into_rgba8();
            let (width, height) = img.dimensions();
            vb.with_icon(egui::IconData { rgba: img.into_raw(), width, height })
        }
        Err(_) => vb,
    };
    let mut wgpu_cfg = eframe::egui_wgpu::WgpuConfiguration::default();
    // DX12 only: the other wgpu backends are not compiled in (Cargo.toml)
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(c) = &mut wgpu_cfg.wgpu_setup {
        c.instance_descriptor.backends = eframe::wgpu::Backends::DX12;
    }
    // clipboard_shortcuts off: with it on, egui-winit swallows Ctrl+V (no clipboard feature here), the app pastes itself
    let opts = eframe::NativeOptions { viewport: vb, wgpu_options: wgpu_cfg, clipboard_shortcuts: false, ..Default::default() };
    let result = eframe::run_native(NAME, opts, Box::new(|cc| Ok(Box::new(app::App::new(cc)))));
    // no console in the release build: without this a failed start (no DirectX 12 card) shows nothing
    if let Err(e) = &result {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(NAME)
            .set_description(format!("{NAME} could not start. It needs a DirectX 12 graphics card.\n\n{e}"))
            .show();
    }
    result
}
