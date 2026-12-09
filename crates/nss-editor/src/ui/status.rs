//! The status bar: project path, unsaved-file count, the last failed save
//! and the last other error.

use eframe::egui;

use crate::app::App;

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    egui::Panel::bottom("status_bar").show(ui, |ui| {
        ui.scope_builder(
            egui::UiBuilder::new().accessibility_label("Status bar"),
            |ui| {
                ui.horizontal(|ui| {
                    match &app.ws {
                        Some(ws) => ui.label(ws.root().display().to_string()),
                        None => ui.weak("No project open"),
                    };
                    let dirty = app.dirty_count();
                    if dirty > 0 {
                        ui.separator();
                        ui.label(format!("● {dirty} unsaved"));
                    }
                    for note in [&app.status_note, &app.format_note].into_iter().flatten() {
                        ui.separator();
                        ui.label(note);
                    }
                    for err in [&app.save_error, &app.status_error].into_iter().flatten() {
                        ui.separator();
                        ui.colored_label(ui.visuals().error_fg_color, err);
                    }
                });
            },
        );
    });
}
