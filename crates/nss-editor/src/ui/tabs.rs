//! The tab bar above the editor.

use eframe::egui::{self, Align, Layout};

use crate::app::App;
use crate::ui::direction::shown;
use crate::ui::text_tab::{self, Beside};
use crate::ui::{file_label, file_name, shown_path};

/// `beside`: what there is no room for, each behind a button.
pub(crate) fn show(app: &mut App, ui: &mut egui::Ui, beside: &[Beside]) {
    if !beside.is_empty() {
        ui.horizontal_top(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                text_tab::beside_buttons(app, ui, beside);
                ui.with_layout(Layout::top_down(Align::Min), |ui| open_files(app, ui));
            });
        });
    } else {
        open_files(app, ui);
    }
    ui.separator();
}

fn open_files(app: &mut App, ui: &mut egui::Ui) {
    let mut activate = None;
    let mut close = None;
    ui.scope_builder(egui::UiBuilder::new().accessibility_label("Tabs"), |ui| {
        ui.horizontal_wrapped(|ui| {
            for tab in &app.tabs {
                let selected = app.active.as_ref() == Some(tab);
                let label = ui
                    .selectable_label(selected, shown(ui, file_label(app, tab)))
                    .on_hover_text(shown(ui, shown_path(tab)));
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
        app.open_file(&tab);
    }
    if let Some(tab) = close {
        app.close_tab(&tab);
    }
}
