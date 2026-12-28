//! Switch back: the link history of this install, newest first, each with the project it
//! pointed at and what restoring it would change. "Restore" opens the page of Apply for the chosen
//! one.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui;

use crate::app::App;
use crate::install::history::{self, LinkSet};
use crate::install::plan::is_timestamp;
use crate::install::state;
use crate::install::{Action, build_restore_plan};
use crate::projects::same_folder;
use crate::ui::direction::shown;
use crate::ui::over::{self, INSET, Item, Over, TALL_ROW, main_button};
use crate::ui::top_bar::flat;
use crate::ui::{apply, dialog, file_name, page_error, reload};

/// The history as the dialog lists it.
pub(crate) struct SwitchBack {
    /// This install's sets, newest first, with each one's description; or why the history can't
    /// be read.
    rows: Result<Vec<(LinkSet, Summary)>, String>,
    chosen: usize,
}

struct Summary {
    time: String,
    project: String,
    /// The project's folder without the way to it, and the difference.
    short: String,
    diff: String,
    /// Restoring it would change nothing.
    same: bool,
}

/// Whether Switch back can open: the install the helper applies to (see
/// `App::install_is_detected`) and a folder for the history.
pub(crate) fn can_open(app: &App) -> bool {
    app.install_is_detected() && app.data_dir.is_some() && !app.is_applying()
}

/// Opens the list, reading the history and the install's entries now.
pub(crate) fn open(app: &mut App) {
    if !can_open(app) {
        return;
    }
    let (Some(install), Some(data_dir)) = (app.install.as_ref(), app.data_dir.as_ref()) else {
        return;
    };
    let summary = |set: &LinkSet| {
        let plan = build_restore_plan(install, set, SystemTime::now(), data_dir);
        let diff = match &plan {
            Ok(plan) if !plan.changes_anything() => "Same as now".into(),
            Ok(plan) => {
                let differ: Vec<&str> = plan
                    .steps
                    .iter()
                    .filter(|s| s.action != Action::Keep)
                    .map(|s| s.name.as_str())
                    .collect();
                format!("Differs from now: {}", differ.join(", "))
            }
            Err(e) => format!("Can't be restored: {e}"),
        };
        let project = project_of(&install.dir, set).map(|dir| state::shown(&dir).to_path_buf());
        Summary {
            short: match &project {
                Some(dir) => format!("{} · {diff}", file_name(dir)),
                None => format!("No links · {diff}"),
            },
            time: time_text(&set.time),
            project: match project {
                Some(dir) => format!("Links into {}", dir.display()),
                None => "No links".into(),
            },
            diff,
            same: plan.is_ok_and(|p| !p.changes_anything()),
        }
    };
    let rows = match history::load(data_dir) {
        Ok(sets) => Ok(sets
            .into_iter()
            .rev()
            .filter(|set| same_folder(&set.install_dir, &install.dir))
            .map(|set| {
                let summary = summary(&set);
                (set, summary)
            })
            .collect()),
        Err(e) => Err(format!(
            "The link history {} can't be read: {e}",
            history::path(data_dir).display()
        )),
    };
    app.dialogs.switch_back = Some(SwitchBack { rows, chosen: 0 });
}

enum Choice {
    Restore(Box<LinkSet>),
    Close,
}

/// The list, and all of the chosen one; whether Enter or a double click asks for that.
fn earlier(d: &mut SwitchBack, ui: &mut egui::Ui) -> bool {
    let rows = match &d.rows {
        Err(e) => {
            page_error(ui, "switch_back_error", e);
            ui.label("The file is left as it is.");
            return false;
        }
        Ok(rows) if rows.is_empty() => {
            ui.label("No earlier links are recorded for this install.");
            return false;
        }
        Ok(rows) => rows,
    };
    let items: Vec<Item> = rows
        .iter()
        .map(|(_, s)| Item {
            title: &s.time,
            name: s.time.clone(),
            description: format!("{} · {}", s.project, s.diff),
            about: Some(&s.short),
            ..Item::default()
        })
        .collect();
    // What it leaves for the chosen one below it, and for the heading and the buttons.
    let most = (ui.ctx().content_rect().height() - 280.0).max(2.0 * TALL_ROW);
    let height = (rows.len() as f32 * TALL_ROW + 3.0 * INSET).min(most);
    let size = egui::vec2(ui.available_width(), height);
    let (_, place) = ui.allocate_space(size);
    let field = egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(4.0)
        .paint(place.shrink(1.0));
    ui.painter().add(field);
    let mut place =
        ui.new_child(egui::UiBuilder::new().max_rect(place.shrink2(egui::vec2(0.0, INSET))));
    let did = over::list(&mut place, "Earlier links", &items, Some(d.chosen), false);
    d.chosen = did.chosen.unwrap_or(d.chosen);
    if let Some((_, s)) = rows.get(d.chosen) {
        ui.label(shown(ui, &s.project));
        ui.label(shown(ui, egui::RichText::new(&s.diff).weak()));
    }
    did.enter
}

