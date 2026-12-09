#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod online;
mod updates;
mod work;

use eframe::egui;
use std::process::ExitCode;

fn main() -> ExitCode {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/workshop-droid.png"))
        .expect("valid embedded workshop droid icon");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(icon)
            .with_inner_size([850.0, 620.0])
            .with_min_inner_size([580.0, 455.0]),
        ..Default::default()
    };
    let result = eframe::run_native(
        "Battle Mod Manager",
        options,
        Box::new(|cc| Ok(Box::new(app::ModManagerApp::new(&cc.egui_ctx)))),
    );
    if let Err(error) = result {
        rfd::MessageDialog::new()
            .set_title("Battle Mod Manager")
            .set_level(rfd::MessageLevel::Error)
            .set_description(format!(
                "The window could not open. / Impossible d’ouvrir la fenêtre.\n\n{error}"
            ))
            .show();
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
