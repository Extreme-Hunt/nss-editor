//! The tab bar above the editor.

use eframe::egui::{self, Align, Layout, Separator};

use crate::app::App;
use crate::ui::direction::shown;
use crate::ui::text_tab::{self, Beside};
use crate::ui::top_bar::button_width;
use crate::ui::{file_label, file_name, shown_path};

/// The room of the line between two files.
const SEPARATOR: f32 = 6.0;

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
                let text = shown(ui, file_label(app, tab));
                // A row breaks between files, not between a name and its "×".
                let gaps = 3.0 * ui.spacing().item_spacing.x + SEPARATOR;
                let width = button_width(ui, text.clone()) + button_width(ui, "×") + gaps;
                let is_first = ui.cursor().left() <= ui.max_rect().left();
                if !is_first && ui.available_size_before_wrap().x < width {
                    ui.end_row();
                }
                let label = ui
                    .selectable_label(selected, text)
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
                ui.add(Separator::default().spacing(SEPARATOR));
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
