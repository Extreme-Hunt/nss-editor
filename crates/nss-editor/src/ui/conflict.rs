//! The external-change prompt for the first queued conflict: a file with
//! unsaved edits changed (or was deleted) on disk. Reload, Keep mine, or View
//! diff (modified files only).

use std::path::Path;
use std::time::SystemTime;

use eframe::egui;
use nss_model::links::leads_to_share;
use nss_model::project::{SourceFile, relative};

use crate::app::{App, DiffView};
use crate::ui::direction::shown;
use crate::ui::over::main_button;
use crate::ui::{dialog, shown_path};
use crate::workspace::{ConflictKind, Resolution};

/// `mine` → `disk` as a unified diff.
fn unified_diff(mine: &str, disk: &str) -> String {
    similar::TextDiff::from_lines(mine, disk)
        .unified_diff()
        .header("yours", "on disk")
        .to_string()
}

/// What identifies the disk version: modification time and length.
fn disk_stamp(app: &App, path: &Path) -> Option<(SystemTime, u64)> {
    let root = app.ws.as_ref().map(|ws| ws.root());
    if leads_to_share(root, path) {
        return None;
    }
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// The diff of the document against the file on disk now.
fn diff_view(app: &App, path: &Path) -> DiffView {
    let ws = app.ws.as_ref();
    let mine = ws
        .and_then(|ws| ws.doc(path))
        .map(|d| d.text().to_string())
        .unwrap_or_default();
    let stamp = disk_stamp(app, path);
    let root = ws.map_or(Path::new(""), |ws| ws.root());
    let text = match SourceFile::load_in(root, path) {
        Ok(sf) => unified_diff(&mine, &sf.text),
        Err(e) => format!("Could not read {}: {e}", path.display()),
    };
    DiffView {
        path: path.to_path_buf(),
        stamp,
        text,
    }
}

/// The diff in a field, in two colours without a verdict: neither side is the wrong one.
fn show_diff(ui: &mut egui::Ui, diff: &str) {
    let look = ui.visuals();
    let (mine, disk) = (look.warn_fg_color, look.hyperlink_color);
    let text = look.text_color();
    ui.horizontal(|ui| {
        ui.colored_label(mine, "- yours");
        ui.colored_label(disk, "+ on disk");
    });
    let field = egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(4.0)
        .inner_margin(8.0);
    // Else the dialog would keep the height it had without the diff.
    let height = (ui.ctx().content_rect().height() - 280.0).clamp(80.0, 400.0);
    field.show(ui, |ui| {
        egui::ScrollArea::both()
            .id_salt("conflict_diff")
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for line in diff.lines() {
                    let color = match line.chars().next() {
                        Some('+') => disk,
                        Some('-') => mine,
                        _ => text,
                    };
                    ui.label(shown(
                        ui,
                        egui::RichText::new(line).monospace().color(color),
                    ));
                }
            });
    });
}

pub(crate) fn show(app: &mut App, ctx: &egui::Context) {
    let Some((path, kind)) = app
        .ws
        .as_ref()
        .and_then(|ws| ws.conflicts().first().cloned())
    else {
        app.dialogs.diff = None;
        return;
    };
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let whole = shown_path(&path);
    let mut choice = None;
    let mut view_diff = false;
    // A shown diff follows the file if it changes on disk again.
    if app
        .dialogs
        .diff
        .as_ref()
        .is_some_and(|d| d.path == path && d.stamp != disk_stamp(app, &path))
    {
        app.dialogs.diff = Some(diff_view(app, &path));
    }
    let diff = app
        .dialogs
        .diff
        .as_ref()
        .filter(|d| d.path == path)
        .map(|d| d.text.as_str());
    let ws = app.ws.as_ref();
    let moved_to = ws.and_then(|ws| Some(relative(ws.root(), ws.moved_to(&path)?)));
    let heading = match kind {
        ConflictKind::Deleted if moved_to.is_some() => format!("{name} was moved"),
        ConflictKind::Modified => format!("{name} changed on disk"),
        ConflictKind::Deleted => format!("{name} was deleted"),
    };
    // Neither Esc nor the veil settles it, so it stays.
    dialog::show(ctx, "conflict_prompt", &heading, 600.0, |ui| {
        dialog::scroll(ui, |ui| match kind {
            ConflictKind::Modified => {
                ui.label(shown(
                    ui,
                    format!(
                        "{whole} was changed by another program, and has unsaved changes here."
                    ),
                ));
                if let Some(diff) = diff {
                    show_diff(ui, diff);
                }
                ui.weak("Reload takes the disk version (Undo brings yours back). Keep mine keeps your text; saving then overwrites the disk version.");
            }
            ConflictKind::Deleted if let Some(new) = &moved_to => {
                let text = format!("{whole} has unsaved changes here, and is {new} now.");
                ui.label(shown(ui, text));
                ui.weak("Go on there takes your text along, still unsaved. Keep mine keeps it here; saving writes this file again beside the other one. Reload closes this file and discards your changes; this can't be undone.");
            }
            ConflictKind::Deleted => {
                ui.label(shown(
                    ui,
                    format!(
                        "{whole} was deleted by another program, and has unsaved changes here."
                    ),
                ));
                ui.weak("Reload closes the file and discards your changes; this can't be undone. Keep mine keeps your text; saving writes the file again.");
            }
        });
        dialog::footer(ui, |ui| {
            // The prompt comes unasked, maybe while typing: the focus starts on a button that
            // loses nothing when Enter or Space was meant for the text.
            let go_on = moved_to
                .is_some()
                .then(|| main_button(ui, "Go on there", None));
            let keep = match &go_on {
                Some(_) => ui.button("Keep mine"),
                None => main_button(ui, "Keep mine", None),
            };
            let reload = match kind {
                ConflictKind::Modified => ui.button("Reload"),
                ConflictKind::Deleted => dialog::danger(ui, "Reload"),
            };
            if go_on.as_ref().is_some_and(|b| b.clicked()) {
                choice = Some(Resolution::Move);
            } else if keep.clicked() {
                choice = Some(Resolution::KeepMine);
            } else if reload.clicked() {
                choice = Some(Resolution::Reload);
            }
            if kind == ConflictKind::Modified {
                let view = ui.button("View diff");
                dialog::focus_safe(ui, &view);
                view_diff = view.clicked();
            } else {
                dialog::focus_safe(ui, go_on.as_ref().unwrap_or(&keep));
            }
        });
    });

    if view_diff {
        app.dialogs.diff = Some(diff_view(app, &path));
    }
    if let Some(r) = choice
        && let Some(ws) = app.ws.as_mut()
    {
        match ws.resolve(&path, r) {
            Ok(()) => app.dialogs.diff = None,
            Err(e) => {
                app.status_error = Some(format!("Could not read {}: {e}", path.display()));
            }
        }
    }
}
