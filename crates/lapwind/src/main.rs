//! Lapwind's app: window, tray menu, mode shortcut and pop-up. It never touches the hardware: it
//! asks the service over its pipe, and the service checks every request.
//!
//! `lapwind --hidden` starts in the tray, with the window closed; `--page curves` (or `lighting`,
//! `settings`) opens on that screen; `--page popup` or `--page menu` shows the mode pop-up or the
//! tray menu at start, to check their look.

// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod curves;
mod dashboard;
mod graph;
mod hotkey;
mod icons;
mod kit;
mod lighting;
mod link;
mod settings_page;
mod theme;
mod tray;

use eframe::egui;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().collect();
    let hidden = args.iter().any(|a| a == "--hidden");
    let page = args.iter().position(|a| a == "--page").and_then(|i| args.get(i + 1)).cloned();
    let (rgba, width, height) = theme::icon_rgba();
    let viewport = egui::ViewportBuilder::default()
        .with_title("Lapwind")
        // The app draws its own title bar, as the design does.
        .with_decorations(false)
        .with_transparent(true)
        .with_inner_size([1240.0, 860.0])
        .with_min_inner_size([980.0, 640.0])
        .with_visible(!hidden)
        .with_icon(egui::IconData { rgba, width, height });
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        "Lapwind",
        options,
        Box::new(move |cc| Ok(Box::new(app::LapwindApp::new(cc, hidden, page.as_deref())))),
    )
}
