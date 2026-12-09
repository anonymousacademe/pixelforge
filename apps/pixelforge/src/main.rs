use std::path::{Path, PathBuf};

use eframe::egui;

fn main() -> eframe::Result {
    let dir = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("PIXELFORGE_DIR").map(PathBuf::from))
        .or_else(|| Path::new("art").is_dir().then(|| PathBuf::from("art")));
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 800.0]).with_title("pixelforge"),
        ..Default::default()
    };
    eframe::run_native("pixelforge", options, Box::new(|cc| Ok(Box::new(pixelforge::App::new(&cc.egui_ctx, dir)))))
}
