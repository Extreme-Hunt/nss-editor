//! The prompt for unsaved changes an earlier session left behind (see `recovery`): Restore,
//! Discard or Not now.

use std::path::Path;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;

use crate::app::App;
use crate::app::busy::Then;
use crate::recovery::{self, Kept};
use crate::ui::dialog;
use crate::ui::direction::shown;
use crate::ui::over::main_button;
use nss_model::project::relative;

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
    let Some((_, kept)) = app.dialogs.recover.first() else {
        return;
    };
    let ((restore, later, discard), dismissed) = dialog::show(
        ctx,
        "recover_prompt",
        "Restore unsaved changes?",
        520.0,
        |ui| {
            dialog::scroll(ui, |ui| {
                ui.label(shown(
                    ui,
                    format!(
                        "NSS Editor ended before these changes in {} were saved ({}):",
                        kept.root.display(),
                        ago(kept.time)
                    ),
                ));
                for f in &kept.files {
                    let file = egui::RichText::new(relative(&kept.root, &f.path));
                    ui.label(shown(ui, file.monospace()));
                }
                ui.weak("Restore opens the project with them as unsaved changes; no file is written until you save. If a file has changed since, you are asked which version to keep. Discard can't be undone.");
            });
            dialog::footer(ui, |ui| {
                let restore = main_button(ui, "Restore", None);
                dialog::focus_safe(ui, &restore);
                let later = ui
                    .button("Not now")
                    .on_hover_text("Asks again at the next start");
                let discard = dialog::danger(ui, "Discard");
                (restore.clicked(), later.clicked(), discard.clicked())
            })
        },
    );
    if !(restore || discard || later || dismissed) {
        return;
    }
    // When it was not restored, the next one is offered.
    let (file, kept) = app.dialogs.recover.remove(0);
    if restore {
        let root = kept.root.clone();
        let unopened = format!(
            "The unsaved text is still in {}, and is offered again at the next start. If the \
             project's folder was renamed or moved, put it back to {} first",
            file.display(),
            root.display()
        );
        let restore = Some((file, kept));
        // When that fails, the copy stays for the next start.
        app.open_and(
            &root,
            Then {
                restore,
                unopened: Some(unopened),
                ..Then::default()
            },
        );
    } else if discard {
        recovery::discard(&file);
    }
}

/// Puts the texts `kept` back into their project, which was just opened, as unsaved edits. The copy
/// in `file` is deleted once this session's own copy holds them.
pub(crate) fn put_back(app: &mut App, file: &Path, kept: &Kept) {
    let now = Instant::now();
    let Some(ws) = app.ws.as_mut() else { return };
    let mut failed = Vec::new();
    for f in &kept.files {
        if !ws.restore(&f.path, &f.text, f.base.as_deref(), f.encoding, now) {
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
        app.add_error(format!(
            "Could not put back {}; the text is still in {}",
            failed.join(", "),
            file.display()
        ));
    } else if written {
        recovery::discard(file);
    }
}
