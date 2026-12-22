//! The scenario bar above the preview: which simulated right-click the preview evaluates.
//! One row holds what is switched often; "Edit scenario" unfolds the rest, one topic per row.
//! Edits change the current scenario in memory; "Save scenario as…" writes the list.

use std::time::Instant;

use eframe::egui::{self, UiBuilder};
use nss_eval::{BackOf, DriveKind, Scenario, Target};

use crate::app::App;
use crate::config::Backdrop;
use crate::preview_state::PreviewState;
use crate::workspace::REFRESH_DELAY;

const TARGETS: [(Target, &str); 19] = [
    (Target::File, "File"),
    (Target::Dir, "Folder"),
    (Target::Drive(DriveKind::Fixed), "Drive (fixed)"),
    (Target::Drive(DriveKind::Usb), "Drive (USB)"),
    (Target::Drive(DriveKind::Dvd), "Drive (DVD)"),
    (Target::Drive(DriveKind::Vhd), "Drive (VHD)"),
    (Target::Drive(DriveKind::Removable), "Drive (removable)"),
    (Target::Drive(DriveKind::Remote), "Drive (network)"),
    (Target::Back(BackOf::Dir), "Folder background"),
    (Target::Back(BackOf::Drive), "Drive background"),
    (Target::Back(BackOf::Desktop), "Desktop background"),
    (Target::Back(BackOf::Namespace), "Namespace background"),
    (Target::Desktop, "Desktop"),
    (Target::Taskbar, "Taskbar"),
    (Target::RecycleBin, "Recycle bin"),
    (Target::Namespace, "Namespace"),
    (Target::Computer, "This PC"),
    (Target::TitleBar, "Title bar"),
    (Target::Edit, "Text box"),
];

fn target_name(t: Target) -> &'static str {
    TARGETS
        .iter()
        .find(|(x, _)| *x == t)
        .map_or("Start", |(_, n)| n)
}

/// `count` selected paths: the first as typed, the rest named after it.
fn resize_paths(paths: &mut Vec<String>, count: usize) {
    if count <= paths.len() {
        paths.truncate(count);
        return;
    }
    let first = paths.first().cloned().unwrap_or_default();
    let (dir, name) = match first.rfind(['\\', '/']) {
        Some(i) => (&first[..=i], &first[i + 1..]),
        None => ("", first.as_str()),
    };
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    while paths.len() < count {
        let n = paths.len() + 1;
        paths.push(if first.is_empty() {
            format!(r"C:\item {n}")
        } else {
            format!("{dir}{stem} ({n}){ext}")
        });
    }
}

/// The builds the "Windows" control offers: 22H2 and 23H2.
const WINDOWS_10: u32 = 19045;
const WINDOWS_11: u32 = 22631;

fn windows_name(build: u32) -> String {
    match build {
        WINDOWS_10 => "Windows 10".into(),
        WINDOWS_11 => "Windows 11".into(),
        n => format!("Build {n}"),
    }
}

/// What the backdrop's label, choice and "Image…" take side by side. Where the bar has less room
/// left they are with the unfolded settings instead of on a second row.
const BACKDROP_WIDTH: f32 = 250.0;
/// What the unfolded settings leave for the menu, and what they get at least.
const MIN_MENU_HEIGHT: f32 = 120.0;
const MIN_DETAILS_HEIGHT: f32 = 50.0;
/// The width of the row names in the unfolded settings.
const NAME_WIDTH: f32 = 64.0;

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    let root = app.ws.as_ref().map(|ws| ws.root().to_path_buf());
    let backdrop = app.backdrop.choice().clone();
    let backdrop_note = app.backdrop.note().map(str::to_owned);
    let mut new_backdrop = None;
    let mut backdrop_fits = true;
    let p = &mut app.preview;
    let mut error = None;
    ui.scope_builder(UiBuilder::new().accessibility_label("Scenario bar"), |ui| {
        ui.horizontal_wrapped(|ui| {
            let mut current = p.current;
            let label = ui.label("Scenario");
            egui::ComboBox::from_id_salt("nss_scenario_pick")
                .selected_text(p.scenario().name.clone())
                .show_ui(ui, |ui| {
                    for (i, s) in p.scenarios.iter().enumerate() {
                        ui.selectable_value(&mut current, i, &s.name);
                    }
                })
                .response
                .labelled_by(label.id);
            p.select_scenario(current);

            let mut sc: Scenario = p.scenario().clone();
            ui.checkbox(&mut sc.keys.shift, "Shift")
                .on_hover_text("Shift is held while right-clicking");
            p.edit_scenario(sc);
            let summary = summary(p.scenario());
            let edit = egui::Button::new("Edit scenario").selected(p.scenario_open);
            if ui.add(edit).on_hover_text(summary).clicked() {
                p.scenario_open = !p.scenario_open;
            }
            backdrop_fits = ui.available_size_before_wrap().x >= BACKDROP_WIDTH;
            if backdrop_fits {
                let label = ui.label("Backdrop").id;
                new_backdrop = backdrop_picker(ui, label, &backdrop, backdrop_note.as_deref());
            }
        });
        let mut sc: Scenario = p.scenario().clone();
        if p.scenario_open {
            // It scrolls where it would leave the menu no room.
            egui::ScrollArea::vertical()
                .id_salt("nss_scenario_details")
                .max_height((ui.available_height() - MIN_MENU_HEIGHT).max(MIN_DETAILS_HEIGHT))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    details(p, ui, &mut sc);
                    p.edit_scenario(sc);
                    if !backdrop_fits {
                        row(ui, "Backdrop", |ui, name| {
                            let note = backdrop_note.as_deref();
                            new_backdrop = backdrop_picker(ui, name, &backdrop, note);
                        });
                    }
                    ui.horizontal_wrapped(|ui| save_as(p, ui, root.as_deref(), &mut error));
                });
        } else if let Some((draft, _)) = p.path_draft.take() {
            // Folded while a path was being typed: it counts as finished.
            set_first_path(&mut sc, draft);
            p.edit_scenario(sc);
            ui.ctx().request_repaint();
        }
    });
    if let Some(e) = error {
        app.status_error = Some(e);
    }
    if let Some(b) = new_backdrop {
        app.set_backdrop(b);
    }
}

