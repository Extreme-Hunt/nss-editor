//! More, at the end of the top bar: what is used least, and what the bar has no room for.
//!
//! What does something calls `ui.close()`: egui closes a menu on a mouse click only, not when Enter
//! or assistive technology presses the button.

use std::path::PathBuf;
use std::time::Instant;

use eframe::egui;

use crate::app::busy::Ask;
use crate::app::{App, Tab};
use crate::config::{IndentSetting, Look};
use crate::document::History;
use crate::install::active_project;
use crate::ui::direction::shown;
use crate::ui::status::shorten_path;
use crate::ui::top_bar::{Part, other_look};
use crate::ui::{
    apply, entry_action_buttons, file_name, install_folder, reload, style, switch_back,
};

/// Making a project of the menu Shell shows now.
pub(crate) const START_FROM_SHELL: &str = "Start from Shell's current menu…";
/// What to do without an install.
pub(crate) const NO_INSTALL: &str = "No Shell install was found. Install Nilesoft Shell, or choose \
                                     its folder in More > Shell > Install folder…";

/// What a menu leaves of the window's height: the top bar and a margin.
const ABOVE_AND_BELOW: f32 = 80.0;
/// The width of a project's path in a menu.
const PATH_WIDTH: f32 = 360.0;
/// The width of the text on reports.
const REPORT_WIDTH: f32 = 300.0;
const VERSION: &str = concat!("NSS Editor ", env!("CARGO_PKG_VERSION"));
/// Where problems are reported.
const ISSUES: &str = "https://github.com/Extreme-Hunt/nss-editor/issues";

/// A menu's entries; they scroll where the window is too low for them.
pub(crate) fn entries(ui: &mut egui::Ui, body: impl FnOnce(&mut egui::Ui)) {
    let height = ui.ctx().content_rect().height() - ABOVE_AND_BELOW;
    // Else the first guess of a popup's size limits it.
    ui.set_max_height(height);
    // Beside the entries: a floating bar covers their shortcuts.
    ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
    egui::ScrollArea::vertical()
        .max_height(height)
        .show(ui, body);
}

/// More's entries; `moved` are the parts of the bar that have no room there.
pub(crate) fn show(app: &mut App, ui: &mut egui::Ui, moved: &[Part]) {
    entries(ui, |ui| {
        for part in moved {
            part.menu_entry(app, ui);
        }
        if !moved.is_empty() {
            ui.separator();
        }
        ui.menu_button("File", |ui| entries(ui, |ui| file_menu(app, ui)));
        ui.menu_button("Edit", |ui| entries(ui, |ui| edit_menu(app, ui)));
        ui.menu_button("Shell", |ui| entries(ui, |ui| shell_menu(app, ui)));
        ui.menu_button("Zoom", zoom_items);
        ui.separator();
        ui.scope(|ui| {
            style::outline_marks(ui.style_mut());
            let mut same = app.look() == Look::System;
            let name = "Same light or dark as Windows";
            if ui.checkbox(&mut same, name).changed() {
                // Off: what shows now stays.
                let (_, now) = other_look(ui);
                app.set_look(if same { Look::System } else { now });
            }
        });
        ui.separator();
        ui.menu_button("Report a problem", |ui| entries(ui, report_menu));
        if ui.button("Exit").clicked() {
            // Goes through the close request, so unsaved changes are prompted for.
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ui.separator();
        ui.weak(VERSION);
    });
}

/// What to put in a report, and the page for it. The app sends nothing.
fn report_menu(ui: &mut egui::Ui) {
    ui.set_max_width(REPORT_WIDTH);
    // A menu's own layout stretches the lines to both edges.
    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.label(format!(
        "Say what you did, what happened and that you have {VERSION}. After a crash, add crash.log \
         from %LOCALAPPDATA%\\nss-editor."
    ));
        ui.label("A config or a log can hold private paths and names. Read it before you add it.");
    });
    let page = ui.button("Open the page for reports");
    if page.on_hover_text(ISSUES).clicked() {
        ui.close();
        ui.ctx().open_url(egui::OpenUrl::new_tab(ISSUES));
    }
}

