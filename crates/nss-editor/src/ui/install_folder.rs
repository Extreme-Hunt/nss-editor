//! Project → Install folder…: the Shell install in use and how it was found; the user can pick
//! a folder by hand (saved in `settings.json`) or reset to detection. Either way the install is
//! found again with the new settings.

use std::path::Path;

use eframe::egui;

use crate::app::App;
use crate::app::busy::Ask;
use crate::install::FoundBy;
use crate::ui::direction::shown;
use crate::ui::top_bar::flat;
use crate::ui::{dialog, page_error};

#[derive(Default)]
pub(crate) struct InstallFolder {
    /// Why the last choice wasn't saved, or none could be made.
    pub error: Option<String>,
}

pub(crate) fn open(app: &mut App) {
    app.dialogs.install_folder = Some(InstallFolder::default());
}

enum Act {
    Choose,
    Reset,
    Close,
}

/// The install in use, and what the last choice came to.
fn about(app: &App, d: &InstallFolder, ui: &mut egui::Ui) {
    match &app.install {
        Some(install) => {
            let dir = install.dir.display().to_string();
            ui.label(shown(ui, egui::RichText::new(dir).monospace()));
            ui.weak(match install.found_by {
                FoundBy::Registry => "Found in the registry",
                FoundBy::Default => "Found in the default folder",
                FoundBy::Manual => "Set by you",
            });
            if !app.install_is_detected() {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "Apply and Switch back work only with the install registered for all users, \
                     or in the default folder",
                );
            }
        }
        None => {
            ui.label("No Shell install was found");
        }
    }
    if let Some(e) = &d.error {
        page_error(ui, "install_folder_error", e);
    }
}

pub(crate) fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.dialogs.install_folder.take() else {
        return;
    };
    let (act, dismissed) = dialog::show(ctx, "install_folder", "Install folder", 480.0, |ui| {
        dialog::scroll(ui, |ui| about(app, &d, ui));
        dialog::footer(ui, |ui| {
            let choose = ui.button("Choose folder…");
            let reset = ui
                .button("Reset")
                .on_hover_text("Find the install in the registry or the default folder");
            let close = ui.add(flat("Close"));
            dialog::focus_safe(ui, &close);
            match () {
                () if choose.clicked() => Some(Act::Choose),
                () if reset.clicked() => Some(Act::Reset),
                () if close.clicked() => Some(Act::Close),
                () => None,
            }
        })
    });
    match act {
        Some(Act::Choose) => app.ask(Ask::InstallFolder),
        Some(Act::Reset) => d.error = set_install_dir(app, None).err(),
        Some(Act::Close) => return,
        None if dismissed => return,
        None => {}
    }
    app.dialogs.install_folder = Some(d);
}

/// Takes `dir`, which was chosen while the dialog is open.
pub(crate) fn chosen(app: &mut App, dir: &Path) {
    if app.dialogs.install_folder.is_some() {
        let error = set_install_dir(app, Some(dir)).err();
        app.dialogs.install_folder = Some(InstallFolder { error });
    }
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
