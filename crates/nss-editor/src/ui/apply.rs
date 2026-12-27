//! The Apply dialog, for Apply (link the install to the open project) and for Switch back's
//! Restore (put back what a history entry recorded). Both show the plan: what will happen to each
//! install entry, and the warnings that matter. The button runs exactly that plan, or asks again
//! when the install or project changed since: it records the install's entries in the history,
//! writes the plan, and runs it through the app's elevator on a background thread; the dialog
//! polls for the result each frame.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, SystemTime};

use eframe::egui;
use nss_model::diagnostics::Severity;

use crate::app::App;
use crate::install::history::{self, LinkSet};
use crate::install::state::shown;
use crate::install::{
    Action, Elevation, EntryState, Expect, FoundBy, Install, PlanError, RelinkPlan, Step,
    build_plan, build_restore_plan, entry_state, is_linkable, unlinkable_entries, write_plan,
};
use crate::projects::copy_project;
use crate::ui::{dialog, reload, switch_back};

/// What the dialog changes the install to.
enum Source {
    /// The open project, at this root.
    Project(PathBuf),
    /// What a history entry recorded.
    Restore(LinkSet),
}

impl Source {
    /// "Apply" or "Restore", for headings and outcomes.
    fn noun(&self) -> &'static str {
        match self {
            Self::Project(_) => "Apply",
            Self::Restore(_) => "Restore",
        }
    }

    /// The plan now, or why there is none (said as the dialog says it).
    fn plan(
        &self,
        install: &Install,
        remove: &BTreeSet<String>,
        now: SystemTime,
        data_dir: Option<&Path>,
    ) -> Result<RelinkPlan, String> {
        let data_dir = data_dir.ok_or_else(no_data_dir)?;
        match self {
            Self::Project(root) => build_plan(install, root, remove, now, data_dir),
            Self::Restore(set) => build_restore_plan(install, set, now, data_dir),
        }
        .map_err(|e| refusal(self.noun(), &e))
    }
}

enum Phase {
    Confirm,
    /// The elevator runs `plan`.
    Running {
        rx: Receiver<Elevation>,
        plan: RelinkPlan,
        /// Where a damaged history file was kept, when there was one.
        kept_history: Option<PathBuf>,
    },
    /// The outcome.
    Finished(Outcome),
}

#[derive(Default)]
struct Outcome {
    /// What happened (red when `true`).
    lines: Vec<(String, bool)>,
    /// The backup folder, when real entries are in it.
    backup: Option<PathBuf>,
    /// The backup holds a `shell.nss`, so a copy of it opens as a project.
    is_project: bool,
    /// The install changed as planned.
    ok: bool,
}

pub(crate) struct ApplyDialog {
    source: Source,
    /// When the dialog opened: names the plan's backup folder.
    now: SystemTime,
    /// The plan the table shows and the button runs, or why there is none.
    plan: Result<RelinkPlan, String>,
    /// What else to know about the plan (a warning when `true`).
    notes: Vec<(String, bool)>,
    /// The install links ticked "remove link (target kept)" (Apply only).
    remove: BTreeSet<String>,
    save_first: bool,
    /// Why the last click stopped before elevating, or a copy of the backup failed.
    error: Option<String>,
    phase: Phase,
}

const UNCHANGED: &str = "; the install was not changed";

impl ApplyDialog {
    /// Whether its plan is running (the elevated helper may be changing the install).
    pub(crate) fn is_running(&self) -> bool {
        matches!(self.phase, Phase::Running { .. })
    }

    fn new(source: Source, install: &Install, data_dir: Option<&Path>, now: SystemTime) -> Self {
        let mut d = Self {
            source,
            now,
            plan: Err(String::new()),
            notes: Vec::new(),
            remove: BTreeSet::new(),
            save_first: true,
            error: None,
            phase: Phase::Confirm,
        };
        d.refresh(install, data_dir);
        d
    }

