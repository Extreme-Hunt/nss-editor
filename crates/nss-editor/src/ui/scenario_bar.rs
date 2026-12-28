//! The simulated right-click that the menu is shown for: what can be right-clicked, and the bar
//! above the preview with what is switched often. The page of [`crate::ui::situation`] has the rest.
//!
//! Both change a copy of the current scenario: a saved one only changes by "Save as…" there.

use eframe::egui::{self, Button, Frame, Margin, RichText, UiBuilder, vec2};
use nss_eval::{BackOf, DriveKind, Scenario, Target, builtin_scenarios};

use crate::app::App;
use crate::app::busy::Ask;
use crate::config::Backdrop;
use crate::ui::direction::{in_box, shown};
use crate::ui::drop_down;
use crate::ui::inspector::finish_title;
use crate::ui::style::palette;
use crate::ui::top_bar::button_width;

/// Everything that can be right-clicked, the usual first.
pub(crate) const TARGETS: [(Target, &str); 20] = [
    (Target::File, "File"),
    (Target::Dir, "Folder"),
    (Target::Back(BackOf::Dir), "Folder background"),
    (Target::Drive(DriveKind::Fixed), "Drive (fixed)"),
    (Target::Drive(DriveKind::Usb), "Drive (USB)"),
    (Target::Back(BackOf::Desktop), "Desktop"),
    (Target::Taskbar, "Taskbar"),
    (Target::RecycleBin, "Recycle bin"),
    (Target::Start, "Start"),
    (Target::TitleBar, "Title bar"),
    (Target::Edit, "Text box"),
    (Target::Drive(DriveKind::Dvd), "Drive (DVD)"),
    (Target::Drive(DriveKind::Vhd), "Drive (virtual)"),
    (Target::Drive(DriveKind::Removable), "Drive (removable)"),
    (Target::Drive(DriveKind::Remote), "Drive (network)"),
    (Target::Back(BackOf::Drive), "Drive background"),
    (Target::Desktop, "Desktop icon area"),
    (Target::Computer, "This PC"),
    (Target::Namespace, "Special folder"),
    (Target::Back(BackOf::Namespace), "Special folder background"),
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

/// Where Windows' own folders are that have no path on a drive.
const RECYCLE_BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";
const THIS_PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";
const CONTROL_PANEL: &str = "::{21EC2020-3AEA-1069-A2DD-08002B30309D}";

pub(crate) fn target_name(t: Target) -> &'static str {
    let known = TARGETS.iter().find(|(x, _)| *x == t);
    known.map_or("", |(_, n)| n)
}

/// What a changed scenario for `t` is called.
fn scenario_name(t: Target) -> &'static str {
    let place = PLACES.iter().find(|(x, _)| *x == t);
    place.map_or_else(|| target_name(t), |(_, n)| n)
}

/// What is right-clicked there, unless told otherwise.
fn example_paths(target: Target) -> Vec<String> {
    let mut builtin = builtin_scenarios().into_iter();
    if let Some(s) = builtin.find(|s| s.target == target) {
        return s.paths;
    }
    let path = match target {
        Target::Drive(_) | Target::Back(BackOf::Drive) => DRIVE,
        Target::Desktop => return example_paths(Target::Back(BackOf::Desktop)),
        Target::RecycleBin => RECYCLE_BIN,
        Target::Computer => THIS_PC,
        Target::Namespace | Target::Back(BackOf::Namespace) => CONTROL_PANEL,
        _ => return Vec::new(),
    };
    vec![path.to_string()]
}

/// Whether nothing is behind the right-click that has a path.
pub(crate) fn has_no_path(target: Target) -> bool {
    matches!(
        target,
        Target::Taskbar | Target::Start | Target::TitleBar | Target::Edit
    )
}

/// Whether the right-click is on no thing that could be selected, but on what is around them.
pub(crate) fn selects_nothing(target: Target) -> bool {
    has_no_path(target) || matches!(target, Target::Desktop | Target::Back(_))
}

