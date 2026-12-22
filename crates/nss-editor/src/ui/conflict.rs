//! The external-change prompt for the first queued conflict: a file with
//! unsaved edits changed (or was deleted) on disk. Reload, Keep mine, or View
//! diff (modified files only).

use std::path::Path;
use std::time::SystemTime;

use eframe::egui;
use nss_model::project::SourceFile;

use crate::app::{App, DiffView};
use crate::ui::{dialog_width, focus_first, shown_path};
use crate::workspace::{ConflictKind, Resolution};

/// `mine` → `disk` as a unified diff.
fn unified_diff(mine: &str, disk: &str) -> String {
    similar::TextDiff::from_lines(mine, disk)
        .unified_diff()
        .header("mine", "disk")
        .to_string()
}

/// What identifies the disk version: modification time and length.
fn disk_stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// The diff of the document against the file on disk now.
fn diff_view(app: &App, path: &Path) -> DiffView {
    let mine = app
        .ws
        .as_ref()
        .and_then(|ws| ws.doc(path))
        .map(|d| d.text().to_string())
        .unwrap_or_default();
    let stamp = disk_stamp(path);
    let text = match SourceFile::load(path) {
        Ok(sf) => unified_diff(&mine, &sf.text),
        Err(e) => format!("Could not read {}: {e}", path.display()),
    };
    DiffView {
        path: path.to_path_buf(),
        stamp,
        text,
    }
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
    let shown = shown_path(&path);
    let mut choice = None;
    let mut view_diff = false;
    // A shown diff follows the file if it changes on disk again.
    if app
        .dialogs
        .diff
        .as_ref()
        .is_some_and(|d| d.path == path && d.stamp != disk_stamp(&path))
    {
        app.dialogs.diff = Some(diff_view(app, &path));
    }
    let diff = app
        .dialogs
        .diff
        .as_ref()
        .filter(|d| d.path == path)
        .map(|d| d.text.as_str());
    // No backdrop or Esc dismissal: the conflict stays until it's settled.
    egui::Modal::new(egui::Id::unique("conflict_prompt")).show(ctx, |ui| {
        ui.set_max_width(dialog_width(ctx, 640.0));
        match kind {
            ConflictKind::Modified => {
                ui.heading(format!("{name} changed on disk"));
                ui.label(format!(
                    "{shown} was changed by another program, and has unsaved changes here."
                ));
                ui.label("Reload takes the disk version (Undo brings yours back). Keep mine keeps your text; saving then overwrites the disk version.");
            }
            ConflictKind::Deleted => {
                ui.heading(format!("{name} was deleted"));
                ui.label(format!(
                    "{shown} was deleted by another program, and has unsaved changes here."
                ));
                ui.label("Reload closes the file and discards your changes; this can't be undone. Keep mine keeps your text; saving writes the file again.");
            }
        }
        ui.horizontal(|ui| {
            if ui.button("Reload").clicked() {
                choice = Some(Resolution::Reload);
            }
            // The prompt comes unasked, maybe while typing: the focus starts on the button that
            // loses nothing when Enter or Space was meant for the text.
            let keep = ui.button("Keep mine");
            if keep.clicked() {
                choice = Some(Resolution::KeepMine);
            }
            if kind == ConflictKind::Modified {
                let view = ui.button("View diff");
                focus_first(&view);
                view_diff = view.clicked();
            } else {
                focus_first(&keep);
            }
        });
        if let Some(diff) = diff {
            ui.separator();
            // Two colours without a verdict: neither side is the wrong one.
            let mine = ui.visuals().warn_fg_color;
            let disk = ui.visuals().hyperlink_color;
            ui.horizontal(|ui| {
                ui.colored_label(mine, "- yours");
                ui.colored_label(disk, "+ on disk");
            });
            // The dialog keeps the height it had without the diff unless the diff asks for more.
            let height = (ctx.content_rect().height() - 220.0).clamp(80.0, 400.0);
            egui::ScrollArea::both()
                .id_salt("conflict_diff")
                .max_height(height)
                .min_scrolled_height(height)
                .show(ui, |ui| {
                    for line in diff.lines() {
                        let color = match line.chars().next() {
                            Some('+') => disk,
                            Some('-') => mine,
                            _ => ui.visuals().text_color(),
                        };
                        ui.label(egui::RichText::new(line).monospace().color(color));
                    }
                });
        }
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