/// A button per recent project; the one clicked.
fn recent_items(app: &App, ui: &mut egui::Ui) -> Option<PathBuf> {
    let mut pick = None;
    for path in &app.recent {
        let whole = path.display().to_string();
        let short = shorten_path(ui, &whole, PATH_WIDTH);
        let button = ui.button(shown(ui, short));
        if button.on_hover_text(shown(ui, whole)).clicked() {
            ui.close();
            pick = Some(path.clone());
        }
    }
    pick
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

/// Opens the project the install's links point at.
pub(crate) fn open_active(app: &mut App) {
    match app.install.as_ref().and_then(active_project) {
        Some(dir) => app.open_project(&dir),
        None if app.install.is_none() => {
            app.status_note = Some(NO_INSTALL.into());
        }
        None => {
            app.status_note = Some(format!(
                "Shell uses its own files now. To edit them, choose More > File > {START_FROM_SHELL}"
            ));
        }
    }
}

/// "a.nss and b.nss".
fn names(files: &[PathBuf]) -> String {
    let names: Vec<String> = files.iter().map(|f| file_name(f)).collect();
    names.join(" and ")
}

fn file_menu(app: &mut App, ui: &mut egui::Ui) {
    let has_project = app.ws.is_some();
    let open = egui::Button::new("Open project…");
    if ui.add_enabled(has_project, open).clicked() {
        ui.close();
        if !app.shows_start() {
            app.toggle_start(None);
        }
    }
    if ui.button("Open folder…").clicked() {
        ui.close();
        app.ask(Ask::OpenFolder);
    }
    let mut pick = None;
    ui.add_enabled_ui(!app.recent.is_empty(), |ui| {
        ui.menu_button("Recent", |ui| {
            entries(ui, |ui| pick = recent_items(app, ui))
        });
    });
    if let Some(p) = pick {
        app.open_project(&p);
    }
    if ui.button("New project…").clicked() {
        ui.close();
        app.ask(Ask::NewProject);
    }
    let start = egui::Button::new(START_FROM_SHELL);
    let start = ui.add_enabled(app.install.is_some(), start);
    if start.on_disabled_hover_text(NO_INSTALL).clicked() {
        ui.close();
        app.ask(Ask::ShellConfig);
    }
    let copy = egui::Button::new("Copy project…");
    if ui.add_enabled(has_project, copy).clicked() {
        ui.close();
        app.ask(Ask::CopyProject);
    }
    if ui.button("Open active project").clicked() {
        ui.close();
        open_active(app);
    }
    ui.separator();
    let to_folder = egui::Button::new("Export to folder…");
    if ui.add_enabled(has_project, to_folder).clicked() {
        ui.close();
        app.ask(Ask::ExportFolder);
    }
    let to_zip = egui::Button::new("Export to zip…");
    if ui.add_enabled(has_project, to_zip).clicked() {
        ui.close();
        app.ask(Ask::ExportZip);
    }
    ui.separator();
    let files = app.acts_on();
    let save = format!("Save {}", names(&files));
    let save = egui::Button::new(shown(ui, save.trim_end())).shortcut_text("Ctrl+S");
    if ui.add_enabled(!files.is_empty(), save).clicked() {
        ui.close();
        app.user_save(false);
    }
    let save_all = egui::Button::new("Save all").shortcut_text("Ctrl+Shift+S");
    if ui.add_enabled(has_project, save_all).clicked() {
        ui.close();
        app.user_save(true);
    }
}

fn edit_menu(app: &mut App, ui: &mut egui::Ui) {
    let now = Instant::now();
    let has_doc = app.active.is_some();
    let undo = egui::Button::new("Undo").shortcut_text("Ctrl+Z");
    if ui.add_enabled(app.can_step(History::Undo), undo).clicked() {
        ui.close();
        app.undo(now);
    }
    let redo = egui::Button::new("Redo").shortcut_text("Ctrl+Y");
    if ui
        .add_enabled(app.can_step(History::Redo), redo)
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
    let files = app.to_format();
    // Elsewhere it is not in sight which file is meant.
    let format = match app.tab() == Tab::Text || files.is_empty() {
        true => "Format document".into(),
        false => format!("Format {}", names(&files)),
    };
    let format = egui::Button::new(shown(ui, format)).shortcut_text("Shift+Alt+F");
    if ui.add_enabled(!files.is_empty(), format).clicked() {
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
    let has_entry = app.no_entry().is_none();
    let delete = egui::Button::new("Delete entry").shortcut_text("Del");
    if ui.add_enabled(has_entry, delete).clicked() {
        ui.close();
        app.delete_selected();
    }
}

/// What concerns the Shell install; Apply is in the bar.
fn shell_menu(app: &mut App, ui: &mut egui::Ui) {
    let foreign_install = app.install.is_some() && !app.install_is_detected();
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