    /// Makes the plan again from the install and project as they are now.
    fn refresh(&mut self, install: &Install, data_dir: Option<&Path>) {
        self.remove.retain(|name| {
            matches!(
                entry_state(&install.dir.join(name)),
                EntryState::Link { .. }
            )
        });
        self.plan = self.source.plan(install, &self.remove, self.now, data_dir);
        self.notes.clear();
        if let Source::Project(root) = &self.source {
            let unlinked = unlinkable_entries(root);
            if !unlinked.is_empty() {
                let text = format!(
                    "Not linked: {}. Apply links only .nss files and folders, so a config that \
                     uses these through @app.dir won't find them in the install.",
                    unlinked.join(", ")
                );
                self.notes.push((text, false));
            }
        }
        let Some(data_dir) = data_dir else { return };
        if let (Source::Restore(set), Ok(plan)) = (&self.source, &self.plan) {
            self.notes.extend(restore_notes(set, plan, data_dir));
        }
        if let Err(e) = history::load(data_dir) {
            let file = history::path(data_dir);
            self.notes.push((
                if e.kind() == io::ErrorKind::InvalidData {
                    format!(
                        "The link history {} can't be read: {e}. It will be kept under another \
                         name, and a new history started.",
                        file.display()
                    )
                } else {
                    format!("The link history {} can't be read: {e}", file.display())
                },
                true,
            ));
        }
    }

    /// Whether `step` leaves an install link the project has nothing for: the user may tick it
    /// for removal.
    fn removable(&self, step: &Step) -> bool {
        match &self.source {
            Source::Project(root) => {
                matches!(step.expect, Expect::Link(_))
                    && !links_into_project(&root.join(&step.name), &step.name)
            }
            Source::Restore(_) => false,
        }
    }
}