fn buttons(d: &SwitchBack, entered: bool, ui: &mut egui::Ui) -> Option<Choice> {
    let chosen = d.rows.as_ref().ok().and_then(|rows| rows.get(d.chosen));
    let restore = chosen.and_then(|(set, s)| {
        let why_not = s.same.then_some("The install is already as it was then");
        let button = main_button(ui, "Restore", why_not);
        (button.clicked() || (entered && !s.same)).then(|| set.clone())
    });
    let close = ui.add(flat("Close"));
    dialog::focus_safe(ui, &close);
    match restore {
        Some(set) => Some(Choice::Restore(Box::new(set))),
        None => close.clicked().then_some(Choice::Close),
    }
}

pub(crate) fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.dialogs.switch_back.take() else {
        return;
    };
    let (choice, dismissed) = dialog::show(ctx, "switch_back", "Switch back", 560.0, |ui| {
        let entered = dialog::scroll(ui, |ui| earlier(&mut d, ui));
        dialog::footer(ui, |ui| buttons(&d, entered, ui))
    });
    match choice {
        Some(Choice::Restore(set)) => apply::open_restore(app, *set),
        None if !dismissed => app.dialogs.switch_back = Some(d),
        // A page of Apply under it asks when it is left.
        _ if matches!(app.over, Some(Over::Apply(_))) => {}
        _ => reload::open_if_owed(app),
    }
}

/// A history time, `20261209-143005` in UTC, as local time: `2026-12-09 15:30:05`; anything
/// else as it is.
pub(crate) fn time_text(stamp: &str) -> String {
    if !is_timestamp(stamp) {
        return stamp.to_string();
    }
    let n = |r: std::ops::Range<usize>| stamp[r].parse::<u16>().unwrap_or(0);
    let utc = [n(0..4), n(4..6), n(6..8), n(9..11), n(11..13), n(13..15)];
    match to_local(utc) {
        Some([y, mo, d, h, mi, s]) => format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}"),
        None => {
            let [y, mo, d, h, mi, s] = utc;
            format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02} UTC")
        }
    }
}

/// Year, month, day, hour, minute and second in UTC, in the machine's time zone, with the
/// daylight saving time of that date.
#[cfg(windows)]
fn to_local([y, mo, d, h, mi, s]: [u16; 6]) -> Option<[u16; 6]> {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    // Declared here: windows-sys has it behind a feature nothing else needs.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SystemTimeToTzSpecificLocalTime(
            zone: *const std::ffi::c_void,
            utc: *const SYSTEMTIME,
            local: *mut SYSTEMTIME,
        ) -> i32;
    }
    // SAFETY: SYSTEMTIME is plain data.
    let (mut utc, mut local): (SYSTEMTIME, SYSTEMTIME) = unsafe { std::mem::zeroed() };
    (utc.wYear, utc.wMonth, utc.wDay) = (y, mo, d);
    (utc.wHour, utc.wMinute, utc.wSecond) = (h, mi, s);
    // SAFETY: both outlive the call; a null zone means the machine's.
    let ok = unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) } != 0;
    ok.then_some([
        local.wYear,
        local.wMonth,
        local.wDay,
        local.wHour,
        local.wMinute,
        local.wSecond,
    ])
}

#[cfg(not(windows))]
fn to_local(_: [u16; 6]) -> Option<[u16; 6]> {
    None
}

/// The project a set pointed at: the folder of its `shell.nss` target, else of its first link.
fn project_of(inst: &Path, set: &LinkSet) -> Option<PathBuf> {
    let shell = set
        .links
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case("shell.nss"))
        .and_then(|(_, t)| t.as_ref());
    let target = shell.or_else(|| set.links.values().flatten().next())?;
    inst.join(target).parent().map(Path::to_path_buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_as_local() {
        assert_eq!(time_text("garbage"), "garbage");
        // No date is out of range for a stamp nobody made.
        assert_eq!(time_text("20269999-999999"), "2026-99-99 99:99:99 UTC");
        let shown = time_text("20261209-143005");
        // The zone is the machine's: whole minutes from UTC, so the seconds stay.
        assert!(
            shown.starts_with("2026-12-") && shown.ends_with(":05"),
            "{shown}"
        );
        #[cfg(windows)]
        assert!(!shown.ends_with("UTC"));
    }
}
