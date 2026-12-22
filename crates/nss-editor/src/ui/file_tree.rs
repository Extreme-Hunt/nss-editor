//! The project file tree, grouped by folder. Files `shell.nss` doesn't reach
//! are greyed; dirty files carry `●`. Files that can't be read are listed but can't be opened.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use eframe::egui;

use crate::app::App;
use crate::ui::file_label;

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    let Some(ws) = &app.ws else {
        ui.weak("No project open. File ▸ Open folder…");
        return;
    };
    // Relative folder → files; the root's own files are under "".
    let mut groups: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    let unreadable = ws.unreadable().keys().map(PathBuf::as_path);
    let unopened = unreadable.filter(|f| {
        ws.doc(f).is_none() && f.extension().is_some_and(|e| e.eq_ignore_ascii_case("nss"))
    });
    for f in ws.files().chain(unopened) {
        let rel = f.strip_prefix(ws.root()).unwrap_or(f);
        let dir = rel.parent().map(Path::to_path_buf).unwrap_or_default();
        groups.entry(dir).or_default().push(f.to_path_buf());
    }
    let mut open = None;
    ui.scope_builder(egui::UiBuilder::new().accessibility_label("Files"), |ui| {
        egui::ScrollArea::vertical()
            .id_salt("file_tree")
            .max_height(ui.available_height() * 0.5)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for (dir, files) in &groups {
                    if dir.as_os_str().is_empty() {
                        file_rows(app, ui, files, &mut open);
                    } else {
                        egui::CollapsingHeader::new(dir.display().to_string())
                            .id_salt(dir)
                            .default_open(true)
                            .show(ui, |ui| file_rows(app, ui, files, &mut open));
                    }
                }
            });
    });
    if let Some(path) = open {
        app.open_file(&path);
    }
}

fn file_rows(app: &App, ui: &mut egui::Ui, files: &[PathBuf], open: &mut Option<PathBuf>) {
    let Some(ws) = &app.ws else { return };
    for f in files {
        if let Some(why) = ws.unreadable().get(f)
            && ws.doc(f).is_none()
        {
            ui.weak(file_label(app, f)).on_hover_text(format!(
                "{}\nCan't be read: {}",
                f.display(),
                why.error
            ));
            continue;
        }
        let reachable = ws.is_reachable(f);
        let mut text = egui::RichText::new(file_label(app, f));
        let mut hover = f.display().to_string();
        let selected = app.active.as_deref() == Some(f.as_path());
        if !reachable {
            if !selected {
                text = text.color(ui.visuals().weak_text_color());
            }
            hover.push_str("\nNot imported by shell.nss");
        }
        if ui
            .selectable_label(selected, text)
            .on_hover_text(hover)
            .clicked()
        {
            *open = Some(f.clone());
        }
    }
}
