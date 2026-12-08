//! The tab bar above the editor.

use eframe::egui;

use crate::app::App;
use crate::ui::file_label;

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    let mut activate = None;
    let mut close = None;
    ui.scope_builder(egui::UiBuilder::new().accessibility_label("Tabs"), |ui| {
        ui.horizontal_wrapped(|ui| {
            for tab in &app.tabs {
                let selected = app.active.as_ref() == Some(tab);
                let label = ui
                    .selectable_label(selected, file_label(app, tab))
                    .on_hover_text(tab.display().to_string());
                if label.clicked() {
                    activate = Some(tab.clone());
                }
                if ui.small_button("×").on_hover_text("Close tab").clicked() {
                    close = Some(tab.clone());
                }
                ui.separator();
            }
        });
    });
    if let Some(tab) = activate {
        app.active = Some(tab);
    }
    if let Some(tab) = close {
        app.close_tab(&tab);
    }
    ui.separator();
}