/// What a restore of `set` does not bring back as the user may expect.
fn restore_notes(set: &LinkSet, plan: &RelinkPlan, data_dir: &Path) -> Vec<(String, bool)> {
    let mut notes = Vec::new();
    for step in &plan.steps {
        let name = &step.name;
        let backup = set
            .backup_of(name, data_dir)
            .map(|(folder, _)| data_dir.join("backups").join(folder).join(name));
        let was_real = set.real.as_ref().is_some_and(|r| r.contains_key(name));
        let real_now = matches!(step.expect, Expect::RealFile | Expect::RealDir);
        match (&step.action, backup) {
            (Action::PutBack { .. }, _) => {}
            (Action::Keep, Some(at)) if real_now => notes.push((
                format!(
                    "{name} is a real entry now and stays. The earlier one is still at {}.",
                    at.display()
                ),
                false,
            )),
            (_, Some(at)) => notes.push((
                format!(
                    "{name} will be missing: it can't be moved back. It is at {}.",
                    at.display()
                ),
                true,
            )),
            (_, None) if was_real && !real_now => notes.push((
                format!("{name} was a real entry then, but no backup of it was found: it will be missing."),
                true,
            )),
            _ => {}
        }
    }
    notes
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

fn refusal(noun: &str, e: &PlanError) -> String {
    format!("{noun} refused: {e}{UNCHANGED}")
}

fn no_data_dir() -> String {
    format!(
        "There is no folder for the link history and backups (%LOCALAPPDATA% is not set){UNCHANGED}"
    )
}

/// Why Apply, Switch back and Restart Explorer are off for an install the helper doesn't find.
pub(crate) const NOT_DETECTED: &str =
    "Works only with the install registered for all users, or in the default folder";

/// Whether Apply can start now: the install the helper applies to (see
/// `App::install_is_detected`), an open project, and no Apply already up. The active project
/// counts: it may have entries the install doesn't link yet (the dialog says when it has none).
pub(crate) fn can_apply(app: &App) -> bool {
    app.ws.is_some() && app.install_is_detected() && app.dialogs.apply.is_none()
}

/// Opens the dialog for the open project.
pub(crate) fn open(app: &mut App) {
    if !can_apply(app) {
        return;
    }
    let (Some(install), Some(ws)) = (app.install.as_ref(), app.ws.as_ref()) else {
        return;
    };
    let source = Source::Project(ws.root().to_path_buf());
    let d = ApplyDialog::new(source, install, app.data_dir.as_deref(), SystemTime::now());
    app.dialogs.apply = Some(d);
}

/// Opens the dialog to restore `set`. When its plan can't be built, the dialog says why.
pub(crate) fn open_restore(app: &mut App, set: LinkSet) {
    let Some(install) = app.install.as_ref() else {
        return;
    };
    if app.dialogs.apply.is_some() {
        return;
    }
    let d = ApplyDialog::new(
        Source::Restore(set),
        install,
        app.data_dir.as_deref(),
        SystemTime::now(),
    );
    app.dialogs.apply = Some(d);
}

enum Act {
    Start,
    Close,
    /// Copy this backup to a folder the user picks, and open the copy.
    CopyBackup(PathBuf),
}

pub(crate) fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.dialogs.apply.take() else {
        return;
    };
    if let Phase::Running {
        rx,
        plan,
        kept_history,
    } = &d.phase
    {
        let result = match rx.try_recv() {
            Ok(e) => Some(e),
            Err(TryRecvError::Disconnected) => {
                Some(Elevation::Failed("the elevation thread stopped".into()))
            }
            Err(TryRecvError::Empty) => None,
        };
        match result {
            Some(e) => {
                let mut outcome = outcome(d.source.noun(), e, plan);
                if let Some(at) = kept_history {
                    let text = format!("The damaged link history was kept as {}", at.display());
                    outcome.lines.push((text, false));
                }
                // The title follows.
                app.refresh_active();
                d.phase = Phase::Finished(outcome);
            }
            None => ctx.request_repaint_after(Duration::from_millis(100)),
        }
    }
    let mut act = None;
    let modal = egui::Modal::new(egui::Id::unique("apply_dialog")).show(ctx, |ui| {
        dialog::fit(ui, 760.0);
        act = match &d.phase {
            Phase::Confirm => confirm_ui(app, &mut d, ui),
            Phase::Running { .. } => {
                ui.heading(d.source.noun());
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Waiting for the administrator prompt and the helper…");
                });
                None
            }
            Phase::Finished(outcome) => {
                finished_ui(ui, d.source.noun(), outcome, d.error.as_deref())
            }
        };
    });
    let confirming = matches!(d.phase, Phase::Confirm);
    // A finished Apply or Restore that changed the install offers to reload Shell.
    let changed = matches!(&d.phase, Phase::Finished(o) if o.ok);
    if act.is_none() && !d.is_running() && modal.should_close() {
        act = Some(Act::Close);
    }
    match act {
        Some(Act::Start) => match start(app, ctx, &mut d) {
            Ok(phase) => {
                d.error = None;
                d.phase = phase;
            }
            Err(e) => d.error = Some(e),
        },
        Some(Act::Close) => {
            if changed {
                reload::open(app);
            } else if confirming && matches!(d.source, Source::Restore(_)) {
                // Back to the list the entry was picked from.
                switch_back::open(app);
            }
            return;
        }
        Some(Act::CopyBackup(backup)) => {
            if let Some(dest) = rfd::FileDialog::new().pick_folder() {
                match copy_backup(&backup, &dest) {
                    Ok(()) => {
                        // A failure is shown in the status bar.
                        let _ = app.open_project(&dest);
                        if changed {
                            reload::open(app);
                        }
                        return;
                    }
                    Err(e) => d.error = Some(format!("Could not copy the backup: {e}")),
                }
            }
        }
        None => {}
    }
    app.dialogs.apply = Some(d);
}

/// Copies the backup to `dest` (empty, or not there yet) as a project the user can edit. The
/// backup itself keeps the permissions its entries had in the install, normally read-only for
/// the user; a copy made here, not as administrator, takes the folder's.
fn copy_backup(backup: &Path, dest: &Path) -> io::Result<()> {
    for file in copy_project(backup, dest)?.files {
        let file = dest.join(file);
        let mut permissions = std::fs::metadata(&file)?.permissions();
        if permissions.readonly() {
            // The read-only attribute is copied along.
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            std::fs::set_permissions(&file, permissions)?;
        }
    }
    Ok(())
}

