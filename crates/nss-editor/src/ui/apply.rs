//! The Apply dialog: what Apply will do to each install entry, the project's diagnostics and
//! the warnings that matter, then "Apply (administrator)". Apply records the install's links
//! in the history, writes the plan, and runs it through the app's elevator on a background
//! thread; the dialog polls for the result each frame.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, SystemTime};

use eframe::egui;
use nss_model::diagnostics::Severity;

use crate::app::App;
use crate::install::history::{self, LinkSet};
use crate::install::{
    Elevation, EntryState, Expect, FoundBy, Install, build_plan, entry_state, is_linkable,
    managed_names, timestamp, write_plan,
};

/// One install entry: its state now, and whether the project has an entry of that name.
struct Row {
    name: String,
    current: EntryState,
    in_project: bool,
}

impl Row {
    /// An install link the project lacks: the user may remove it.
    fn removable(&self) -> bool {
        !self.in_project && matches!(self.current, EntryState::Link { .. })
    }

    /// A real entry that Apply replaces with a link: it moves to the backup first.
    fn backed_up(&self) -> bool {
        self.in_project && matches!(self.current, EntryState::RealFile | EntryState::RealDir)
    }
}

enum Phase {
    Confirm,
    /// The elevator runs; `backup` is the backup folder when real entries move there.
    Running {
        rx: Receiver<Elevation>,
        backup: Option<PathBuf>,
    },
    /// The outcome: lines (red when `true`) and the backup to offer opening.
    Finished {
        lines: Vec<(String, bool)>,
        backup: Option<PathBuf>,
    },
}

pub(crate) struct ApplyDialog {
    /// When the dialog opened: names the backup folder the table shows and the plan uses.
    now: SystemTime,
    rows: Vec<Row>,
    /// The install links ticked "remove link (target kept)".
    remove: BTreeSet<String>,
    save_first: bool,
    /// Why the last Apply click stopped before elevating.
    error: Option<String>,
    phase: Phase,
}

impl ApplyDialog {
    /// Whether its Apply is running (the elevated helper may be changing the install).
    pub(crate) fn is_running(&self) -> bool {
        matches!(self.phase, Phase::Running { .. })
    }

    fn new(install: &Install, root: &Path, now: SystemTime) -> Self {
        let rows = managed_names(root, &install.dir)
            .into_iter()
            .map(|name| Row {
                current: entry_state(&install.dir.join(&name)),
                in_project: links_into_project(&root.join(&name), &name),
                name,
            })
            .collect();
        Self {
            now,
            rows,
            remove: BTreeSet::new(),
            save_first: true,
            error: None,
            phase: Phase::Confirm,
        }
    }
}

/// Whether Apply links `name` to `entry`, the project's entry of that name (as `build_plan`
/// decides it).
fn links_into_project(entry: &Path, name: &str) -> bool {
    match entry_state(entry) {
        EntryState::Missing => false,
        EntryState::RealFile => is_linkable(name, false),
        EntryState::RealDir => is_linkable(name, true),
        EntryState::Link { dir, .. } => is_linkable(name, dir),
    }
}

/// Whether Apply can start now: an install, an open project that isn't the active one, and
/// no Apply already up.
pub(crate) fn can_apply(app: &App) -> bool {
    app.ws.is_some()
        && app.install.is_some()
        && !app.project_is_active()
        && app.dialogs.apply.is_none()
}

/// Opens the dialog for the open project.
pub(crate) fn open(app: &mut App) {
    if !can_apply(app) {
        return;
    }
    let (Some(install), Some(ws)) = (app.install.as_ref(), app.ws.as_ref()) else {
        return;
    };
    app.dialogs.apply = Some(ApplyDialog::new(install, ws.root(), SystemTime::now()));
}

enum Act {
    Apply,
    Close,
    OpenBackup(PathBuf),
}

