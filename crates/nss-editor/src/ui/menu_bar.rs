//! File, Edit, View and Project menus.
//!
//! What does something calls `ui.close()`: egui closes a menu on a mouse click only, not when Enter
//! or assistive technology presses the button.

use std::time::Instant;

use eframe::egui;

use crate::app::App;
use crate::config::{IndentSetting, Look, PreviewPos};
use crate::install::active_project;
use crate::projects::{CopyReport, copy_project, export_zip, new_project};
use crate::ui::{apply, entry_action_buttons, install_folder, reload, style, switch_back};

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    egui::Panel::top("menu_bar").show(ui, |ui| {
        let bar = egui::MenuBar::new().style(style::menu);
        bar.config(style::menu_config()).ui(ui, |ui| {
            ui.menu_button("File", |ui| file_menu(app, ui));
            ui.menu_button("Edit", |ui| edit_menu(app, ui));
            let project = ui.menu_button("Project", |ui| {
                // Shell or another program may have changed the links or the registry since:
                // read them again as the menu opens, not every frame it stays open.
                if !app.project_menu_open {
                    app.project_menu_open = true;
                    app.refresh_install_state();
                }
                project_menu(app, ui)
            });
            if project.inner.is_none() {
                app.project_menu_open = false;
            }
            ui.menu_button("View", |ui| {
                ui.scope(|ui| {
                    style::outline_marks(ui.style_mut());
                    ui.checkbox(&mut app.panels.left, "Project panel");
                    ui.checkbox(&mut app.panels.right, "Inspector panel");
                    ui.checkbox(&mut app.panels.bottom, "Problems panel");
                    let preview = ui.checkbox(&mut app.panels.preview, "Preview");
                    if preview.clicked() && !app.panels.preview {
                        // The text is all there is now.
                        app.open_some_file();
                    }
                    let mut text = app.text_shown();
                    let toggle = egui::Checkbox::new(&mut text, "Text");
                    let toggle = ui
                        .add_enabled(app.ws.is_some() && app.panels.preview, toggle)
                        .on_hover_text("Ctrl+E")
                        .on_disabled_hover_text(
                            "The text always shows while the preview is hidden",
                        );
                    if toggle.clicked() {
                        app.set_text_shown(text);
                    }
                });
                ui.menu_button("Preview position", |ui| {
                    style::outline_marks(ui.style_mut());
                    for pos in PreviewPos::ALL {
                        let current = app.preview_pos();
                        if ui.radio(current == pos, pos.label()).clicked() {
                            app.set_preview_pos(pos);
                            ui.close();
                        }
                    }
                    if app.preview_stacked {
                        ui.weak("Above the editor while the window is narrow");
                    }
                });
                ui.menu_button("Look", |ui| {
                    style::outline_marks(ui.style_mut());
                    for look in Look::ALL {
                        if ui.radio(app.look() == look, look.label()).clicked() {
                            app.set_look(look);
                            ui.close();
                        }
                    }
                });
                ui.separator();
                zoom_items(ui);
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

/// Zoom in, out and reset. egui handles the shortcuts itself; `App::show` saves the factor.
fn zoom_items(ui: &mut egui::Ui) {
    let item = |text: &str, keys: &str| egui::Button::new(text).shortcut_text(keys);
    if ui.add(item("Zoom in", "Ctrl++")).clicked() {
        egui::gui_zoom::zoom_in(ui.ctx());
    }
    if ui.add(item("Zoom out", "Ctrl+-")).clicked() {
        egui::gui_zoom::zoom_out(ui.ctx());
    }
    let zoomed = ui.ctx().zoom_factor() != 1.0;
    if ui
        .add_enabled(zoomed, item("Reset zoom", "Ctrl+0"))
        .clicked()
    {
        ui.ctx().set_zoom_factor(1.0);
    }
}

/// Asks for a folder and opens it as the project. A failure is shown in the status bar.
pub(crate) fn open_folder(app: &mut App) {
    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
        let _ = app.open_project(&dir);
    }
}

/// Asks for a folder, makes a new project in it and opens that.
pub(crate) fn create_project(app: &mut App) {
    let Some(dir) = rfd::FileDialog::new().pick_folder() else {
        return;
    };
    match new_project(&dir) {
        Ok(()) => {
            let _ = app.open_project(&dir);
        }
        Err(e) => app.status_error = Some(format!("Could not create a project: {e}")),
    }
}

/// Opens the project the install's links point at.
pub(crate) fn open_active(app: &mut App) {
    match app.install.as_ref().and_then(active_project) {
        Some(dir) => {
            let _ = app.open_project(&dir);
        }
        None if app.install.is_none() => {
            app.status_note = Some("No Shell install was found".into());
        }
        None => {
            app.status_note =
                Some("The install holds real files; Apply a project to make one active".into());
        }
    }
}

fn file_menu(app: &mut App, ui: &mut egui::Ui) {
    if ui.button("Open folder…").clicked() {
        ui.close();
        open_folder(app);
    }
    let mut pick = None;
    ui.add_enabled_ui(!app.recent.is_empty(), |ui| {
        ui.menu_button("Recent", |ui| {
            for p in &app.recent {
                if ui.button(p.display().to_string()).clicked() {
                    ui.close();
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
        ui.close();
        app.user_save(false);
    }
    let save_all = egui::Button::new("Save all").shortcut_text("Ctrl+Shift+S");
    if ui.add_enabled(app.ws.is_some(), save_all).clicked() {
        ui.close();
        app.user_save(true);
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
        ui.close();
        app.undo(now);
    }
    let redo = egui::Button::new("Redo").shortcut_text("Ctrl+Y");
    if ui
        .add_enabled(has_doc, redo)
        .on_hover_text("Also Ctrl+Shift+Z")
        .clicked()
    {
        ui.close();
        app.redo(now);
    }
    ui.separator();
    let find = egui::Button::new("Find…").shortcut_text("Ctrl+F");
    if ui.add_enabled(has_doc, find).clicked() {
        ui.close();
        app.open_find(ui.ctx());
    }
    let search = egui::Button::new("Find in project…").shortcut_text("Ctrl+Shift+F");
    if ui.add_enabled(app.ws.is_some(), search).clicked() {
        ui.close();
        app.open_project_search(ui.ctx());
    }
    ui.separator();
    let format = egui::Button::new("Format document").shortcut_text("Shift+Alt+F");
    if ui.add_enabled(has_doc, format).clicked() {
        ui.close();
        app.format_document();
    }
    let format_all = egui::Button::new("Format all project files");
    if ui
        .add_enabled(app.ws.is_some(), format_all)
        .on_hover_text("Files with unsaved changes are formatted in the editor; others are saved")
        .clicked()
    {
        ui.close();
        app.format_all();
    }
    let mut on_save = app.format_on_save();
    ui.scope(|ui| {
        style::outline_marks(ui.style_mut());
        if ui.checkbox(&mut on_save, "Format on save").changed() {
            app.set_format_on_save(on_save);
        }
    });
    ui.menu_button("Indent", |ui| {
        style::outline_marks(ui.style_mut());
        for indent in IndentSetting::ALL {
            if ui.radio(app.indent() == indent, indent.label()).clicked() {
                app.set_indent(indent);
                ui.close();
            }
        }
    });
    ui.separator();
    let blocks = app.entry_blocks();
    if let Some(action) = entry_action_buttons(ui, &blocks, " entry") {
        app.run_entry_action(ui.ctx(), action);
    }
    ui.separator();
    let has_entry = app.windows_item_note().is_none() && app.current_entry().is_some();
    let delete = egui::Button::new("Delete entry").shortcut_text("Del");
    if ui.add_enabled(has_entry, delete).clicked() {
        ui.close();
        app.delete_selected();
    }
}

fn project_menu(app: &mut App, ui: &mut egui::Ui) {
    let has_project = app.ws.is_some();
    if ui.button("New project…").clicked() {
        ui.close();
        create_project(app);
    }
    let copy = egui::Button::new("Copy project…");
    if ui.add_enabled(has_project, copy).clicked()
        && let Some(dir) = rfd::FileDialog::new().pick_folder()
        && let Some(root) = app.ws.as_ref().map(|ws| ws.root().to_path_buf())
    {
        ui.close();
        // Copied from disk: asked before the open, which may leave the unsaved edits behind.
        let unsaved = app.dirty_count() > 0;
        match copy_project(&root, &dir) {
            Ok(report) => {
                let _ = app.open_project(&dir);
                // After the open, which clears the note.
                app.status_note = Some(report_note(
                    "Copied",
                    "to the new project",
                    &report,
                    unsaved,
                ));
            }
            Err(e) => app.status_error = Some(format!("Could not copy the project: {e}")),
        }
    }
    if ui.button("Open active project").clicked() {
        ui.close();
        open_active(app);
    }
    ui.separator();
    let to_folder = egui::Button::new("Export to folder…");
    if ui.add_enabled(has_project, to_folder).clicked()
        && let Some(dir) = rfd::FileDialog::new().pick_folder()
    {
        ui.close();
        export(app, "folder", |root| copy_project(root, &dir));
    }
    let to_zip = egui::Button::new("Export to zip…");
    if ui.add_enabled(has_project, to_zip).clicked()
        && let Some(file) = rfd::FileDialog::new()
            .add_filter("Zip archive", &["zip"])
            .set_file_name("project.zip")
            .save_file()
    {
        ui.close();
        export(app, "zip", |root| export_zip(root, &file));
    }
    ui.separator();
    let foreign_install = app.install.is_some() && !app.install_is_detected();
    let apply = egui::Button::new("Apply…");
    if ui
        .add_enabled(apply::can_apply(app), apply)
        .on_disabled_hover_text(if foreign_install {
            apply::NOT_DETECTED
        } else {
            "Needs a Shell install and an open project"
        })
        .clicked()
    {
        ui.close();
        apply::open(app);
    }
    let switch = egui::Button::new("Switch back…");
    if ui
        .add_enabled(switch_back::can_open(app), switch)
        .on_disabled_hover_text(if app.install.is_none() {
            "No Shell install was found"
        } else if foreign_install {
            apply::NOT_DETECTED
        } else {
            "There is no folder for the link history (%LOCALAPPDATA% is not set)"
        })
        .clicked()
    {
        ui.close();
        switch_back::open(app);
    }
    ui.separator();
    let has_install = app.install.is_some();
    if ui
        .add_enabled(has_install, egui::Button::new("Reload Shell…"))
        .clicked()
    {
        ui.close();
        reload::open(app);
    }
    if ui
        .add_enabled(
            app.shell_log.can_check(),
            egui::Button::new("Check shell.log"),
        )
        .on_disabled_hover_text("Open Reload Shell… first: it notes where the log ends")
        .clicked()
    {
        ui.close();
        reload::check(app);
    }
    if ui.button("Install folder…").clicked() {
        ui.close();
        install_folder::open(app);
    }
}

/// Runs an export of the open project and reports it in the status bar. It exports what is on
/// disk, so unsaved changes are left out (and the note says so).
fn export(
    app: &mut App,
    what: &str,
    run: impl FnOnce(&std::path::Path) -> std::io::Result<CopyReport>,
) {
    let Some(root) = app.ws.as_ref().map(|ws| ws.root().to_path_buf()) else {
        return;
    };
    let unsaved = app.dirty_count() > 0;
    match run(&root) {
        Ok(report) => {
            app.succeeded();
            app.status_note = Some(report_note(
                "Exported",
                &format!("to a {what}"),
                &report,
                unsaved,
            ));
        }
        Err(e) => app.status_error = Some(format!("Could not export: {e}")),
    }
}

/// The status note for a finished copy or export: what was done, what was left out.
fn report_note(verb: &str, to: &str, report: &CopyReport, unsaved: bool) -> String {
    let mut note = format!("{verb} {} files {to}", report.files.len());
    if !report.skipped.is_empty() {
        note.push_str(&format!(", {} skipped", report.skipped.len()));
    }
    if unsaved {
        note.push_str(" (unsaved changes are not included)");
    }
    note
}
