//! Switch back: the link history of this install, newest first, each with the project it
//! pointed at and what restoring it would change. "Restore" opens the Apply dialog for it.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use eframe::egui;

use crate::app::App;
use crate::install::history::{self, LinkSet};
use crate::install::plan::is_timestamp;
use crate::install::state::shown;
use crate::install::{Action, build_restore_plan};
use crate::projects::same_folder;
use crate::ui::style::subheading;
use crate::ui::{apply, dialog};

/// The history as the dialog lists it.
pub(crate) struct SwitchBack {
    /// This install's sets, newest first, with each one's description; or why the history can't
    /// be read.
    rows: Result<Vec<(LinkSet, Summary)>, String>,
}

struct Summary {
    time: String,
    project: String,
    diff: String,
    /// Restoring it would change nothing.
    same: bool,
}

/// Whether Switch back can open: the install the helper applies to (see
/// `App::install_is_detected`) and a folder for the history.
pub(crate) fn can_open(app: &App) -> bool {
    app.install_is_detected() && app.data_dir.is_some() && app.dialogs.apply.is_none()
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
        Summary {
            time: time_text(&set.time),
            project: match project_of(&install.dir, set) {
                Some(dir) => format!("Links into {}", shown(&dir).display()),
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
    app.dialogs.switch_back = Some(SwitchBack { rows });
}

pub(crate) fn show(app: &mut App, ctx: &egui::Context) {
    let Some(d) = app.dialogs.switch_back.take() else {
        return;
    };
    let mut restore = None;
    let mut close = false;
    let modal = egui::Modal::new(egui::Id::unique("switch_back")).show(ctx, |ui| {
        dialog::fit(ui, 760.0);
        ui.heading("Switch back");
        dialog::scroll(ui, |ui| match &d.rows {
            Err(e) => {
                ui.colored_label(ui.visuals().error_fg_color, e);
                ui.label("The file is left as it is.");
            }
            Ok(rows) if rows.is_empty() => {
                ui.label("No earlier links are recorded for this install.");
            }
            Ok(rows) => {
                for (i, (set, s)) in rows.iter().enumerate() {
                    if i > 0 {
                        ui.separator();
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!s.same, egui::Button::new("Restore"))
                            .clicked()
                        {
                            restore = Some(set.clone());
                        }
                        ui.vertical(|ui| {
                            ui.label(subheading(&s.time));
                            ui.label(&s.project);
                            ui.weak(&s.diff);
                        });
                    });
                }
            }
        });
        dialog::footer(ui, |ui| {
            let button = ui.button("Close");
            dialog::focus_safe(ui, &button);
            close = button.clicked();
        });
    });
    if let Some(set) = restore {
        apply::open_restore(app, set);
        return;
    }
    if close || modal.should_close() {
        return;
    }
    app.dialogs.switch_back = Some(d);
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