pub(crate) fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.dialogs.apply.take() else {
        return;
    };
    if let Phase::Running { rx, backup } = &d.phase {
        let backup = backup.clone();
        match rx.try_recv() {
            Ok(e) => d.phase = finish(app, e, backup),
            Err(TryRecvError::Disconnected) => {
                d.phase = finish(
                    app,
                    Elevation::Failed("the elevation thread stopped".into()),
                    None,
                )
            }
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
        }
    }
    let mut act = None;
    let modal = egui::Modal::new(egui::Id::unique("apply_dialog")).show(ctx, |ui| {
        ui.set_max_width(760.0);
        act = match &d.phase {
            Phase::Confirm => confirm_ui(app, &mut d, ui),
            Phase::Running { .. } => {
                ui.heading("Apply");
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Waiting for the administrator prompt and the helper…");
                });
                None
            }
            Phase::Finished { lines, backup } => finished_ui(ui, lines, backup.as_deref()),
        };
    });
    let running = matches!(d.phase, Phase::Running { .. });
    match act {
        Some(Act::Apply) => match start(app, ctx, &d) {
            Ok(phase) => {
                d.error = None;
                d.phase = phase;
            }
            Err(e) => d.error = Some(e),
        },
        Some(Act::Close) => return,
        Some(Act::OpenBackup(dir)) => {
            // A failure is shown in the status bar.
            let _ = app.open_project(&dir);
            return;
        }
        None if modal.should_close() && !running => return,
        None => {}
    }
    app.dialogs.apply = Some(d);
}

fn current_text(state: &EntryState) -> String {
    match state {
        EntryState::Link { target, .. } => format!("→ {}", target.display()),
        EntryState::RealFile => "real file".into(),
        EntryState::RealDir => "real folder".into(),
        EntryState::Missing => "missing".into(),
    }
}

fn confirm_ui(app: &App, d: &mut ApplyDialog, ui: &mut egui::Ui) -> Option<Act> {
    let (Some(install), Some(ws)) = (app.install.as_ref(), app.ws.as_ref()) else {
        ui.label("There is no Shell install or no open project.");
        return ui.button("Cancel").clicked().then_some(Act::Close);
    };
    let root = ws.root();
    ui.heading("Apply project");
    ui.label(format!(
        "Links the install at {} to {}.",
        install.dir.display(),
        root.display()
    ));
    let backup_note = format!(r"moves to backups\{}\ first", timestamp(d.now));
    let mut toggled = Vec::new();
    egui::ScrollArea::vertical()
        .id_salt("apply_table")
        .max_height(320.0)
        .show(ui, |ui| {
            egui::Grid::new("apply_table")
                .striped(true)
                .num_columns(4)
                .show(ui, |ui| {
                    for head in ["Entry", "Now", "After Apply", ""] {
                        ui.strong(head);
                    }
                    ui.end_row();
                    for row in &d.rows {
                        let removing = d.remove.contains(&row.name);
                        ui.label(&row.name);
                        ui.label(current_text(&row.current));
                        ui.label(if removing {
                            "link removed".to_string()
                        } else if row.in_project {
                            format!("→ {}", root.join(&row.name).display())
                        } else {
                            "unchanged".to_string()
                        });
                        if row.removable() {
                            let mut ticked = removing;
                            if ui
                                .checkbox(&mut ticked, "remove link (target kept)")
                                .changed()
                            {
                                toggled.push(row.name.clone());
                            }
                        } else if row.backed_up() {
                            ui.label(&backup_note);
                        } else {
                            ui.label("");
                        }
                        ui.end_row();
                    }
                });
        });
    for name in toggled {
        if !d.remove.remove(&name) {
            d.remove.insert(name);
        }
    }

    ui.separator();
    let error_color = ui.visuals().error_fg_color;
    let warn_color = ui.visuals().warn_fg_color;
    let count = |s: Severity| ws.diagnostics().iter().filter(|d| d.severity == s).count();
    let (errors, warnings) = (count(Severity::Error), count(Severity::Warning));
    ui.label(format!("{errors} errors, {warnings} warnings"));
    if errors > 0 {
        ui.colored_label(
            error_color,
            format!("This project has {errors} errors; Shell may fail to load it"),
        );
    }
    if let Some(file) = &install.config_override {
        ui.colored_label(
            warn_color,
            format!(
                "The registry config value points at {}; Shell reads that file, so these links won't take effect",
                file.display()
            ),
        );
    }
    if install.found_by != FoundBy::Registry {
        ui.colored_label(
            warn_color,
            format!(
                "Install folder: {} (not confirmed by the registry)",
                install.dir.display()
            ),
        );
    }
    let unsaved = app.dirty_count();
    if unsaved > 0 {
        ui.colored_label(
            warn_color,
            format!(
                "Unsaved changes in {unsaved} file{}; Shell will read the saved versions",
                if unsaved == 1 { "" } else { "s" }
            ),
        );
        ui.checkbox(&mut d.save_first, "Save all first");
    }
    if let Some(e) = &d.error {
        ui.colored_label(error_color, e);
    }
    ui.separator();
    let mut act = None;
    ui.horizontal(|ui| {
        if ui.button("Apply (administrator)").clicked() {
            act = Some(Act::Apply);
        }
        if ui.button("Cancel").clicked() {
            act = Some(Act::Close);
        }
    });
    act
}

