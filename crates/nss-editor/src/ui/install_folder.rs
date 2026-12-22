//! Project → Install folder…: the Shell install in use and how it was found; the user can pick
//! a folder by hand (saved in `settings.json`) or reset to detection. Either way the install is
//! found again with the new settings.

use std::path::Path;

use eframe::egui;

use crate::app::App;
use crate::install::FoundBy;
use crate::ui::dialog;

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
        dialog::fit(ui, 620.0);
        ui.heading("Install folder");
        dialog::scroll(ui, |ui| {
            match &app.install {
                Some(install) => {
                    ui.label(install.dir.display().to_string());
                    ui.label(match install.found_by {
                        FoundBy::Registry => "Found in the registry",
                        FoundBy::Default => "Found in the default folder",
                        FoundBy::Manual => "Set by you",
                    });
                    if !app.install_is_detected() {
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            "Apply and Switch back work only with the install registered for all \
                         users, or in the default folder",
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
        });
        dialog::footer(ui, |ui| {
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
            let close = ui.button("Close");
            dialog::focus_safe(ui, &close);
            if close.clicked() {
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
    let install_dir = dir.map(Path::to_path_buf);
    let settings = app
        .update_settings(|s| s.install_dir = install_dir)?
        .ok_or("There is no settings folder (%APPDATA% is not set)")?;
    let install = (app.detector)(&settings);
    app.set_install(install);
    Ok(())
}
