//! The tab bar above the editor.

use eframe::egui;

use crate::app::App;
use crate::ui::{file_label, file_name, shown_path};

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    let mut activate = None;
    let mut close = None;
    ui.scope_builder(egui::UiBuilder::new().accessibility_label("Tabs"), |ui| {
        ui.horizontal_wrapped(|ui| {
            for tab in &app.tabs {
                let selected = app.active.as_ref() == Some(tab);
                let label = ui
                    .selectable_label(selected, file_label(app, tab))
                    .on_hover_text(shown_path(tab));
                if label.clicked() {
                    activate = Some(tab.clone());
                }
                let x = ui.button("×").on_hover_text("Close tab");
                let name = format!("Close {}", file_name(tab));
                ui.ctx().accesskit_node_builder(x.id, |n| n.set_label(name));
                if x.clicked() {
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