fn finished_ui(ui: &mut egui::Ui, lines: &[(String, bool)], backup: Option<&Path>) -> Option<Act> {
    ui.heading("Apply");
    for (line, bad) in lines {
        if *bad {
            ui.colored_label(ui.visuals().error_fg_color, line);
        } else {
            ui.label(line);
        }
    }
    let mut act = None;
    ui.horizontal(|ui| {
        if let Some(dir) = backup
            && ui.button("Open the backup as a project").clicked()
        {
            act = Some(Act::OpenBackup(dir.to_path_buf()));
        }
        if ui.button("Close").clicked() {
            act = Some(Act::Close);
        }
    });
    act
}

/// Saves (when asked), builds the plan, records the install's links in the history, writes
/// the plan file, and starts the elevator on a background thread. Any failure stops before
/// elevating; the error says so.
fn start(app: &mut App, ctx: &egui::Context, d: &ApplyDialog) -> Result<Phase, String> {
    let unchanged = "; nothing was changed";
    let install = app
        .install
        .clone()
        .ok_or(format!("No Shell install was found{unchanged}"))?;
    let root = app
        .ws
        .as_ref()
        .map(|ws| ws.root().to_path_buf())
        .ok_or(format!("No project is open{unchanged}"))?;
    let data_dir = app.data_dir.clone().ok_or(format!(
        "There is no folder for the link history and backups (%LOCALAPPDATA% is not set){unchanged}"
    ))?;
    if d.save_first && app.dirty_count() > 0 && !app.save_all() {
        let why = app.save_error.clone().unwrap_or("Could not save".into());
        return Err(format!("{why}{unchanged}"));
    }
    let plan = build_plan(&install, &root, &d.remove, d.now, &data_dir)
        .map_err(|e| format!("Apply refused: {e}{unchanged}"))?;
    let set = LinkSet {
        time: timestamp(d.now),
        install_dir: plan.install_dir.clone(),
        links: plan
            .steps
            .iter()
            .map(|s| {
                let target = match &s.expect {
                    Expect::Link(t) => Some(t.clone()),
                    _ => None,
                };
                (s.name.clone(), target)
            })
            .collect(),
    };
    // The way back is recorded before anything changes.
    history::record(&data_dir, set)
        .map_err(|e| format!("Could not record the link history: {e}{unchanged}"))?;
    let plan_path = write_plan(&data_dir, &plan, d.now)
        .map_err(|e| format!("Could not write the plan: {e}{unchanged}"))?;
    let backup = plan.moves_real_entries().then(|| plan.backup_dir.clone());
    let (tx, rx) = mpsc::channel();
    let elevator = Arc::clone(&app.elevator);
    let owner = app.owner_window;
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(elevator.relink(&plan_path, owner));
        ctx.request_repaint();
    });
    Ok(Phase::Running { rx, backup })
}

/// The outcome as the dialog shows it. Re-reads which project is active (the title follows).
fn finish(app: &mut App, e: Elevation, backup: Option<PathBuf>) -> Phase {
    let (lines, backup) = match e {
        Elevation::Cancelled => {
            return Phase::Finished {
                lines: vec![("Apply cancelled; nothing changed".into(), false)],
                backup: None,
            };
        }
        Elevation::Done(r) if r.ok => (vec![(r.summary(), false)], backup),
        Elevation::Done(r) => (
            vec![("Apply failed".into(), true), (r.summary(), true)],
            None,
        ),
        Elevation::Failed(why) => (vec![(format!("Apply failed: {why}"), true)], None),
    };
    app.refresh_active();
    Phase::Finished { lines, backup }
}
