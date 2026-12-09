//! The Apply dialog, for Apply (link the install to the open project) and for Switch back's
//! Restore (put back the links of a history entry). Both show what will happen to each install
//! entry and the warnings that matter, then run one pipeline: build the plan, record the
//! install's links in the history, write the plan, and run it through the app's elevator on a
//! background thread; the dialog polls for the result each frame.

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
    Action, Elevation, EntryState, FoundBy, Install, PlanError, RelinkPlan, build_plan,
    build_restore_plan, entry_state, is_linkable, managed_names, timestamp, write_plan,
};
use crate::ui::{reload, switch_back};

/// What the dialog links the install to.
enum Source {
    /// The open project, at this root.
    Project(PathBuf),
    /// A history entry's links.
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
}

/// What an entry becomes.
enum After {
    Link(PathBuf),
    Unlink,
    Unchanged,
}

/// One install entry: its state now, and what it becomes.
struct Row {
    name: String,
    current: EntryState,
    after: After,
    /// An install link Apply would leave: the user may tick it for removal.
    removable: bool,
}

impl Row {
    /// A real entry that a link replaces: it moves to the backup first.
    fn backed_up(&self) -> bool {
        matches!(self.after, After::Link(_))
            && matches!(self.current, EntryState::RealFile | EntryState::RealDir)
    }
}

enum Phase {
    Confirm,
    /// The elevator runs; `backup` is the backup folder when real entries move there.
    Running {
        rx: Receiver<Elevation>,
        backup: Option<PathBuf>,
    },
    /// The outcome: lines (red when `true`), the backup to offer opening, and whether the
    /// install's links changed as planned.
    Finished {
        lines: Vec<(String, bool)>,
        backup: Option<PathBuf>,
        ok: bool,
    },
}

pub(crate) struct ApplyDialog {
    source: Source,
    /// When the dialog opened: names the backup folder the table shows and the plan uses.
    now: SystemTime,
    rows: Vec<Row>,
    /// The install links ticked "remove link (target kept)" (Apply only).
    remove: BTreeSet<String>,
    save_first: bool,
    /// Why the plan can't be built: the dialog offers only Cancel.
    refused: Option<String>,
    /// Why the last click stopped before elevating.
    error: Option<String>,
    phase: Phase,
}

const UNCHANGED: &str = "; nothing was changed";

impl ApplyDialog {
    /// Whether its plan is running (the elevated helper may be changing the install).
    pub(crate) fn is_running(&self) -> bool {
        matches!(self.phase, Phase::Running { .. })
    }

    fn new(source: Source, rows: Vec<Row>, refused: Option<String>, now: SystemTime) -> Self {
        Self {
            source,
            now,
            rows,
            remove: BTreeSet::new(),
            save_first: true,
            refused,
            error: None,
            phase: Phase::Confirm,
        }
    }

    fn for_project(install: &Install, root: &Path, now: SystemTime) -> Self {
        let rows = managed_names(root, &install.dir)
            .into_iter()
            .map(|name| {
                let current = entry_state(&install.dir.join(&name));
                let entry = root.join(&name);
                let (after, removable) = if links_into_project(&entry, &name) {
                    (After::Link(entry), false)
                } else {
                    let link = matches!(current, EntryState::Link { .. });
                    (After::Unchanged, link)
                };
                Row {
                    name,
                    current,
                    after,
                    removable,
                }
            })
            .collect();
        Self::new(Source::Project(root.to_path_buf()), rows, None, now)
    }

    fn for_restore(
        install: &Install,
        set: LinkSet,
        data_dir: Option<&Path>,
        now: SystemTime,
    ) -> Self {
        let (rows, refused) = match restore_plan(install, &set, data_dir, now) {
            Ok(plan) => (rows_of(&plan), None),
            Err(why) => (Vec::new(), Some(why)),
        };
        Self::new(Source::Restore(set), rows, refused, now)
    }
}

