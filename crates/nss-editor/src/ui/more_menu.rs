//! More, at the end of the top bar: what is used least, and what the bar has no room for.
//!
//! What does something calls `ui.close()`: egui closes a menu on a mouse click only, not when Enter
//! or assistive technology presses the button.

use std::path::{Path, PathBuf};
use std::time::Instant;

use eframe::egui;

use crate::app::{App, Pending};
use crate::config::{IndentSetting, Look};
use crate::document::History;
use crate::install::active_project;
use crate::projects::{CopyReport, copy_project, export_zip, new_project};
use crate::ui::status::shorten_path;
use crate::ui::top_bar::{Part, other_look};
use crate::ui::{
    apply, entry_action_buttons, file_name, install_folder, reload, style, switch_back,
};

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
        let shown = shorten_path(ui, &whole, PATH_WIDTH);
        if ui.button(shown).on_hover_text(whole).clicked() {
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

pub(crate) fn pick_folder() -> Option<PathBuf> {
    rfd::FileDialog::new().pick_folder()
}

/// Asks for a folder and opens it as the project. A failure is shown in the status bar.
fn open_folder(app: &mut App) {
    if let Some(dir) = pick_folder() {
        let _ = app.open_project(&dir);
    }
}

/// Asks for a folder and makes a new project in it; the folder, to be opened. A failure is shown in
/// the status bar.
pub(crate) fn create_project(app: &mut App) -> Option<PathBuf> {
    let dir = pick_folder()?;
    match new_project(&dir) {
        Ok(()) => Some(dir),
        Err(e) => {
            app.status_error = Some(format!("Could not create a project: {e}"));
            None
        }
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
        open_folder(app);
    }
    let mut pick = None;
    ui.add_enabled_ui(!app.recent.is_empty(), |ui| {
        ui.menu_button("Recent", |ui| {
            entries(ui, |ui| pick = recent_items(app, ui))
        });
    });
    if let Some(p) = pick {
        let _ = app.open_project(&p);
    }
    if ui.button("New project…").clicked() {
        ui.close();
        if let Some(dir) = create_project(app) {
            let _ = app.open_project(&dir);
        }
    }
    let copy = egui::Button::new("Copy project…");
    if ui.add_enabled(has_project, copy).clicked()
        && let Some(dir) = rfd::FileDialog::new().pick_folder()
    {
        ui.close();
        app.copy_and_open(&dir);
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
    let files = app.acts_on();
    let names: Vec<String> = files.iter().map(|f| file_name(f)).collect();
    let save = format!("Save {}", names.join(" and "));
    let save = egui::Button::new(save.trim_end()).shortcut_text("Ctrl+S");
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
impl App {
    /// Copies the project into `dir` and opens the copy.
    pub fn copy_and_open(&mut self, dir: &Path) {
        let Some(root) = self.ws.as_ref().map(|ws| ws.root().to_path_buf()) else {
            return;
        };
        // Copied from disk: asked before the open, which may leave the unsaved edits behind.
        let unsaved = self.dirty_count() > 0;
        match copy_project(&root, dir) {
            Ok(report) => {
                let note = report_note("Copied", "to the new project", &report, unsaved);
                let _ = self.open_project(dir);
                // After the open, which clears the note, and what is asked before it.
                match &mut self.dialogs.unsaved {
                    Some(Pending::Open(_, after)) => *after = Some(note),
                    _ => self.status_note = Some(note),
                }
            }
            Err(e) => self.status_error = Some(format!("Could not copy the project: {e}")),
        }
    }
}

fn report_note(verb: &str, to: &str, report: &CopyReport, unsaved: bool) -> String {
    let mut note = format!("{verb} {} files {to}", report.files.len());
    if !report.skipped.is_empty() {
        let left_out = few_names(&report.skipped);
        note.push_str(&format!(
            ", without {left_out} (links that lead back or can't be read)"
        ));
    }
    if unsaved {
        note.push_str(" (unsaved changes are not included)");
    }
    if !report.linked.is_empty() {
        let linked = few_names(&report.linked);
        note.push_str(&format!(
            ". It holds files from outside the project, which these link to: {linked}"
        ));
    }
    note
}

/// The first of `paths` by name, and how many more there are.
fn few_names(paths: &[PathBuf]) -> String {
    const SHOWN: usize = 5;
    let names = paths.iter().take(SHOWN).map(|p| p.display().to_string());
    let mut out = names.collect::<Vec<_>>().join(", ");
    if let Some(more) = paths.len().checked_sub(SHOWN).filter(|n| *n > 0) {
        out.push_str(&format!(" and {more} more"));
    }
    out
}
