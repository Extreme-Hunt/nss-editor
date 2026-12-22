//! The prompt for unsaved changes an earlier session left behind (see `recovery`): Restore,
//! Discard or Not now.

use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;

use crate::app::App;
use crate::recovery;

/// How long ago `time` (seconds since 1970) was.
fn ago(time: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(time, |d| d.as_secs());
    let (n, unit) = match now.saturating_sub(time) {
        s if s < 60 => return "less than a minute ago".into(),
        s if s < 3600 => (s / 60, "minute"),
        s if s < 86_400 => (s / 3600, "hour"),
        s => (s / 86_400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

pub(crate) fn show(app: &mut App, ctx: &egui::Context) {
    let Some((file, kept)) = &app.dialogs.recover else {
        return;
    };
    let file = file.clone();
    let (mut restore, mut discard, mut later) = (false, false, false);
    let modal = egui::Modal::new(egui::Id::unique("recover_prompt")).show(ctx, |ui| {
        ui.set_max_width(640.0);
        ui.heading("Restore unsaved changes?");
        ui.label(format!(
            "NSS Editor ended before these changes in {} were saved ({}):",
            kept.root.display(),
            ago(kept.time)
        ));
        egui::ScrollArea::vertical()
            .id_salt("recover_files")
            .max_height(160.0)
            .show(ui, |ui| {
                for f in &kept.files {
                    let rel = f.path.strip_prefix(&kept.root).unwrap_or(&f.path);
                    ui.label(rel.display().to_string());
                }
            });
        ui.label("Restore opens the project with them as unsaved changes; no file is written until you save. If a file has changed since, you are asked which version to keep. Discard can't be undone.");
        ui.horizontal(|ui| {
            restore = ui.button("Restore").clicked();
            discard = ui.button("Discard").clicked();
            later = ui
                .button("Not now")
                .on_hover_text("Asks again at the next start")
                .clicked();
        });
    });
    if restore {
        restore_kept(app, &file);
    } else if discard {
        recovery::discard(&file);
    }
    if restore || discard || later || modal.should_close() {
        app.dialogs.recover = None;
    }
}

/// Opens the project of the offered copy and puts its texts back as unsaved edits. The copy in
/// `file` is deleted once this session's own copy holds them.
fn restore_kept(app: &mut App, file: &Path) {
    let Some((_, kept)) = app.dialogs.recover.take() else {
        return;
    };
    // The status bar says why; the copy stays for the next start.
    if app.open_project(&kept.root).is_err() || app.dirty_count() > 0 {
        return;
    }
    let now = Instant::now();
    let Some(ws) = app.ws.as_mut() else { return };
    let mut failed = Vec::new();
    for f in &kept.files {
        if !ws.restore(&f.path, &f.text, f.base.as_deref(), now) {
            failed.push(f.path.display().to_string());
        }
    }
    let written = app
        .recovery
        .as_mut()
        .is_some_and(|r| r.write(app.ws.as_ref(), now).is_ok());
    if let Some(first) = kept.files.first() {
        app.open_file(&first.path);
    }
    if !failed.is_empty() {
        app.status_error = Some(format!(
            "Could not put back {}; the text is still in {}",
            failed.join(", "),
            file.display()
        ));
    } else if written {
        recovery::discard(file);
    }
}
