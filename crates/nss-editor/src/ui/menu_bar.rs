//! File, Edit and View menus.

use std::time::Instant;

use eframe::egui;

use crate::app::App;

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    egui::Panel::top("menu_bar").show(ui, |ui| {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("File", |ui| file_menu(app, ui));
            ui.menu_button("Edit", |ui| edit_menu(app, ui));
            ui.menu_button("View", |ui| {
                ui.checkbox(&mut app.panels.left, "Project panel");
                ui.checkbox(&mut app.panels.right, "Inspector panel");
                ui.checkbox(&mut app.panels.bottom, "Problems panel");
                ui.checkbox(&mut app.panels.preview, "Preview");
                ui.separator();
                // The group's form or list in the inspector, as its outline group shows it.
                for (label, section) in [
                    ("Theme", "theme"),
                    ("Settings", "settings"),
                    ("Variables", "variables"),
                    ("Images", "images"),
                ] {
                    if ui
                        .add_enabled(app.ws.is_some(), egui::Button::new(label))
                        .clicked()
                    {
                        app.panels.right = true;
                        app.show_key_form(section);
                        ui.close();
                    }
                }
            });
        });
    });
}

fn file_menu(app: &mut App, ui: &mut egui::Ui) {
    if ui.button("Open folder…").clicked()
        && let Some(dir) = rfd::FileDialog::new().pick_folder()
    {
        // A failure is shown in the status bar.
        let _ = app.open_project(&dir);
    }
    let mut pick = None;
    ui.add_enabled_ui(!app.recent.is_empty(), |ui| {
        ui.menu_button("Recent", |ui| {
            for p in &app.recent {
                if ui.button(p.display().to_string()).clicked() {
                    pick = Some(p.clone());
                }
            }
        });
    });
    if let Some(p) = pick {
        let _ = app.open_project(&p);
    }
    ui.separator();
    let save = egui::Button::new("Save").shortcut_text("Ctrl+S");
    if ui.add_enabled(app.active.is_some(), save).clicked() {
        app.save_active();
    }
    let save_all = egui::Button::new("Save all").shortcut_text("Ctrl+Shift+S");
    if ui.add_enabled(app.ws.is_some(), save_all).clicked() {
        app.save_all();
    }
    ui.separator();
    if ui.button("Exit").clicked() {
        // Goes through the close request, so unsaved changes are prompted for.
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

fn edit_menu(app: &mut App, ui: &mut egui::Ui) {
    let now = Instant::now();
    let has_doc = app.active.is_some();
    let undo = egui::Button::new("Undo").shortcut_text("Ctrl+Z");
    if ui.add_enabled(has_doc, undo).clicked() {
        app.undo(now);
    }
    let redo = egui::Button::new("Redo").shortcut_text("Ctrl+Y");
    if ui
        .add_enabled(has_doc, redo)
        .on_hover_text("Also Ctrl+Shift+Z")
        .clicked()
    {
        app.redo(now);
    }
    ui.separator();
    let has_entry = app.current_entry().is_some();
    let delete = egui::Button::new("Delete entry").shortcut_text("Del");
    if ui.add_enabled(has_entry, delete).clicked() {
        app.delete_selected();
    }
}
