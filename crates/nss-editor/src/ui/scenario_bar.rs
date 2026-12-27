//! The simulated right-click that the menu is shown for. The bar above the preview has what is
//! switched often, the unfolded settings the rest, one topic per row.
//!
//! Both change a copy of the current scenario: a saved one only changes by "Save scenario as…".

use std::time::Instant;

use eframe::egui::{self, Button, Frame, Margin, ScrollArea, UiBuilder, vec2};
use nss_eval::{BackOf, DriveKind, Scenario, Target, builtin_scenarios};

use crate::app::App;
use crate::config::Backdrop;
use crate::preview_state::{PreviewState, set_first_path};
use crate::ui::inspector::finish_title;
use crate::ui::style::palette;
use crate::ui::top_bar::button_width;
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

/// The places of the bar.
const PLACES: [(Target, &str); 5] = [
    (Target::File, "File"),
    (Target::Dir, "Folder"),
    (Target::Drive(DriveKind::Fixed), "Drive"),
    (Target::Back(BackOf::Desktop), "Desktop"),
    (Target::Taskbar, "Taskbar"),
];

/// Not C:, as nothing else on a made-up selection's drive exists for the menu's conditions.
const DRIVE: &str = r"D:\";

fn target_name(t: Target) -> &'static str {
    TARGETS
        .iter()
        .find(|(x, _)| *x == t)
        .map_or("Start", |(_, n)| n)
}

/// What a changed scenario for `t` is called.
fn scenario_name(t: Target) -> &'static str {
    let place = PLACES.iter().find(|(x, _)| *x == t);
    place.map_or_else(|| target_name(t), |(_, n)| n)
}