/// What the entry becomes, as the table says it.
fn after_text(plan: &RelinkPlan, step: &Step) -> String {
    match &step.action {
        Action::Link { target, .. } => format!("→ {}", shown(target).display()),
        Action::Unlink => "link removed".into(),
        Action::PutBack { dir, .. } => format!(
            "real {}, moved back from {}",
            if *dir { "folder" } else { "file" },
            plan.put_back_from(step).unwrap_or_default().display()
        ),
        Action::Keep => "unchanged".into(),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn confirm_ui(app: &App, d: &mut ApplyDialog, ui: &mut egui::Ui) -> Option<Act> {
    let Some(install) = app.install.as_ref() else {
        ui.label("There is no Shell install.");
        return ui.button("Cancel").clicked().then_some(Act::Close);
    };
    let noun = d.source.noun();
    ui.heading(match &d.source {
        Source::Project(_) => "Apply project",
        Source::Restore(_) => "Restore links",
    });
    let error_color = ui.visuals().error_fg_color;
    let mut toggled = None;
    dialog::scroll(ui, |ui| {
        // First, so it shows without scrolling.
        for e in [d.plan.as_ref().err(), d.error.as_ref()]
            .into_iter()
            .flatten()
        {
            ui.colored_label(error_color, e);
        }
        ui.label(match &d.source {
            Source::Project(root) => format!(
                "Links the install at {} to {}.",
                install.dir.display(),
                root.display()
            ),
            Source::Restore(set) => format!(
                "Puts the install at {} back as it was before the change of {}.",
                install.dir.display(),
                switch_back::time_text(&set.time)
            ),
        });
        warnings(app, d, install, ui);
        if let Ok(plan) = &d.plan {
            toggled = entries(ui, d, plan);
        }
    });
    if let Some(name) = toggled {
        if !d.remove.remove(&name) {
            d.remove.insert(name);
        }
        d.refresh(install, app.data_dir.as_deref());
    }
    dialog::footer(ui, |ui| {
        let mut act = None;
        let start = egui::Button::new(format!("{noun} (administrator)"));
        let ready = d.plan.as_ref().is_ok_and(RelinkPlan::changes_anything);
        if ui.add_enabled(ready, start).clicked() {
            act = Some(Act::Start);
        }
        let cancel = ui.button("Cancel");
        dialog::focus_safe(ui, &cancel);
        if cancel.clicked() {
            act = Some(Act::Close);
        }
        act
    })
}

/// What to know before confirming: problems in the project, what Shell won't see, the backup.
fn warnings(app: &App, d: &mut ApplyDialog, install: &Install, ui: &mut egui::Ui) {
    let error_color = ui.visuals().error_fg_color;
    let warn_color = ui.visuals().warn_fg_color;
    if let Source::Project(_) = d.source
        && let Some(ws) = app.ws.as_ref()
    {
        let count = |s: Severity| ws.diagnostics().iter().filter(|d| d.severity == s).count();
        let errors = plural(count(Severity::Error), "error", "errors");
        let warnings = plural(count(Severity::Warning), "warning", "warnings");
        if count(Severity::Error) > 0 {
            ui.colored_label(
                error_color,
                format!("This project has {errors} and {warnings}; Shell may fail to load it"),
            );
        } else {
            ui.label(if count(Severity::Warning) > 0 {
                format!("This project has no errors and {warnings}")
            } else {
                "This project has no errors or warnings".into()
            });
        }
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
    if let Source::Project(_) = d.source
        && unsaved > 0
    {
        ui.colored_label(
            warn_color,
            format!(
                "Unsaved changes in {}; Shell will read the saved versions",
                plural(unsaved, "file", "files")
            ),
        );
        ui.checkbox(&mut d.save_first, "Save all first");
    }
    if let Ok(plan) = &d.plan
        && plan.moves_real_entries()
    {
        ui.label(format!(
            "Real files and folders are kept: they move to {} first. Switch back can move them \
             back.",
            plan.backup_dir.display()
        ));
    }
    for (note, warn) in &d.notes {
        if *warn {
            ui.colored_label(warn_color, note);
        } else {
            ui.label(note);
        }
    }
}

/// Each install entry: what it is now and what it becomes, the changes first. Paths are shown
/// whole, wrapped. Returns the entry whose removal tick was clicked.
fn entries(ui: &mut egui::Ui, d: &ApplyDialog, plan: &RelinkPlan) -> Option<String> {
    let changes = |s: &Step| s.action != Action::Keep;
    let mut toggled = None;
    ui.separator();
    ui.strong(if plan.changes_anything() {
        let n = plan.steps.iter().filter(|s| changes(s)).count();
        format!("{} will change", plural(n, "entry", "entries"))
    } else {
        match d.source {
            Source::Project(_) => "Nothing to change: the install already links to this project",
            Source::Restore(_) => "Nothing to change: the install is already as it was then",
        }
        .into()
    });
    let mut steps: Vec<(&Step, bool)> = plan.steps.iter().map(|s| (s, d.removable(s))).collect();
    // Those with a tick keep their place when it is clicked.
    steps.sort_by_key(|(s, removable)| match (removable, changes(s)) {
        (true, _) => 1,
        (false, true) => 0,
        (false, false) => 2,
    });
    for (step, removable) in steps {
        ui.add_space(4.0);
        ui.push_id(&step.name, |ui| {
            ui.strong(&step.name);
            let line = |ui: &mut egui::Ui, what: &str, text: String| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_min_width(40.0);
                        ui.label(what);
                    });
                    // The arrow stays with its path.
                    let text = text.replacen("→ ", "→\u{a0}", 1);
                    ui.add(egui::Label::new(text).wrap());
                });
            };
            line(ui, "Now", step.expect.to_string());
            line(ui, "After", after_text(plan, step));
            if removable {
                let mut ticked = step.action == Action::Unlink;
                if ui
                    .checkbox(&mut ticked, "remove link (target kept)")
                    .changed()
                {
                    toggled = Some(step.name.clone());
                }
            } else if matches!(step.action, Action::Link { .. })
                && matches!(step.expect, Expect::RealFile | Expect::RealDir)
            {
                ui.label("moves to the backup folder first");
            }
        });
    }
    toggled
}

