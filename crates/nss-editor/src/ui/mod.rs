//! The app's panels. Each module draws one region from `&mut App`.

pub(crate) mod editor;
pub(crate) mod file_tree;
pub(crate) mod menu_bar;
pub(crate) mod status;
pub(crate) mod tabs;

use std::path::Path;

use eframe::egui;

use crate::app::App;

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

/// Slot under the file tree; Task 12 puts the outline here.
pub(crate) fn outline_slot(_app: &mut App, ui: &mut egui::Ui) {
    ui.weak("Outline");
}

/// Right panel; Task 12 puts the inspector here.
pub(crate) fn inspector_slot(_app: &mut App, ui: &mut egui::Ui) {
    ui.weak("Inspector");
}

/// Bottom panel; Task 12 puts the problems list here.
pub(crate) fn problems_slot(_app: &mut App, ui: &mut egui::Ui) {
    ui.weak("Problems");
}

/// The "unsaved changes" prompt raised by a window close request. Task 12's
/// external-change prompt goes next to it.
pub(crate) fn close_prompt(app: &mut App, ctx: &egui::Context) {
    if !app.dialogs.close_prompt {
        return;
    }
    let count = app.dirty_count();
    let modal = egui::Modal::new(egui::Id::unique("close_prompt")).show(ctx, |ui| {
        ui.heading("Unsaved changes");
        ui.label(format!(
            "{count} file{} unsaved changes.",
            if count == 1 { " has" } else { "s have" }
        ));
        ui.horizontal(|ui| {
            if ui.button("Save all").clicked() {
                if app.save_all() {
                    app.close_now(ctx);
                } else {
                    // The failures are in the status bar; stay open.
                    app.dialogs.close_prompt = false;
                }
            }
            if ui.button("Discard").clicked() {
                app.close_now(ctx);
            }
            if ui.button("Cancel").clicked() {
                app.dialogs.close_prompt = false;
            }
        });
    });
    if modal.should_close() {
        app.dialogs.close_prompt = false;
    }
}
