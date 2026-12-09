//! The scenario bar above the preview: which simulated right-click the preview evaluates.
//! Edits change the current scenario in memory; "Save scenario as…" writes the list.

use std::time::Instant;

use eframe::egui::{self, UiBuilder};
use nss_eval::{BackOf, DriveKind, Scenario, Target};

use crate::app::App;
use crate::config::Backdrop;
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

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui) {
    let root = app.ws.as_ref().map(|ws| ws.root().to_path_buf());
    let backdrop = app.backdrop.choice().clone();
    let backdrop_note = app.backdrop.note().map(str::to_owned);
    let mut new_backdrop = None;
    let p = &mut app.preview;
    let mut error = None;
    ui.scope_builder(UiBuilder::new().accessibility_label("Scenario"), |ui| {
        ui.horizontal_wrapped(|ui| {
            let mut current = p.current;
            let label = ui.label("Scenarios");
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
            let label = ui.label("Target");
            egui::ComboBox::from_id_salt("nss_scenario_target")
                .selected_text(target_name(sc.target))
                .show_ui(ui, |ui| {
                    for (t, name) in TARGETS {
                        ui.selectable_value(&mut sc.target, t, name);
                    }
                    ui.selectable_value(&mut sc.target, Target::Start, "Start");
                })
                .response
                .labelled_by(label.id);

            let path_label = ui.label("Path");
            // Typing fills a draft; the scenario (and so the preview) takes it once typing has
            // paused for the refresh delay, or the field loses focus.
            let mut first = match &p.path_draft {
                Some((draft, _)) => draft.clone(),
                None => sc.paths.first().cloned().unwrap_or_default(),
            };
            let edit = ui
                .add(egui::TextEdit::singleline(&mut first).desired_width(220.0))
                .labelled_by(path_label.id);
            if edit.changed() {
                p.path_draft = Some((first, Instant::now()));
            }
            if let Some((draft, since)) = &p.path_draft {
                let quiet = since.elapsed();
                if edit.has_focus() && quiet < REFRESH_DELAY {
                    ui.ctx().request_repaint_after(REFRESH_DELAY - quiet);
                } else {
                    match sc.paths.first_mut() {
                        Some(slot) => *slot = draft.clone(),
                        None if !draft.is_empty() => sc.paths.push(draft.clone()),
                        None => {}
                    }
                    p.path_draft = None;
                    // The build happens at the start of the next frame.
                    ui.ctx().request_repaint();
                }
            }
            let count_label = ui.label("Count");
            let mut count = sc.paths.len();
            ui.add(egui::DragValue::new(&mut count).range(0..=64))
                .labelled_by(count_label.id);
            resize_paths(&mut sc.paths, count);

            ui.checkbox(&mut sc.keys.shift, "Shift");
            ui.checkbox(&mut sc.keys.ctrl, "Ctrl");
            ui.checkbox(&mut sc.keys.alt, "Alt");
            ui.checkbox(&mut sc.keys.win, "Win");
            ui.checkbox(&mut sc.keys.lbutton, "Left button");
            ui.checkbox(&mut sc.keys.rbutton, "Right button");
            let label = ui.label("Windows");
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
                .labelled_by(label.id);
            let mode = if sc.dark { "Dark" } else { "Light" };
            if ui
                .button(mode)
                .on_hover_text("Switch the simulated Windows theme")
                .clicked()
            {
                sc.dark = !sc.dark;
            }
            ui.checkbox(&mut sc.use_real_paths, "use real paths")
                .on_hover_text("Answer path checks for the selection from the real disk");
            p.edit_scenario(sc);

            match &mut p.save_name {
                None => {
                    if ui
                        .add_enabled(root.is_some(), egui::Button::new("Save scenario as…"))
                        .clicked()
                    {
                        p.save_name = Some(p.scenario().name.clone());
                    }
                }
                Some(name) => {
                    let name_label = ui.label("Name");
                    let field = ui
                        .add(egui::TextEdit::singleline(name).desired_width(140.0))
                        .labelled_by(name_label.id);
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let save = ui.button("Save").clicked() || enter;
                    let cancel = ui.button("Cancel").clicked();
                    if save && let Some(root) = &root {
                        let name = name.clone();
                        match p.save_as(root, &name) {
                            Ok(()) => p.save_name = None,
                            Err(e) => error = Some(e),
                        }
                    } else if cancel {
                        p.save_name = None;
                    }
                }
            }

            new_backdrop = backdrop_picker(ui, &backdrop, backdrop_note.as_deref());
        });
    });
    if let Some(e) = error {
        app.status_error = Some(e);
    }
    if let Some(b) = new_backdrop {
        app.set_backdrop(b);
    }
}

/// "Backdrop: Dark ▾" and "Image…", with the note when the chosen image isn't drawn.
fn backdrop_picker(ui: &mut egui::Ui, current: &Backdrop, note: Option<&str>) -> Option<Backdrop> {
    let mut picked = None;
    let label = ui.label("Backdrop");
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
        .labelled_by(label.id)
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
