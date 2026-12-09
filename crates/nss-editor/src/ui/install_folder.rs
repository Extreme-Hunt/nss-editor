//! Project → Install folder…: the Shell install in use and how it was found; the user can pick
//! a folder by hand (saved in `settings.json`) or reset to detection. Either way the install is
//! found again with the new settings.

use std::path::Path;

use eframe::egui;

use crate::app::App;
use crate::config::{load_settings, save_settings};
use crate::install::FoundBy;

#[derive(Default)]
pub(crate) struct InstallFolder {
    /// Why the last choice wasn't saved.
    error: Option<String>,
}

pub(crate) fn open(app: &mut App) {
    app.dialogs.install_folder = Some(InstallFolder::default());
}

enum Act {
    Choose,
    Reset,
    Close,
}

pub(crate) fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.dialogs.install_folder.take() else {
        return;
    };
    let mut act = None;
    let modal = egui::Modal::new(egui::Id::unique("install_folder")).show(ctx, |ui| {
        ui.set_max_width(620.0);
        ui.heading("Install folder");
        match &app.install {
            Some(install) => {
                ui.label(install.dir.display().to_string());
                ui.label(match install.found_by {
                    FoundBy::Registry => "Found in the registry",
                    FoundBy::Default => "Found in the default folder",
                    FoundBy::Manual => "Set by you",
                });
                if install.found_by == FoundBy::Manual {
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        "Apply and Switch back work only with the install found in the registry \
                         or the default folder",
                    );
                }
            }
            None => {
                ui.label("No Shell install was found");
            }
        }
        if let Some(e) = &d.error {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Choose folder…").clicked() {
                act = Some(Act::Choose);
            }
            if ui
                .button("Reset")
                .on_hover_text("Find the install in the registry or the default folder")
                .clicked()
            {
                act = Some(Act::Reset);
            }
            if ui.button("Close").clicked() {
                act = Some(Act::Close);
            }
        });
    });
    match act {
        Some(Act::Choose) => {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                d.error = set_install_dir(app, Some(&dir)).err();
            }
        }
        Some(Act::Reset) => d.error = set_install_dir(app, None).err(),
        Some(Act::Close) => return,
        None if modal.should_close() => return,
        None => {}
    }
    app.dialogs.install_folder = Some(d);
}

/// Saves `dir` as the manual install folder (None: detect), then finds the install again with
/// the saved settings.
fn set_install_dir(app: &mut App, dir: Option<&Path>) -> Result<(), String> {
    if let Some(dir) = dir
        && !dir.join("shell.dll").is_file()
    {
        return Err(format!("{} holds no shell.dll; not saved", dir.display()));
    }
    let config_dir = app
        .config_dir
        .clone()
        .ok_or("There is no settings folder (%APPDATA% is not set)")?;
    let mut settings = load_settings(&config_dir);
    settings.install_dir = dir.map(Path::to_path_buf);
    save_settings(&config_dir, &settings)
        .map_err(|e| format!("Could not save the settings: {e}"))?;
    let install = (app.detector)(&settings);
    app.set_install(install);
    Ok(())
}
