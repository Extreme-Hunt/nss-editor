//! Switch back: the link history of this install, newest first, each with the project it
//! pointed at and how it differs from the links now. "Restore" opens the Apply dialog for it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use eframe::egui;

use crate::app::App;
use crate::install::history::{self, LinkSet};
use crate::install::{EntryState, entry_state, is_protected};
use crate::projects::same_folder;
use crate::ui::apply;

/// The history as the dialog lists it.
pub(crate) struct SwitchBack {
    /// This install's sets, newest first, with each one's description.
    rows: Vec<(LinkSet, Summary)>,
}

struct Summary {
    time: String,
    project: String,
    diff: String,
}

/// Whether Switch back can open: the install the helper applies to (see
/// `App::install_is_detected`) and a folder for the history.
pub(crate) fn can_open(app: &App) -> bool {
    app.install_is_detected() && app.data_dir.is_some() && app.dialogs.apply.is_none()
}

/// Opens the list, reading the history and the install's links now.
pub(crate) fn open(app: &mut App) {
    if !can_open(app) {
        return;
    }
    let (Some(install), Some(data_dir)) = (app.install.as_ref(), app.data_dir.as_ref()) else {
        return;
    };
    let now = links_now(&install.dir);
    let rows = history::load(data_dir)
        .into_iter()
        .rev()
        .filter(|set| same_folder(&set.install_dir, &install.dir))
        .map(|set| {
            let summary = Summary {
                time: time_text(&set.time),
                project: match project_of(&install.dir, &set) {
                    Some(dir) => format!("Links into {}", shown(&dir).display()),
                    None => "No links".into(),
                },
                diff: diff_text(&install.dir, &set, &now),
            };
            (set, summary)
        })
        .collect();
    app.dialogs.switch_back = Some(SwitchBack { rows });
}

pub(crate) fn show(app: &mut App, ctx: &egui::Context) {
    let Some(d) = app.dialogs.switch_back.take() else {
        return;
    };
    let mut restore = None;
    let mut close = false;
    let modal = egui::Modal::new(egui::Id::unique("switch_back")).show(ctx, |ui| {
        ui.set_max_width(760.0);
        ui.heading("Switch back");
        if d.rows.is_empty() {
            ui.label("No earlier links are recorded for this install.");
        }
        egui::ScrollArea::vertical()
            .id_salt("switch_back_list")
            .max_height(420.0)
            .show(ui, |ui| {
                for (i, (_, s)) in d.rows.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.button("Restore").clicked() {
                            restore = Some(i);
                        }
                        ui.vertical(|ui| {
                            ui.strong(&s.time);
                            ui.label(&s.project);
                            ui.weak(&s.diff);
                        });
                    });
                    ui.separator();
                }
            });
        if ui.button("Close").clicked() {
            close = true;
        }
    });
    if let Some(i) = restore {
        let set = d.rows[i].0.clone();
        apply::open_restore(app, set);
        return;
    }
    if close || modal.should_close() {
        return;
    }
    app.dialogs.switch_back = Some(d);
}

/// `20261209-143005` as `2026-12-09 14:30:05 UTC`; anything else as it is.
pub(crate) fn time_text(stamp: &str) -> String {
    let b = stamp.as_bytes();
    if b.len() != 15
        || b[8] != b'-'
        || !stamp
            .chars()
            .enumerate()
            .all(|(i, c)| i == 8 || c.is_ascii_digit())
    {
        return stamp.to_string();
    }
    format!(
        "{}-{}-{} {}:{}:{} UTC",
        &stamp[0..4],
        &stamp[4..6],
        &stamp[6..8],
        &stamp[9..11],
        &stamp[11..13],
        &stamp[13..15]
    )
}

/// `path` without the `\\?\` prefix `read_link` gives, for showing (`\\?\UNC\` stays).
pub(crate) fn shown(path: &Path) -> &Path {
    let s = path.as_os_str().to_str().unwrap_or("");
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => Path::new(rest),
        _ => path,
    }
}

/// The install's links now, by lower-cased name: (name, target).
fn links_now(inst: &Path) -> BTreeMap<String, PathBuf> {
    std::fs::read_dir(inst)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            match entry_state(&e.path()) {
                EntryState::Link { target, .. } if !is_protected(&name) => {
                    Some((name.to_lowercase(), inst.join(target)))
                }
                _ => None,
            }
        })
        .collect()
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

/// "Same links as now", or the entries whose link differs.
fn diff_text(inst: &Path, set: &LinkSet, now: &BTreeMap<String, PathBuf>) -> String {
    let then: BTreeMap<String, Option<PathBuf>> = set
        .links
        .iter()
        .map(|(n, t)| (n.to_lowercase(), t.as_ref().map(|t| inst.join(t))))
        .collect();
    let key = |p: &Path| shown(p).to_string_lossy().to_lowercase();
    let mut names: Vec<&str> = then.keys().chain(now.keys()).map(String::as_str).collect();
    names.sort_unstable();
    names.dedup();
    let differ: Vec<&str> = names
        .into_iter()
        .filter(|n| {
            let a = then.get(*n).cloned().flatten();
            let b = now.get(*n).cloned();
            a.as_deref().map(key) != b.as_deref().map(key)
        })
        .collect();
    if differ.is_empty() {
        "Same links as now".into()
    } else {
        format!("Differs from now: {}", differ.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_as_utc() {
        assert_eq!(time_text("20261209-143005"), "2026-12-09 14:30:05 UTC");
        assert_eq!(time_text("garbage"), "garbage");
    }

    #[cfg(windows)]
    #[test]
    fn verbatim_prefixes_are_not_shown() {
        assert_eq!(shown(Path::new(r"\\?\C:\p")), Path::new(r"C:\p"));
        assert_eq!(shown(Path::new(r"C:\p")), Path::new(r"C:\p"));
        assert_eq!(
            shown(Path::new(r"\\?\UNC\srv\share")),
            Path::new(r"\\?\UNC\srv\share")
        );
    }
}