/// What the folded settings hold, for the toggle's tooltip.
fn summary(sc: &Scenario) -> String {
    let held: Vec<&str> = [
        (sc.keys.ctrl, "Ctrl"),
        (sc.keys.alt, "Alt"),
        (sc.keys.win, "Win"),
        (sc.keys.lbutton, "left button"),
        (sc.keys.rbutton, "right button"),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect();
    let mut lines = vec![format!("Target: {}", target_name(sc.target))];
    match sc.paths.as_slice() {
        [] => {}
        [one] => lines.push(format!("Path: {one}")),
        [first, rest @ ..] => lines.push(format!("Path: {first} and {} more", rest.len())),
    }
    if !held.is_empty() {
        lines.push(format!("Held: {}", held.join(", ")));
    }
    let theme = if sc.dark { "dark" } else { "light" };
    lines.push(format!("{}, {theme}", windows_name(sc.windows_build)));
    lines.join("\n")
}

fn set_first_path(sc: &mut Scenario, path: String) {
    match sc.paths.first_mut() {
        Some(slot) => *slot = path,
        None if !path.is_empty() => sc.paths.push(path),
        None => {}
    }
}

/// A row of the unfolded settings: its name in a fixed column, then its controls, which get the
/// name's id.
fn row(ui: &mut egui::Ui, name: &str, controls: impl FnOnce(&mut egui::Ui, egui::Id)) {
    ui.horizontal_wrapped(|ui| {
        let size = egui::vec2(NAME_WIDTH, ui.spacing().interact_size.y);
        let label = ui
            .allocate_ui_with_layout(
                size,
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(NAME_WIDTH);
                    ui.label(name)
                },
            )
            .inner;
        controls(ui, label.id);
    });
}