/// `count` selected paths: the first as typed, the rest of the same kind and named after it.
fn resize_paths(paths: &mut Vec<String>, count: usize, target: Target) {
    if count <= paths.len() {
        paths.truncate(count);
        return;
    }
    let first = paths.first().cloned().unwrap_or_default();
    if matches!(target, Target::Drive(_))
        && let Some(letter) = drive_letter(&first)
    {
        for n in paths.len()..count {
            let next = (letter - b'A' + (n % 26) as u8) % 26 + b'A';
            paths.push(format!(r"{}:\", char::from(next)));
        }
        return;
    }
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

/// The upper case letter of a path that is a whole drive.
fn drive_letter(path: &str) -> Option<u8> {
    let (letter, rest) = path.as_bytes().split_first()?;
    let is_drive = letter.is_ascii_alphabetic() && matches!(rest, b":" | b":\\" | b":/");
    is_drive.then(|| letter.to_ascii_uppercase())
}

/// Why several things can't be selected there.
fn no_several(target: Target) -> Option<&'static str> {
    match target {
        Target::File | Target::Dir | Target::Drive(_) => None,
        Target::Back(BackOf::Desktop) | Target::Desktop => {
            Some("Nothing is selected when the desktop is right-clicked")
        }
        Target::Taskbar => Some("Nothing is selected when the taskbar is right-clicked"),
        _ => Some("Only for files, folders and drives"),
    }
}

/// `sc` with one thing selected, or with a made-up second one.
fn with_several(sc: &Scenario, several: bool) -> Scenario {
    let mut sc = sc.clone();
    resize_paths(&mut sc.paths, if several { 2 } else { 1 }, sc.target);
    // The second one is not on the disk.
    sc.use_real_paths &= !several;
    sc
}

/// `sc` for a right-click on the example of `place`; everything that isn't about what is
/// right-clicked stays.
fn for_place(sc: &Scenario, (target, name): (Target, &str)) -> Scenario {
    let example = builtin_scenarios().into_iter().find(|s| s.target == target);
    let mut paths = example.map_or_else(|| vec![DRIVE.to_string()], |s| s.paths);
    if no_several(sc.target).is_none() && no_several(target).is_none() {
        let count = sc.paths.len().max(1);
        resize_paths(&mut paths, count, target);
    }
    Scenario {
        name: name.into(),
        target,
        paths,
        // The example is made up.
        use_real_paths: false,
        ..sc.clone()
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

/// Between two groups of the bar's buttons.
const GROUP_GAP: f32 = 18.0;
/// In a lower window the bar's rows are tighter, for the menu to keep its room.
const LOW_WINDOW: f32 = 560.0;
/// How high its buttons are then.
const LOW_BUTTON: f32 = 32.0;
/// What the unfolded settings leave for the menu, and what they get at least.
const MIN_MENU_HEIGHT: f32 = 120.0;
const MIN_DETAILS_HEIGHT: f32 = 50.0;
/// The width of the row names in the unfolded settings.
const NAME_WIDTH: f32 = 64.0;

/// The bar: where the right-click is, how many are selected, whether Shift is held, and what is
/// behind the menu.
pub(crate) fn quick(app: &mut App, ui: &mut egui::Ui) {
    let look = palette(ui.visuals());
    let low = is_low(ui);
    let frame = Frame::new()
        .fill(look.panel)
        .inner_margin(Margin::symmetric(12, if low { 4 } else { 6 }));
    let bar = frame.show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.spacing_mut().item_spacing = vec2(2.0, if low { 2.0 } else { 6.0 });
        if low {
            ui.spacing_mut().interact_size.y = LOW_BUTTON;
            ui.spacing_mut().button_padding.y = 4.0;
        }
        ui.scope_builder(UiBuilder::new().accessibility_label("Scenario bar"), |ui| {
            ui.horizontal_wrapped(|ui| groups(app, ui));
        });
    });
    let edge = bar.response.rect;
    let line = egui::Stroke::new(1.0, look.hairline);
    ui.painter()
        .hline(edge.x_range(), edge.bottom() - 0.5, line);
}

/// Whether the window is so low that what is above the menu takes less room.
pub(crate) fn is_low(ui: &egui::Ui) -> bool {
    ui.ctx().content_rect().height() < LOW_WINDOW
}

/// What was pressed that changes the right-click.
enum Press {
    Place((Target, &'static str)),
    /// To several, or back to one.
    Several(bool),
    Shift,
}

fn groups(app: &mut App, ui: &mut egui::Ui) {
    let now = app.preview.scenario();
    let (target, count, shift) = (now.target, now.paths.len(), now.keys.shift);
    let mut press = None;
    group(ui, true, &PLACES.map(|(_, name)| name), |ui| {
        for place in PLACES {
            let pressed = target == place.0;
            if toggle(ui, pressed, place.1, place.1, None).clicked() && !pressed {
                press = Some(Press::Place(place));
            }
        }
    });
    group(ui, false, &["Several selected", "Shift held"], |ui| {
        let (name, why) = ("Several selected", no_several(target));
        let several = why.is_none() && count > 1;
        if toggle(ui, several, name, name, why).clicked() {
            press = Some(Press::Several(!several));
        }
        let name = "Shift held";
        if toggle(ui, shift, name, name, None).clicked() {
            press = Some(Press::Shift);
        }
    });
    let backdrops = [Backdrop::Wallpaper, Backdrop::Dark, Backdrop::Light];
    let names = backdrops.each_ref().map(Backdrop::title);
    group(ui, false, &names.each_ref().map(String::as_str), |ui| {
        for (backdrop, name) in backdrops.into_iter().zip(&names) {
            let pressed = *app.backdrop.choice() == backdrop;
            let label = format!("{name} backdrop");
            // Wallpaper again looks up which one it is now.
            if toggle(ui, pressed, name, &label, None).clicked() {
                app.set_backdrop(backdrop);
            }
        }
    });
    if let Some(press) = press {
        change(app, press);
        // The build happens at the start of the next frame.
        ui.ctx().request_repaint();
    }
}

fn change(app: &mut App, press: Press) {
    // It is for an entry that the next menu may not have.
    finish_title(app);
    let p = &mut app.preview;
    match press {
        Press::Place(place) => {
            // A path that is being typed was for what was right-clicked before.
            p.path_draft = None;
            p.edit_scenario(for_place(p.scenario(), place));
        }
        Press::Several(several) => {
            p.finish_path();
            p.switch_several(with_several(p.scenario(), several));
        }
        Press::Shift => {
            p.finish_path();
            let mut sc = p.scenario().clone();
            sc.keys.shift = !sc.keys.shift;
            p.edit_scenario(sc);
        }
    }
}

/// Buttons that stay on one row where there is room for all of them.
fn group(ui: &mut egui::Ui, first: bool, names: &[&str], buttons: impl FnOnce(&mut egui::Ui)) {
    if !first {
        let gap = ui.spacing().item_spacing.x;
        let width: f32 = names.iter().map(|n| button_width(ui, *n) + gap).sum();
        if ui.available_size_before_wrap().x < GROUP_GAP + width {
            ui.end_row();
        } else {
            ui.add_space(GROUP_GAP);
        }
    }
    buttons(ui);
}

/// A button that is `pressed` or not; off while there is a reason (`why_not`).
fn toggle(
    ui: &mut egui::Ui,
    pressed: bool,
    text: &str,
    name: &str,
    why_not: Option<&str>,
) -> egui::Response {
    let button = ui.add_enabled(why_not.is_none(), Button::selectable(pressed, text));
    ui.ctx().accesskit_node_builder(button.id, |n| {
        n.set_label(name);
        if let Some(why) = why_not {
            n.set_description(why);
        }
    });
    button.on_disabled_hover_text(why_not.unwrap_or_default())
}

/// Opens or closes the settings the bar has no button for.
pub(crate) fn unfold(app: &mut App, open: bool) {
    let p = &mut app.preview;
    p.scenario_open = open;
    if !open {
        p.finish_path();
    }
}

/// The settings the bar has no button for, while they are unfolded.
pub(crate) fn settings(app: &mut App, ui: &mut egui::Ui) {
    if !app.preview.scenario_open {
        return;
    }
    let root = app.ws.as_ref().map(|ws| ws.root().to_path_buf());
    let backdrop = app.backdrop.choice().clone();
    let mut new_backdrop = None;
    let mut error = None;
    let mut done = false;
    let p = &mut app.preview;
    let before = p.scenario().clone();
    let label = UiBuilder::new().accessibility_label("Scenario settings");
    ui.scope_builder(label, |ui| {
        // It scrolls where it would leave the menu no room.
        ScrollArea::vertical()
            .id_salt("nss_scenario_details")
            .max_height((ui.available_height() - MIN_MENU_HEIGHT).max(MIN_DETAILS_HEIGHT))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let mut sc = before.clone();
                details(p, ui, &mut sc);
                if sc.target != before.target {
                    sc.name = scenario_name(sc.target).into();
                }
                p.edit_scenario(sc);
                row(ui, "Backdrop", |ui, name| {
                    new_backdrop = backdrop_picker(ui, name, &backdrop, None);
                });
                ui.horizontal_wrapped(|ui| {
                    save_as(p, ui, root.as_deref(), &mut error);
                    done = p.save_name.is_none() && ui.button("Done").clicked();
                });
            });
    });
    if error.is_some() {
        app.status_error = error;
    }
    if let Some(b) = new_backdrop {
        app.set_backdrop(b);
    }
    if done {
        unfold(app, false);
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

/// Every setting of the scenario that has no button in the bar.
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
        resize_paths(&mut sc.paths, count, sc.target);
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

/// The backdrop's choice (named by `label`) and "Image…". `width`: that of both together.
pub(crate) fn backdrop_picker(
    ui: &mut egui::Ui,
    label: egui::Id,
    current: &Backdrop,
    width: Option<f32>,
) -> Option<Backdrop> {
    const IMAGE: &str = "Image…";
    let mut picked = None;
    let taken = button_width(ui, IMAGE) + ui.spacing().item_spacing.x;
    let width = width.map_or(ui.spacing().combo_width, |w| w - taken);
    egui::ComboBox::from_id_salt("nss_backdrop")
        .width(width)
        .truncate()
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
        .button(IMAGE)
        .on_hover_text("Draw an image file behind the menu")
        .clicked()
        && let Some(file) = rfd::FileDialog::new()
            .add_filter("Images", &["png", "jpg", "jpeg", "bmp"])
            .pick_file()
    {
        picked = Some(Backdrop::Image(file));
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::{DriveKind, Target, resize_paths, windows_name};

    #[test]
    fn windows_control_names() {
        assert_eq!(windows_name(19045), "Windows 10");
        assert_eq!(windows_name(22631), "Windows 11");
        assert_eq!(windows_name(22000), "Build 22000");
    }

    #[test]
    fn extra_paths_are_named_after_the_first() {
        let mut paths = vec![r"C:\docs\report.txt".to_string()];
        resize_paths(&mut paths, 3, Target::File);
        assert_eq!(
            paths,
            [
                r"C:\docs\report.txt",
                r"C:\docs\report (2).txt",
                r"C:\docs\report (3).txt"
            ]
        );
        resize_paths(&mut paths, 1, Target::File);
        assert_eq!(paths, [r"C:\docs\report.txt"]);
        let mut drives = vec![r"y:\".to_string()];
        resize_paths(&mut drives, 3, Target::Drive(DriveKind::Usb));
        assert_eq!(drives, [r"y:\", r"Z:\", r"A:\"]);
    }
}
