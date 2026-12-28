//! How the real app is put together, apart from `main` so that tests can see that nothing is
//! left out.

use std::path::PathBuf;

use eframe::egui;

use crate::app::App;
use crate::config::{self, Settings};
use crate::crash;
use crate::install::Install;

/// Has crashes reported in `data_dir` from now on, finds the Shell install, and gives what makes
/// the app once its window is there. `project` is what the command line names. `detect` finds the
/// install for the settings in `config_dir`, `detect_for_helper` the one that the elevated helper
/// applies to.
pub fn app(
    config_dir: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    project: Option<PathBuf>,
    detect: impl Fn(&Settings) -> Option<Install> + 'static,
    detect_for_helper: impl Fn() -> Option<Install> + 'static,
) -> impl FnOnce(egui::Context) -> App {
    if let Some(dir) = &data_dir {
        crash::install_hook(dir.clone());
    }
    let settings = config_dir.as_deref().map(config::load_settings);
    let install = detect(&settings.unwrap_or_default());
    move |ctx| {
        let mut app = App::new(None, config_dir)
            .with_context(ctx)
            .with_helper_detector(detect_for_helper)
            .with_install(install)
            .with_detector(detect);
        if let Some(dir) = data_dir {
            app = app.with_data_dir(dir);
        }
        if let Some(project) = project {
            app.open_argument(&project);
        }
        app
    }
}