/// Every setting of the scenario that isn't in the bar itself.
fn details(p: &mut PreviewState, ui: &mut egui::Ui, sc: &mut Scenario) {
    row(ui, "Target", |ui, name| {
        egui::ComboBox::from_id_salt("nss_scenario_target")
            .selected_text(target_name(sc.target))
            .show_ui(ui, |ui| {
                for (t, name) in TARGETS {
                    ui.selectable_value(&mut sc.target, t, name);
                }
                ui.selectable_value(&mut sc.target, Target::Start, "Start");
            })
            .response
            .labelled_by(name);
        let mut count = sc.paths.len();
        ui.add(
            egui::DragValue::new(&mut count)
                .range(0..=64)
                .suffix(" selected"),
        )
        .on_hover_text("How many files or folders are selected");
        resize_paths(&mut sc.paths, count);
    });
    row(ui, "Path", |ui, name| {
        // Typing fills a draft; the scenario (and so the preview) takes it once typing has
        // paused for the refresh delay, or the field loses focus.
        let mut first = match &p.path_draft {
            Some((draft, _)) => draft.clone(),
            None => sc.paths.first().cloned().unwrap_or_default(),
        };
        let width = ui.available_width().clamp(80.0, 360.0);
        let edit = ui
            .add(egui::TextEdit::singleline(&mut first).desired_width(width))
            .labelled_by(name);
        if edit.changed() {
            p.path_draft = Some((first, Instant::now()));
        }
        if let Some((draft, since)) = p.path_draft.take() {
            let quiet = since.elapsed();
            if edit.has_focus() && quiet < REFRESH_DELAY {
                p.path_draft = Some((draft, since));
                ui.ctx().request_repaint_after(REFRESH_DELAY - quiet);
            } else {
                set_first_path(sc, draft);
                // The build happens at the start of the next frame.
                ui.ctx().request_repaint();
            }
        }
        ui.checkbox(&mut sc.use_real_paths, "Check on disk")
            .on_hover_text("Answer path checks for the selection from the real disk");
    });
    row(ui, "Held", |ui, _| {
        ui.checkbox(&mut sc.keys.ctrl, "Ctrl");
        ui.checkbox(&mut sc.keys.alt, "Alt");
        ui.checkbox(&mut sc.keys.win, "Win");
        ui.checkbox(&mut sc.keys.lbutton, "Left button");
        ui.checkbox(&mut sc.keys.rbutton, "Right button");
    });
    row(ui, "Windows", |ui, name| {
        egui::ComboBox::from_id_salt("nss_scenario_windows")
            .selected_text(windows_name(sc.windows_build))
            .show_ui(ui, |ui| {
                // A saved scenario may carry another build: keep it selectable.
                let mut builds = vec![WINDOWS_10, WINDOWS_11];
                if !builds.contains(&sc.windows_build) {
                    builds.push(sc.windows_build);
                }
                for b in builds {
                    ui.selectable_value(&mut sc.windows_build, b, windows_name(b));
                }
            })
            .response
            .labelled_by(name);
        for (dark, name) in [(false, "Light theme"), (true, "Dark theme")] {
            ui.radio_value(&mut sc.dark, dark, name);
        }
    });
}

/// "Save scenario as…", or its name prompt.
fn save_as(
    p: &mut PreviewState,
    ui: &mut egui::Ui,
    root: Option<&std::path::Path>,
    error: &mut Option<String>,
) {
    let Some(name) = &mut p.save_name else {
        if ui
            .add_enabled(root.is_some(), egui::Button::new("Save scenario as…"))
            .clicked()
        {
            p.save_name = Some(p.scenario().name.clone());
        }
        return;
    };
    let name_label = ui.label("Name");
    let field = ui
        .add(egui::TextEdit::singleline(name).desired_width(140.0))
        .labelled_by(name_label.id);
    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    let save = ui.button("Save").clicked() || enter;
    let cancel = ui.button("Cancel").clicked();
    if save && let Some(root) = root {
        let name = name.clone();
        match p.save_as(root, &name) {
            Ok(()) => p.save_name = None,
            Err(e) => *error = Some(e),
        }
    } else if cancel {
        p.save_name = None;
    }
}

/// The backdrop's choice (named by `label`) and "Image…", with the note when the chosen image
/// isn't drawn.
fn backdrop_picker(
    ui: &mut egui::Ui,
    label: egui::Id,
    current: &Backdrop,
    note: Option<&str>,
) -> Option<Backdrop> {
    let mut picked = None;
    egui::ComboBox::from_id_salt("nss_backdrop")
        .selected_text(current.title())
        .show_ui(ui, |ui| {
            for b in Backdrop::FIXED {
                if ui.selectable_label(*current == b, b.title()).clicked() {
                    picked = Some(b);
                }
            }
            if let Backdrop::Image(_) = current {
                let _ = ui.selectable_label(true, current.title());
            }
        })
        .response
        .labelled_by(label)
        .on_hover_text("What the preview draws behind the menu");
    if ui
        .button("Image…")
        .on_hover_text("Draw an image file behind the menu")
        .clicked()
        && let Some(file) = rfd::FileDialog::new()
            .add_filter("Images", &["png", "jpg", "jpeg", "bmp"])
            .pick_file()
    {
        picked = Some(Backdrop::Image(file));
    }
    if let Some(note) = note {
        ui.colored_label(ui.visuals().warn_fg_color, note);
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::{resize_paths, windows_name};

    #[test]
    fn windows_control_names() {
        assert_eq!(windows_name(19045), "Windows 10");
        assert_eq!(windows_name(22631), "Windows 11");
        assert_eq!(windows_name(22000), "Build 22000");
    }

    #[test]
    fn extra_paths_are_named_after_the_first() {
        let mut paths = vec![r"C:\docs\report.txt".to_string()];
        resize_paths(&mut paths, 3);
        assert_eq!(
            paths,
            [
                r"C:\docs\report.txt",
                r"C:\docs\report (2).txt",
                r"C:\docs\report (3).txt"
            ]
        );
        resize_paths(&mut paths, 1);
        assert_eq!(paths, [r"C:\docs\report.txt"]);
    }
}
