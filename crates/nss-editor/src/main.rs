use std::path::PathBuf;

use eframe::egui;
use nss_editor::app::App;
use nss_editor::config;
use nss_editor::install::Install;

/// The Shell install: found once at start-up, read only.
fn detect_install(config_dir: Option<&std::path::Path>) -> Option<Install> {
    #[cfg(windows)]
    {
        let settings = config_dir.map(config::load_settings).unwrap_or_default();
        nss_editor::install::detect(&settings, &nss_editor::install::RealReg)
    }
    #[cfg(not(windows))]
    {
        let _ = config_dir;
        None
    }
}

fn main() -> eframe::Result {
    // The optional first argument is a project folder to open.
    let project = std::env::args_os().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("NSS Editor")
            .with_inner_size([1280.0, 800.0]),
        ..Default::default()
    };
    let config_dir = config::config_dir();
    let install = detect_install(config_dir.as_deref());
    eframe::run_native(
        "NSS Editor",
        options,
        Box::new(|_cc| {
            Ok(Box::new(
                App::new(project, config_dir).with_install(install),
            ))
        }),
    )
}
