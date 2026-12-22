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

/// The install the elevated helper applies to: the editor offers Apply and Restart Explorer for
/// no other.
fn detect_for_helper() -> Option<Install> {
    #[cfg(windows)]
    {
        nss_editor::install::detect_for_helper(&nss_editor::install::RealReg)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// `--relink <plan.json>`: the elevated helper. Checks and runs the plan, writes
/// `<plan>.result.json`, and exits 0 (applied), 1 (failed) or 2 (refused). Opens no window.
/// It finds the install by the HKLM registration or the default folder only: nothing the user
/// can write (the settings, HKCU, HKCR's per-user classes) is read by the administrator.
fn relink(args: &[std::ffi::OsString]) -> i32 {
    let [plan] = args else {
        return 2;
    };
    nss_editor::install::relink_helper(
        std::path::Path::new(plan),
        detect_for_helper,
        &nss_editor::install::RealLinks,
    )
}

fn main() -> eframe::Result {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--relink") {
        std::process::exit(relink(&args[1..]));
    }
    // The optional first argument is a project folder to open.
    let project = args.first().map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("NSS Editor")
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([760.0, 560.0]),
        ..Default::default()
    };
    let config_dir = config::config_dir();
    let install = detect_install(config_dir.as_deref());
    let data_dir = config::data_dir();
    eframe::run_native(
        "NSS Editor",
        options,
        Box::new(|_cc| {
            let mut app = App::new(project, config_dir)
                .with_helper_detector(detect_for_helper)
                .with_install(install);
            #[cfg(windows)]
            {
                app = app.with_detector(|settings| {
                    nss_editor::install::detect(settings, &nss_editor::install::RealReg)
                });
            }
            if let Some(dir) = data_dir {
                app = app.with_data_dir(dir);
            }
            Ok(Box::new(app))
        }),
    )
}
