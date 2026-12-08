use std::path::PathBuf;

use eframe::egui;
use nss_editor::app::App;
use nss_editor::recent;
// Not used yet (`similar`: Task 12's "View diff"; `serde`: nothing so far, the
// recent list needs only serde_json). Keeps the unused-dependency lint quiet.
use serde as _;
use similar as _;

fn main() -> eframe::Result {
    // The optional first argument is a project folder to open.
    let project = std::env::args_os().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("NSS Editor")
            .with_inner_size([1280.0, 800.0]),
        ..Default::default()
    };
    eframe::run_native(
        "NSS Editor",
        options,
        Box::new(|_cc| Ok(Box::new(App::new(project, recent::config_dir())))),
    )
}
