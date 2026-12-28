//! The prompt for unsaved changes, before the window closes or another project opens: Save all,
//! Cancel or Discard changes.

use eframe::egui;

use crate::app::{App, Pending};
use crate::ui::over::main_button;
use crate::ui::{dialog, shown_path};

enum Choice {
    Save,
    Cancel,
    Discard,
}

/// It stays, with the errors, when a save fails.
pub(crate) fn show(app: &mut App, ctx: &egui::Context) {
    let Some(pending) = app.dialogs.unsaved.clone() else {
        return;
    };
    let (choice, dismissed) = dialog::show(ctx, "unsaved_prompt", "Unsaved changes", 480.0, |ui| {
        dialog::scroll(ui, |ui| about(app, &pending, ui));
        dialog::footer(ui, |ui| {
            let save = main_button(ui, "Save all", None);
            dialog::focus_safe(ui, &save);
            let cancel = ui.button("Cancel");
            let discard =
                dialog::danger(ui, "Discard changes").on_hover_text("The changes are lost");
            match () {
                () if save.clicked() => Some(Choice::Save),
                () if cancel.clicked() => Some(Choice::Cancel),
                () if discard.clicked() => Some(Choice::Discard),
                () => None,
            }
        })
    });
    let after = match &pending {
        Pending::Open(_, then) => then.note.clone(),
        Pending::Close => None,
    };
    match choice {
        Some(Choice::Save) => {
            if app.save_all() {
                app.dialogs.unsaved = None;
                app.proceed(ctx, pending);
            } else if app.ws.as_ref().is_some_and(|w| !w.conflicts().is_empty()) {
                // A file changed on disk too: its own prompt comes first, and says so.
                app.dialogs.unsaved = None;
            }
        }
        Some(Choice::Discard) => {
            app.dialogs.unsaved = None;
            app.proceed(ctx, pending);
        }
        Some(Choice::Cancel) => app.dialogs.unsaved = None,
        None if dismissed => app.dialogs.unsaved = None,
        None => {}
    }
    if app.dialogs.unsaved.is_none() && after.is_some() {
        app.status_note = after;
    }
}

fn about(app: &App, pending: &Pending, ui: &mut egui::Ui) {
    let files: Vec<String> = app.ws.as_ref().map_or_else(Vec::new, |ws| {
        let dirty = ws.dirty_files();
        let relative = dirty.iter().map(|f| f.strip_prefix(ws.root()).unwrap_or(f));
        relative.map(shown_path).collect()
    });
    // First, so it shows without scrolling.
    if let Some(e) = app.save_error() {
        ui.colored_label(ui.visuals().error_fg_color, e);
    }
    ui.label(match files.len() {
        1 => "1 file has unsaved changes:".to_string(),
        n => format!("{n} files have unsaved changes:"),
    });
    for file in &files {
        ui.monospace(file);
    }
    ui.label(match pending {
        Pending::Open(root, _) => format!("Save before opening {}?", shown_path(root)),
        Pending::Close => "Save before closing?".to_string(),
    });
}
