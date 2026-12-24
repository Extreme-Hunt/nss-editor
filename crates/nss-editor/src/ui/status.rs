//! The status bar: the errors, each in full on lines of its own, then one line with the project
//! path, the unsaved-file count, passing notes and the button for the text.

use eframe::egui::{self, Align, Color32, Label, Layout, RichText, TextStyle};

use crate::app::App;
use crate::install::Live;
use crate::ui::shown_path;

/// The project path keeps this share of the line when there are notes.
const PATH_SHARE: f32 = 0.4;

/// Whether the project is live takes no more than this share of the line.
const LIVE_SHARE: f32 = 0.6;

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    egui::Panel::bottom("status_bar").show(ui, |ui| {
        ui.scope_builder(
            egui::UiBuilder::new().accessibility_label("Status bar"),
            |ui| {
                errors(app, ui);
                ui.horizontal(|ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        text_button(app, ui);
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| line(app, ui));
                    });
                });
            },
        );
    });
}

/// The project path, the unsaved-file count and passing notes.
fn line(app: &App, ui: &mut egui::Ui) {
    let notes: Vec<&String> = [&app.status_note, &app.format_note]
        .into_iter()
        .flatten()
        .collect();
    match &app.ws {
        Some(ws) => {
            let share = if notes.is_empty() { 0.8 } else { PATH_SHARE };
            let path = shown_path(ws.root());
            let live = live_text(app.live());
            // The path gives way to whether the project is live.
            let room = ui.available_width();
            let live_width = live.as_ref().map_or(0.0, |text| {
                (text_width(ui, text) + 1.0).min(room * LIVE_SHARE)
            });
            let path_width = (room - live_width) * share;
            let short = shorten_path(ui, &path, path_width);
            let label = narrow_label(ui, path_width, &short);
            if short != path {
                label.on_hover_text(path);
            }
            if let Some(live) = live {
                ui.separator();
                narrow_label(ui, live_width, &live).on_hover_text(RELOADS);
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
        narrow_label(ui, width, note);
    }
}

/// A label cut off at `width`; its tooltip then has the whole of it.
fn narrow_label(ui: &mut egui::Ui, width: f32, text: &str) -> egui::Response {
    ui.scope(|ui| {
        ui.set_max_width(width);
        ui.add(Label::new(text).truncate())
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

const RELOADS: &str = "Shell loads saved changes at its next reload: Ctrl+right-click the desktop";

/// How the project relates to what Shell loads; nothing when no install is known.
fn live_text(live: &Live) -> Option<String> {
    let unlinked = match live {
        Live::Unknown => return None,
        Live::No => return Some("Not live: Apply to use it".into()),
        Live::Yes { unlinked } => unlinked,
    };
    let names = match unlinked.as_slice() {
        [] => return Some("Live: saving is enough".into()),
        [names @ .., last] if (1..3).contains(&names.len()) => {
            format!("{} and {last}", names.join(", "))
        }
        [name] => name.clone(),
        [first @ .., _] => format!("{} and {} more", first[..3].join(", "), unlinked.len() - 3),
    };
    let them = if unlinked.len() == 1 { "it" } else { "them" };
    Some(format!("Live, except {names}: Apply links {them}"))
}

/// Shows or hides the text; at the right end, always in the same place.
fn text_button(app: &mut App, ui: &mut egui::Ui) {
    if app.ws.is_none() {
        return;
    }
    let shown = app.text_shown();
    let name = if shown { "Hide text" } else { "Show text" };
    let r = ui
        .add_enabled(app.panels.preview, egui::Button::new(name))
        .on_hover_text("Ctrl+E")
        .on_disabled_hover_text("The text always shows while the preview is hidden");
    if r.clicked() {
        app.set_text_shown(!shown);
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_live_text_names_what_apply_would_link() {
        let text = |names: &[&str]| {
            let unlinked = names.iter().map(|s| s.to_string()).collect();
            live_text(&Live::Yes { unlinked }).unwrap()
        };
        assert_eq!(text(&[]), "Live: saving is enough");
        assert_eq!(text(&["a"]), "Live, except a: Apply links it");
        assert_eq!(text(&["a", "b"]), "Live, except a and b: Apply links them");
        assert_eq!(
            text(&["a", "b", "c"]),
            "Live, except a, b and c: Apply links them"
        );
        assert_eq!(
            text(&["a", "b", "c", "d"]),
            "Live, except a, b, c and 1 more: Apply links them"
        );
        assert_eq!(live_text(&Live::Unknown), None);
    }
}
