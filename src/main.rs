// No console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod daikin;
mod fonts;
mod i18n;
mod platform;
mod store;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod tray;

use eframe::egui;

fn main() -> eframe::Result {
    let icon = image::load_from_memory(include_bytes!("../assets/128x128.png"))
        .map(|img| {
            let img = img.into_rgba8();
            let (width, height) = img.dimensions();
            egui::IconData { rgba: img.into_raw(), width, height }
        })
        .unwrap_or_default();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Daikin Menubar Remote")
            .with_inner_size([400.0, 700.0])
            .with_resizable(false)
            .with_decorations(false) // the panel draws its own drag bar
            .with_always_on_top()
            .with_taskbar(false)
            .with_icon(icon),
        centered: true,
        ..Default::default()
    };

    eframe::run_native(
        "Daikin Menubar Remote",
        options,
        Box::new(|cc| {
            platform::init(cc);
            fonts::install(&cc.egui_ctx);
            Ok(Box::new(app::App::new(cc)))
        }),
    )
}