fn finished_ui(
    ui: &mut egui::Ui,
    noun: &str,
    outcome: &Outcome,
    error: Option<&str>,
) -> Option<Act> {
    ui.heading(noun);
    let error_color = ui.visuals().error_fg_color;
    dialog::scroll(ui, |ui| {
        if let Some(e) = error {
            ui.colored_label(error_color, e);
        }
        for (line, bad) in &outcome.lines {
            if *bad {
                ui.colored_label(error_color, line);
            } else {
                ui.label(line);
            }
        }
    });
    dialog::footer(ui, |ui| {
        let mut act = None;
        if let Some(dir) = &outcome.backup {
            if outcome.is_project && ui.button("Copy the backup to a new project…").clicked() {
                act = Some(Act::CopyBackup(dir.clone()));
            }
            if ui.button("Copy the backup's path").clicked() {
                ui.ctx().copy_text(dir.display().to_string());
            }
        }
        let close = ui.button("Close");
        dialog::focus_safe(ui, &close);
        if close.clicked() {
            act = Some(Act::Close);
        }
        act
    })
}

/// Saves (Apply, when asked), checks that the plan is still the one shown, records the install's
/// entries in the history, writes the plan file, and starts the elevator on a background thread.
/// Any failure stops before elevating; the error says so.
fn start(app: &mut App, ctx: &egui::Context, d: &mut ApplyDialog) -> Result<Phase, String> {
    let install = app
        .install
        .clone()
        .ok_or(format!("No Shell install was found{UNCHANGED}"))?;
    let data_dir = app.data_dir.clone().ok_or_else(no_data_dir)?;
    if let Source::Project(_) = d.source
        && d.save_first
        && app.dirty_count() > 0
        && !app.save_all()
    {
        let why = app.save_error().unwrap_or("Could not save".into());
        return Err(format!("{why}{UNCHANGED}"));
    }
    // The user confirmed what the dialog shows: nothing else runs.
    let confirmed = d.plan.clone();
    d.refresh(&install, Some(&data_dir));
    if d.plan != confirmed {
        return Err(format!(
            "The install or the project changed since this list was made. The list is up to date \
             now: check it, then press {} again{UNCHANGED}",
            d.source.noun()
        ));
    }
    let plan = confirmed?;
    // The way back is recorded before anything changes.
    let kept_history = history::record(&data_dir, LinkSet::before(&plan, d.now))
        .map_err(|e| format!("Could not record the link history: {e}{UNCHANGED}"))?;
    let plan_path = write_plan(&data_dir, &plan, d.now)
        .map_err(|e| format!("Could not write the plan: {e}{UNCHANGED}"))?;
    let (tx, rx) = mpsc::channel();
    let elevator = Arc::clone(&app.elevator);
    let owner = app.owner_window;
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(elevator.relink(&plan_path, owner));
        ctx.request_repaint();
    });
    Ok(Phase::Running {
        rx,
        plan,
        kept_history,
    })
}