/// `count` selected paths: the first as typed, the rest of the same kind and named after it.
pub(crate) fn resize_paths(paths: &mut Vec<String>, count: usize, target: Target) {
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

/// Selects `count` things in `sc`. The paths that go are kept in `cut`, to be back when there is
/// room for them again. Whether some had to be made up.
pub(crate) fn resize(cut: &mut Vec<Option<String>>, sc: &mut Scenario, count: usize) -> bool {
    if count < sc.paths.len() {
        let mut made_up = sc.paths[..count].to_vec();
        resize_paths(&mut made_up, sc.paths.len(), sc.target);
        let gone = sc.paths.drain(count..).zip(&made_up[count..]);
        // A made-up one is named after the first, which can be another by then.
        let gone: Vec<_> = gone.map(|(p, made)| (p != *made).then_some(p)).collect();
        cut.splice(0..0, gone);
        return false;
    }
    let mut made_up = false;
    for n in sc.paths.len() + 1..=count {
        let back = (!cut.is_empty()).then(|| cut.remove(0)).flatten();
        made_up |= back.is_none();
        match back {
            Some(path) => sc.paths.push(path),
            None => resize_paths(&mut sc.paths, n, sc.target),
        }
    }
    made_up
}

/// The upper case letter of a path that is a whole drive.
fn drive_letter(path: &str) -> Option<u8> {
    let (letter, rest) = path.as_bytes().split_first()?;
    let is_drive = letter.is_ascii_alphabetic() && matches!(rest, b":" | b":\\" | b":/");
    is_drive.then(|| letter.to_ascii_uppercase())
}

/// Why several things can't be selected there.
pub(crate) fn no_several(target: Target) -> Option<&'static str> {
    match target {
        Target::File | Target::Dir | Target::Drive(_) => None,
        Target::Back(BackOf::Desktop) | Target::Desktop => {
            Some("Nothing is selected when the desktop is right-clicked")
        }
        Target::Taskbar => Some("Nothing is selected when the taskbar is right-clicked"),
        _ => Some("Only for files, folders and drives"),
    }
}

/// `sc` for a right-click on the example of `target`; everything that isn't about what is
/// right-clicked stays.
fn for_place(sc: &Scenario, target: Target) -> Scenario {
    let mut paths = example_paths(target);
    if no_several(sc.target).is_none() && no_several(target).is_none() {
        let count = sc.paths.len().max(1);
        resize_paths(&mut paths, count, target);
    }
    Scenario {
        name: scenario_name(target).into(),
        target,
        paths,
        // The example is made up.
        use_real_paths: false,
        ..sc.clone()
    }
}

/// The builds the "Windows" control offers: 22H2 and 23H2.
pub(crate) const WINDOWS_10: u32 = 19045;
pub(crate) const WINDOWS_11: u32 = 22631;

pub(crate) fn windows_name(build: u32) -> String {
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
        ui.scope_builder(
            UiBuilder::new().accessibility_label("Situation bar"),
            |ui| {
                ui.horizontal_wrapped(|ui| groups(app, ui));
            },
        );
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
pub(crate) enum Press {
    Place(Target),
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
                press = Some(Press::Place(place.0));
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

/// Does what was pressed, to a copy of the current scenario.
pub(crate) fn change(app: &mut App, press: Press) {
    // It is for an entry that the next menu may not have.
    finish_title(app);
    let p = &mut app.preview;
    match press {
        Press::Place(target) => {
            // What is being typed or was cut off was for what was right-clicked before.
            p.path_draft = None;
            p.cut.clear();
            p.edit_scenario(for_place(p.scenario(), target));
        }
        Press::Several(several) => {
            p.finish_path();
            let mut sc = p.scenario().clone();
            let count = if several { 2.max(1 + p.cut.len()) } else { 1 };
            // A made-up one is not on the disk.
            sc.use_real_paths &= !resize(&mut p.cut, &mut sc, count);
            p.switch_several(sc);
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

/// [`backdrop_picker`] for the app's backdrop, and why the chosen one isn't there.
pub(crate) fn backdrop_setting(app: &mut App, ui: &mut egui::Ui, label: egui::Id) {
    let current = app.backdrop.choice().clone();
    let width = ui.available_width();
    let picked = ui
        .horizontal(|ui| backdrop_picker(ui, label, &current, width))
        .inner;
    match picked {
        Some(Picked::This(picked)) => app.set_backdrop(picked),
        Some(Picked::Image) => app.ask(Ask::Backdrop),
        None => {}
    }
    if let Some(why) = app.backdrop.note().filter(|n| !n.is_empty()) {
        ui.label(shown(
            ui,
            RichText::new(why).color(ui.visuals().warn_fg_color),
        ));
    }
}

enum Picked {
    This(Backdrop),
    /// An image file, still to be chosen.
    Image,
}

/// The backdrop's choice (named by `label`) and "Image…". `width`: that of both together.
fn backdrop_picker(
    ui: &mut egui::Ui,
    label: egui::Id,
    current: &Backdrop,
    width: f32,
) -> Option<Picked> {
    const IMAGE: &str = "Image…";
    let mut picked = None;
    let taken = button_width(ui, IMAGE) + ui.spacing().item_spacing.x;
    let width = width - taken;
    let combo = egui::ComboBox::from_id_salt("nss_backdrop")
        .width(width)
        .truncate()
        .selected_text(in_box(ui, current.title(), width));
    drop_down(ui, combo, |ui| {
        for b in Backdrop::FIXED {
            if ui
                .selectable_label(*current == b, shown(ui, b.title()))
                .clicked()
            {
                picked = Some(Picked::This(b));
            }
        }
        if let Backdrop::Image(_) = current {
            let _ = ui.selectable_label(true, shown(ui, current.title()));
        }
    })
    .labelled_by(label)
    .on_hover_text("What the preview draws behind the menu");
    if ui
        .button(IMAGE)
        .on_hover_text("Draw an image file behind the menu")
        .clicked()
    {
        picked = Some(Picked::Image);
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
