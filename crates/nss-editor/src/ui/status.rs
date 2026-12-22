//! The status bar: the errors, each in full on lines of its own, then one line with the project
//! path, the unsaved-file count and passing notes.

use eframe::egui::{self, Color32, Label, RichText, TextStyle};

use crate::app::App;
use crate::ui::shown_path;

/// The project path keeps this share of the line when there are notes.
const PATH_SHARE: f32 = 0.4;

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    egui::Panel::bottom("status_bar").show(ui, |ui| {
        ui.scope_builder(
            egui::UiBuilder::new().accessibility_label("Status bar"),
            |ui| {
                errors(app, ui);
                ui.horizontal(|ui| {
                    let notes: Vec<&String> = [&app.status_note, &app.format_note]
                        .into_iter()
                        .flatten()
                        .collect();
                    match &app.ws {
                        Some(ws) => {
                            let share = if notes.is_empty() { 0.8 } else { PATH_SHARE };
                            let path = shown_path(ws.root());
                            let short = shorten_path(ui, &path, ui.available_width() * share);
                            let label = ui.label(&short);
                            if short != path {
                                label.on_hover_text(path);
                            }
                        }
                        None => {
                            ui.weak("No project open");
                        }
                    };
                    let dirty = app.dirty_count();
                    if dirty > 0 {
                        ui.separator();
                        ui.label(format!("● {dirty} unsaved"));
                    }
                    for (i, note) in notes.iter().enumerate() {
                        ui.separator();
                        // Each gets its share of what is left; the tooltip has the whole of it.
                        let width = ui.available_width() / (notes.len() - i) as f32;
                        ui.scope(|ui| {
                            ui.set_max_width(width);
                            ui.add(Label::new(*note).truncate());
                        });
                    }
                });
            },
        );
    });
}

/// The errors, wrapped so the reason at the end always shows. A failed save stays until the file
/// is saved; any other error until something succeeds or it is dismissed.
fn errors(app: &mut App, ui: &mut egui::Ui) {
    let errors: Vec<(String, bool)> = [
        (app.save_error(), false),
        (app.watch_error.clone(), false),
        (app.status_error.clone(), true),
    ]
    .into_iter()
    .filter_map(|(e, dismissable)| Some((e?, dismissable)))
    .collect();
    if errors.is_empty() {
        return;
    }
    let mut dismissed = false;
    egui::ScrollArea::vertical()
        .id_salt("status_errors")
        .max_height(ui.ctx().content_rect().height() * 0.25)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for (error, dismissable) in errors {
                ui.horizontal_top(|ui| {
                    ui.scope(|ui| {
                        ui.set_max_width(ui.available_width() - 32.0);
                        let text = RichText::new(error).color(ui.visuals().error_fg_color);
                        ui.add(Label::new(text).wrap());
                    });
                    if dismissable {
                        let x = ui.button("×").on_hover_text("Dismiss");
                        ui.ctx()
                            .accesskit_node_builder(x.id, |n| n.set_label("Dismiss the error"));
                        dismissed |= x.clicked();
                    }
                });
            }
        });
    if dismissed {
        app.status_error = None;
    }
}

/// `path`, or as many of its last folders as fit in `width` after "…".
pub(crate) fn shorten_path(ui: &egui::Ui, path: &str, width: f32) -> String {
    let font = TextStyle::Body.resolve(ui.style());
    let fits = |s: &str| {
        let galley = ui
            .painter()
            .layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE);
        galley.size().x <= width
    };
    if fits(path) {
        return path.to_string();
    }
    let mut short = String::new();
    for (i, _) in path.match_indices(['\\', '/']) {
        short = format!("…{}", &path[i..]);
        if fits(&short) {
            break;
        }
    }
    if short.is_empty() {
        path.to_string()
    } else {
        short
    }
}