/// The table rows of a built plan.
fn rows_of(plan: &RelinkPlan) -> Vec<Row> {
    plan.steps
        .iter()
        .map(|s| Row {
            name: s.name.clone(),
            current: entry_state(&plan.install_dir.join(&s.name)),
            after: match &s.action {
                Action::Link { target, .. } => After::Link(target.clone()),
                Action::Unlink => After::Unlink,
                Action::Keep => After::Unchanged,
            },
            removable: false,
        })
        .collect()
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

/// The plan that restores `set`, or why there is none (said as the dialog says it).
fn restore_plan(
    install: &Install,
    set: &LinkSet,
    data_dir: Option<&Path>,
    now: SystemTime,
) -> Result<RelinkPlan, String> {
    let data_dir = data_dir.ok_or_else(no_data_dir)?;
    build_restore_plan(install, set, now, data_dir).map_err(|e| refusal("Restore", &e))
}

fn refusal(noun: &str, e: &PlanError) -> String {
    format!("{noun} refused: {e}{UNCHANGED}")
}

fn no_data_dir() -> String {
    format!(
        "There is no folder for the link history and backups (%LOCALAPPDATA% is not set){UNCHANGED}"
    )
}

/// Why Apply and Switch back are off for a hand-picked install that isn't the detected one.
pub(crate) const NOT_DETECTED: &str =
    "The helper only applies to the install found through the registry or the default folder";

/// Whether Apply can start now: the install the helper applies to (see
/// `App::install_is_detected`), an open project that isn't the active one, and no Apply
/// already up.
pub(crate) fn can_apply(app: &App) -> bool {
    app.ws.is_some()
        && app.install_is_detected()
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
    app.dialogs.apply = Some(ApplyDialog::for_project(
        install,
        ws.root(),
        SystemTime::now(),
    ));
}

/// Opens the dialog to restore `set`. When its plan can't be built, the dialog says why.
pub(crate) fn open_restore(app: &mut App, set: LinkSet) {
    let Some(install) = app.install.as_ref() else {
        return;
    };
    if app.dialogs.apply.is_some() {
        return;
    }
    app.dialogs.apply = Some(ApplyDialog::for_restore(
        install,
        set,
        app.data_dir.as_deref(),
        SystemTime::now(),
    ));
}

enum Act {
    Start,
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
            Ok(e) => d.phase = finish(app, d.source.noun(), e, backup),
            Err(TryRecvError::Disconnected) => {
                d.phase = finish(
                    app,
                    d.source.noun(),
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
                ui.heading(d.source.noun());
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Waiting for the administrator prompt and the helper…");
                });
                None
            }
            Phase::Finished { lines, backup, .. } => {
                finished_ui(ui, d.source.noun(), lines, backup.as_deref())
            }
        };
    });
    let running = d.is_running();
    // A finished Apply or Restore that changed the links offers to reload Shell.
    let changed = matches!(d.phase, Phase::Finished { ok: true, .. });
    match act {
        Some(Act::Start) => match start(app, ctx, &d) {
            Ok(phase) => {
                d.error = None;
                d.phase = phase;
            }
            Err(e) => d.error = Some(e),
        },
        Some(Act::Close) => {
            if changed {
                reload::open(app);
            }
            return;
        }
        Some(Act::OpenBackup(dir)) => {
            // A failure is shown in the status bar.
            let _ = app.open_project(&dir);
            if changed {
                reload::open(app);
            }
            return;
        }
        None if modal.should_close() && !running => {
            if changed {
                reload::open(app);
            }
            return;
        }
        None => {}
    }
    app.dialogs.apply = Some(d);
}

fn current_text(state: &EntryState) -> String {
    match state {
        EntryState::Link { target, .. } => format!("→ {}", switch_back::shown(target).display()),
        EntryState::RealFile => "real file".into(),
        EntryState::RealDir => "real folder".into(),
        EntryState::Missing => "missing".into(),
    }
}

fn after_text(row: &Row, removing: bool) -> String {
    match &row.after {
        _ if removing => "link removed".into(),
        After::Link(target) => format!("→ {}", switch_back::shown(target).display()),
        After::Unlink => "link removed".into(),
        After::Unchanged => "unchanged".into(),
    }
}