/// The outcome of running `plan` as the dialog shows it. Whatever the helper said, it names the
/// real entries that are in a backup now, and where.
fn outcome(noun: &str, e: Elevation, plan: &RelinkPlan) -> Outcome {
    let (mut lines, ok) = match e {
        Elevation::Cancelled => {
            return Outcome {
                lines: vec![(format!("{noun} cancelled{UNCHANGED}"), false)],
                ..Outcome::default()
            };
        }
        Elevation::Done(r) if r.ok => (vec![(r.summary(), false)], true),
        Elevation::Applied => (
            vec![(
                "applied, but the helper left no report of what it changed".to_string(),
                false,
            )],
            true,
        ),
        Elevation::Done(r) => (
            vec![(format!("{noun} failed"), true), (r.summary(), true)],
            false,
        ),
        Elevation::Failed(why) => (vec![(format!("{noun} failed: {why}"), true)], false),
    };
    let is_real = |p: &Path| matches!(entry_state(p), EntryState::RealFile | EntryState::RealDir);
    let moved: Vec<&str> = plan
        .steps
        .iter()
        .filter(|s| matches!(s.action, Action::Link { .. }))
        .filter(|s| matches!(s.expect, Expect::RealFile | Expect::RealDir))
        .map(|s| s.name.as_str())
        .filter(|name| is_real(&plan.backup_dir.join(name)))
        .collect();
    if !moved.is_empty() {
        let way_back = if ok {
            ""
        } else {
            ". Switch back can move them back"
        };
        lines.push((
            format!(
                "Moved to the backup {}: {}{way_back}",
                plan.backup_dir.display(),
                moved.join(", ")
            ),
            false,
        ));
    }
    for from in plan.steps.iter().filter_map(|s| plan.put_back_from(s)) {
        if !ok && is_real(&from) {
            lines.push((format!("Still in its backup: {}", from.display()), false));
        }
    }
    Outcome {
        lines,
        is_project: entry_state(&plan.backup_dir.join("shell.nss")) == EntryState::RealFile,
        backup: (!moved.is_empty()).then(|| plan.backup_dir.clone()),
        ok,
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn icacls(path: &Path, args: &[&str]) {
        let out = std::process::Command::new("icacls")
            .arg(path)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }

    /// Entries moved out of the install keep its permissions: the copy must not.
    #[test]
    fn a_copy_of_a_read_only_backup_is_editable() {
        let td = tempfile::tempdir().unwrap();
        let backup = td.path().join("backup");
        let imports = backup.join("imports");
        std::fs::create_dir_all(&imports).unwrap();
        std::fs::write(backup.join("shell.nss"), "// s").unwrap();
        std::fs::write(imports.join("a.nss"), "// a").unwrap();
        let mut attr = std::fs::metadata(imports.join("a.nss"))
            .unwrap()
            .permissions();
        attr.set_readonly(true);
        std::fs::set_permissions(imports.join("a.nss"), attr).unwrap();
        // As under Program Files: everyone in Users reads, nobody writes.
        icacls(
            &imports,
            &["/inheritance:r", "/grant:r", "*S-1-5-32-545:(OI)(CI)RX"],
        );
        let blocked = std::fs::write(imports.join("new.nss"), "x").is_err();

        let dest = td.path().join("copy");
        let copied = copy_backup(&backup, &dest);
        icacls(&imports, &["/reset", "/T"]);
        copied.unwrap();
        if !blocked {
            // As on GitHub's test machines. The checks below still hold, but prove less.
            eprintln!("this account may write to a read-only folder");
        }
        std::fs::write(dest.join("imports").join("a.nss"), "// edited").unwrap();
        std::fs::write(dest.join("imports").join("new.nss"), "// new").unwrap();
        std::fs::write(dest.join("shell.nss"), "// edited").unwrap();
        // The backup keeps its content.
        assert_eq!(std::fs::read(imports.join("a.nss")).unwrap(), b"// a");
        #[allow(clippy::permissions_set_readonly_false)]
        {
            let mut attr = std::fs::metadata(imports.join("a.nss"))
                .unwrap()
                .permissions();
            attr.set_readonly(false);
            std::fs::set_permissions(imports.join("a.nss"), attr).unwrap();
        }
    }
}
