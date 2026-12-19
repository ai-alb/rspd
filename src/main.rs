#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

use eframe::egui;

const NAME: &str = "PDF Page Sorter";

/// The release build aborts on a panic (Cargo.toml) and the window has no console: say what happened first and
/// keep the text in `%APPDATA%\rspdf\crash.txt`.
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
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(NAME)
            .set_description(format!("{NAME} hit an error and has to close. Unsaved work is lost.\n\n{text}{note}"))
            .show();
    }));
}

struct App;

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        ui.heading(NAME);
        ui.label("Skeleton build. Nothing here yet.");
    }
}

fn main() -> eframe::Result {
    crash_hook();
    let vb = egui::ViewportBuilder::default()
        .with_title(NAME)
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([800.0, 500.0])
        .with_drag_and_drop(true);
    let mut wgpu_cfg = eframe::egui_wgpu::WgpuConfiguration::default();
    // DX12 only: the other wgpu backends are not compiled in (Cargo.toml)
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(c) = &mut wgpu_cfg.wgpu_setup {
        c.instance_descriptor.backends = eframe::wgpu::Backends::DX12;
    }
    let opts = eframe::NativeOptions { viewport: vb, wgpu_options: wgpu_cfg, ..Default::default() };
    let result = eframe::run_native(NAME, opts, Box::new(|_cc| Ok(Box::new(App))));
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