fn confirm_ui(app: &App, d: &mut ApplyDialog, ui: &mut egui::Ui) -> Option<Act> {
    let Some(install) = app.install.as_ref() else {
        ui.label("There is no Shell install.");
        return ui.button("Cancel").clicked().then_some(Act::Close);
    };
    let noun = d.source.noun();
    match &d.source {
        Source::Project(root) => {
            ui.heading("Apply project");
            ui.label(format!(
                "Links the install at {} to {}.",
                install.dir.display(),
                root.display()
            ));
        }
        Source::Restore(set) => {
            ui.heading("Restore links");
            ui.label(format!(
                "Puts back the links the install at {} had before the change of {}.",
                install.dir.display(),
                switch_back::time_text(&set.time)
            ));
            ui.label(
                "Real files an earlier Apply moved to a backup are not brought back; open that \
                 backup as a project to see them.",
            );
        }
    }
    if !d.rows.is_empty() {
        entries_table(ui, d, noun);
    }

    ui.separator();
    let error_color = ui.visuals().error_fg_color;
    let warn_color = ui.visuals().warn_fg_color;
    if let Source::Project(_) = d.source
        && let Some(ws) = app.ws.as_ref()
    {
        let count = |s: Severity| ws.diagnostics().iter().filter(|d| d.severity == s).count();
        let (errors, warnings) = (count(Severity::Error), count(Severity::Warning));
        ui.label(format!("{errors} errors, {warnings} warnings"));
        if errors > 0 {
            ui.colored_label(
                error_color,
                format!("This project has {errors} errors; Shell may fail to load it"),
            );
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
                "Unsaved changes in {unsaved} file{}; Shell will read the saved versions",
                if unsaved == 1 { "" } else { "s" }
            ),
        );
        ui.checkbox(&mut d.save_first, "Save all first");
    }
    for e in [&d.refused, &d.error].into_iter().flatten() {
        ui.colored_label(error_color, e);
    }
    ui.separator();
    let mut act = None;
    ui.horizontal(|ui| {
        let start = egui::Button::new(format!("{noun} (administrator)"));
        if ui.add_enabled(d.refused.is_none(), start).clicked() {
            act = Some(Act::Start);
        }
        if ui.button("Cancel").clicked() {
            act = Some(Act::Close);
        }
    });
    act
}

/// Each install entry: now, after, and the removal tick (Apply) or the backup note.
fn entries_table(ui: &mut egui::Ui, d: &mut ApplyDialog, noun: &str) {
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
                    let after_head = format!("After {noun}");
                    for head in ["Entry", "Now", after_head.as_str(), ""] {
                        ui.strong(head);
                    }
                    ui.end_row();
                    for row in &d.rows {
                        let removing = d.remove.contains(&row.name);
                        ui.label(&row.name);
                        ui.label(current_text(&row.current));
                        ui.label(after_text(row, removing));
                        if row.removable {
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
}

fn finished_ui(
    ui: &mut egui::Ui,
    noun: &str,
    lines: &[(String, bool)],
    backup: Option<&Path>,
) -> Option<Act> {
    ui.heading(noun);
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

/// Saves (Apply, when asked), builds the plan, records the install's links in the history,
/// writes the plan file, and starts the elevator on a background thread. Any failure stops
/// before elevating; the error says so.
fn start(app: &mut App, ctx: &egui::Context, d: &ApplyDialog) -> Result<Phase, String> {
    let install = app
        .install
        .clone()
        .ok_or(format!("No Shell install was found{UNCHANGED}"))?;
    let data_dir = app.data_dir.clone().ok_or_else(no_data_dir)?;
    let plan = match &d.source {
        Source::Project(root) => {
            if d.save_first && app.dirty_count() > 0 && !app.save_all() {
                let why = app.save_error.clone().unwrap_or("Could not save".into());
                return Err(format!("{why}{UNCHANGED}"));
            }
            build_plan(&install, root, &d.remove, d.now, &data_dir)
                .map_err(|e| refusal("Apply", &e))?
        }
        Source::Restore(set) => restore_plan(&install, set, Some(&data_dir), d.now)?,
    };
    // The way back is recorded before anything changes.
    history::record(&data_dir, LinkSet::before(&plan, d.now))
        .map_err(|e| format!("Could not record the link history: {e}{UNCHANGED}"))?;
    let plan_path = write_plan(&data_dir, &plan, d.now)
        .map_err(|e| format!("Could not write the plan: {e}{UNCHANGED}"))?;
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
fn finish(app: &mut App, noun: &str, e: Elevation, backup: Option<PathBuf>) -> Phase {
    let (lines, backup, ok) = match e {
        Elevation::Cancelled => {
            return Phase::Finished {
                lines: vec![(format!("{noun} cancelled; nothing changed"), false)],
                backup: None,
                ok: false,
            };
        }
        Elevation::Done(r) if r.ok => (vec![(r.summary(), false)], backup, true),
        Elevation::Done(r) => (
            vec![(format!("{noun} failed"), true), (r.summary(), true)],
            None,
            false,
        ),
        Elevation::Failed(why) => (vec![(format!("{noun} failed: {why}"), true)], None, false),
    };
    app.refresh_active();
    Phase::Finished { lines, backup, ok }
}
