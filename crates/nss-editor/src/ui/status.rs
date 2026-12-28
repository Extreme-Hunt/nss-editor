//! The status bar: the errors, each in full on lines of its own, then one line with the project
//! path and passing notes.

use eframe::egui::accesskit::Live;
use eframe::egui::{self, Color32, Label, RichText, TextStyle};

use crate::app::App;
use crate::ui::direction::{cut, shown};
use crate::ui::{announced, number, shown_path};

/// The project path keeps this share of the line when there are notes.
const PATH_SHARE: f32 = 0.4;

/// The height of the line, which has no buttons.
const LINE_HEIGHT: f32 = 20.0;

/// The error that can be dismissed.
const DISMISSABLE: &str = "status_error";

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    number::pass_on_note(app, ui.ctx());
    egui::Panel::bottom("status_bar").show(ui, |ui| {
        ui.scope_builder(
            egui::UiBuilder::new().accessibility_label("Status bar"),
            |ui| {
                errors(app, ui);
                ui.spacing_mut().interact_size.y = LINE_HEIGHT;
                ui.horizontal(|ui| line(app, ui));
            },
        );
    });
}

/// The project path and passing notes.
fn line(app: &App, ui: &mut egui::Ui) {
    let notes: Vec<(&String, &str)> = [&app.status_note, &app.format_note]
        .into_iter()
        .zip(["note", "format_note"])
        .filter_map(|(note, name)| Some((note.as_ref()?, name)))
        .collect();
    match &app.ws {
        Some(ws) => {
            let share = if notes.is_empty() { 0.8 } else { PATH_SHARE };
            let path = shown_path(ws.root());
            let path_width = ui.available_width() * share;
            let short = shorten_path(ui, &path, path_width);
            let label = narrow_label(ui, path_width, &short);
            if short != path {
                label.on_hover_text(shown(ui, path));
            }
        }
        None => {
            ui.weak("No project open");
        }
    };
    for (i, (note, name)) in notes.iter().enumerate() {
        ui.separator();
        // Each gets its share of what is left; the tooltip has the whole of it.
        let width = ui.available_width() / (notes.len() - i) as f32;
        announced(ui, name, Live::Polite, |ui| narrow_label(ui, width, note));
    }
}

/// A label cut off at `width`; its tooltip then has the whole of it.
fn narrow_label(ui: &mut egui::Ui, width: f32, text: &str) -> egui::Response {
    ui.scope(|ui| {
        ui.set_max_width(width);
        cut(ui, text)
    })
    .inner
}

fn text_width(ui: &egui::Ui, text: &str) -> f32 {
    let font = TextStyle::Body.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), font, Color32::WHITE);
    galley.size().x
}

/// The errors, wrapped so the reason at the end always shows. A failed save stays until the file
/// is saved; any other error until something succeeds or it is dismissed.
fn errors(app: &mut App, ui: &mut egui::Ui) {
    let errors: Vec<(String, &str)> = [
        (app.save_error(), "save_error"),
        (app.watch_error.clone(), "watch_error"),
        (app.status_error.clone(), DISMISSABLE),
    ]
    .into_iter()
    .filter_map(|(e, name)| Some((e?, name)))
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
            for (error, name) in errors {
                ui.horizontal_top(|ui| {
                    ui.scope(|ui| {
                        ui.set_max_width(ui.available_width() - 32.0);
                        let text = RichText::new(error).color(ui.visuals().error_fg_color);
                        let label = Label::new(shown(ui, text)).wrap();
                        announced(ui, name, Live::Assertive, |ui| ui.add(label));
                    });
                    if name == DISMISSABLE {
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
    let fits = |s: &str| text_width(ui, s) <= width;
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
