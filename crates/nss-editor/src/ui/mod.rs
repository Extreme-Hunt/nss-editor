//! The app's panels. Each module draws one region from `&mut App`.

pub(crate) mod conflict;
pub(crate) mod editor;
pub(crate) mod file_tree;
pub(crate) mod inspector;
pub(crate) mod menu_bar;
pub(crate) mod outline;
pub(crate) mod preview;
pub(crate) mod problems;
pub(crate) mod scenario_bar;
pub(crate) mod status;
pub(crate) mod tabs;

use std::path::Path;

use eframe::egui;

use crate::app::{App, Pending};

/// The text shown for a file in the tree and on its tab: the file name, plus
/// ` ●` while it has unsaved changes.
pub(crate) fn file_label(app: &App, path: &Path) -> String {
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let dirty = app
        .ws
        .as_ref()
        .and_then(|ws| ws.doc(path))
        .is_some_and(|d| d.is_dirty());
    if dirty { format!("{name} ●") } else { name }
}

/// The "unsaved changes" prompt, raised by a window close request or by
/// opening another project: Save all, Discard or Cancel.
pub(crate) fn unsaved_prompt(app: &mut App, ctx: &egui::Context) {
    let Some(pending) = app.dialogs.unsaved.clone() else {
        return;
    };
    let count = app.dirty_count();
    let modal = egui::Modal::new(egui::Id::unique("unsaved_prompt")).show(ctx, |ui| {
        ui.heading("Unsaved changes");
        ui.label(format!(
            "{count} file{} unsaved changes.",
            if count == 1 { " has" } else { "s have" }
        ));
        if let Pending::Open(root) = &pending {
            ui.label(format!("Save before opening {}?", root.display()));
        }
        ui.horizontal(|ui| {
            if ui.button("Save all").clicked() {
                app.dialogs.unsaved = None;
                // On failure the errors are in the status bar; stay.
                if app.save_all() {
                    app.proceed(ctx, pending.clone());
                }
            }
            if ui.button("Discard").clicked() {
                app.dialogs.unsaved = None;
                app.proceed(ctx, pending.clone());
            }
            if ui.button("Cancel").clicked() {
                app.dialogs.unsaved = None;
            }
        });
    });
    if modal.should_close() {
        app.dialogs.unsaved = None;
    }
}
