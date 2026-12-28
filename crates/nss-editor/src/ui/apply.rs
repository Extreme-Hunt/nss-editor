//! The page of Apply (link the install to the open project) and of Switch back's Restore (put back
//! what a history entry recorded). It shows what was checked, what will happen to each install
//! entry, and what comes after. The button runs exactly the plan that is shown, or asks again when
//! the install or project changed since: it records the install's entries in the history, writes
//! the plan, and runs it through the app's elevator on a background thread; the app polls for the
//! result ([`poll`]), and the page can't be left before (see `App::is_applying`).

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, SystemTime};

use eframe::egui::accesskit::Live;
use eframe::egui::{self, Label, RichText, Sense, UiBuilder, vec2};
use nss_model::diagnostics::{Diagnostic, Severity};

use crate::app::App;
use crate::app::busy::Ask;
use crate::install::history::{self, LinkSet};
use crate::install::state;
use crate::install::{
    Action, Elevation, EntryState, Expect, FoundBy, Install, PlanError, RelinkPlan, Step,
    build_plan, build_restore_plan, can_be_made_again, entry_state, is_linkable, remove_plan,
    unlinkable_entries, write_plan,
};
use crate::projects::{CopyReport, copy_project};
use crate::ui::direction::shown;
use crate::ui::find::swallow_press;
use crate::ui::over::{self, INSET, Item, MARGIN, Next, Over};
use crate::ui::style::palette;
use crate::ui::top_bar::flat;
use crate::ui::{announced, inspector, page_error, problems, reload, switch_back};
use crate::work::Progress;

/// What the page changes the install to.
enum Source {
    /// The open project, at this root.
    Project(PathBuf),
    /// What a history entry recorded.
    Restore(LinkSet),
}

impl Source {
    /// "Apply" or "Restore", for buttons and outcomes.
    fn noun(&self) -> &'static str {
        match self {
            Self::Project(_) => "Apply",
            Self::Restore(_) => "Restore",
        }
    }

    /// The plan now, or why there is none (said as the page says it).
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

/// Something else to know about the plan.
struct Note {
    title: String,
    text: String,
    /// It is something to look at before going on.
    warns: bool,
}

/// What the first column chooses from.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Check,
    Changes,
    After,
}

const PARTS: [(Part, &str); 3] = [
    (Part::Check, "Check"),
    (Part::Changes, "Changes"),
    (Part::After, "After"),
];

/// A row of "Check".
#[derive(Clone, Copy, PartialEq)]
enum Check {
    /// There is no plan.
    Refused,
    Unsaved,
    /// The registry has Shell read another file.
    OtherConfig,
    /// The registry doesn't name this install folder.
    Unconfirmed,
    /// Number so many of the notes.
    Note(usize),
    /// The errors and warnings in numbers.
    Problems,
    /// Number so many of them.
    Problem(usize),
}

/// A row of "After".
#[derive(Clone, Copy, PartialEq)]
enum After {
    Reload,
    Save,
    Backup,
    SwitchBack,
}

/// The column a narrow window shows.
#[derive(Clone, Copy, PartialEq)]
enum Column {
    Parts,
    Rows,
    Details,
}

/// What gets the keyboard focus next.
#[derive(Clone, Copy, PartialEq)]
enum Focus {
    /// The button that changes nothing.
    Safe,
    Parts,
    Rows,
}

pub(crate) struct ApplyPage {
    source: Source,
    /// When the page opened: names the plan's backup folder.
    now: SystemTime,
    /// The plan the page shows and the button runs, or why there is none.
    plan: Result<RelinkPlan, String>,
    notes: Vec<Note>,
    /// The entries whose links the project has nothing for: the user may tick them for removal.
    removable: BTreeSet<String>,
    /// Those ticked "remove link (target kept)".
    remove: BTreeSet<String>,
    save_first: bool,
    /// Why the last click stopped before elevating, or a copy of the backup failed.
    error: Option<String>,
    phase: Phase,
    part: Part,
    /// What is chosen of each part, once anything was.
    check: Option<Check>,
    entry: Option<String>,
    after: Option<After>,
    column: Column,
    focus: Option<Focus>,
}

const UNCHANGED: &str = "; the install was not changed";

impl ApplyPage {
    /// Whether its plan is running (the elevated helper may be changing the install).
    pub(crate) fn is_running(&self) -> bool {
        matches!(self.phase, Phase::Running { .. })
    }

    pub(crate) fn name(&self) -> &'static str {
        match self.source {
            Source::Project(_) => "Apply project",
            Source::Restore(_) => "Restore links",
        }
    }

    fn new(source: Source, install: &Install, data_dir: Option<&Path>) -> Self {
        let mut page = Self {
            source,
            now: SystemTime::now(),
            plan: Err(String::new()),
            notes: Vec::new(),
            removable: BTreeSet::new(),
            remove: BTreeSet::new(),
            save_first: true,
            error: None,
            phase: Phase::Confirm,
            part: Part::Changes,
            check: None,
            entry: None,
            after: None,
            column: Column::Parts,
            focus: Some(Focus::Safe),
        };
        page.refresh(install, data_dir);
        page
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
        self.removable.clear();
        if let Source::Project(root) = &self.source {
            let unlinked = unlinkable_entries(root);
            if !unlinked.is_empty() {
                self.notes.push(Note {
                    title: "Files that are not linked".into(),
                    text: format!(
                        "Not linked: {}. Apply links only .nss files and folders, and none \
                         that lead to another computer, so a config that uses these through \
                         @app.dir won't find them in the install.",
                        unlinked.join(", ")
                    ),
                    warns: false,
                });
            }
            let steps = self.plan.iter().flat_map(|plan| &plan.steps);
            let extra = steps.filter(|step| {
                can_be_made_again(&step.name, &entry_state(&install.dir.join(&step.name)))
                    && !links_into_project(&root.join(&step.name), &step.name)
            });
            self.removable = extra.map(|step| step.name.clone()).collect();
        }
        let Some(data_dir) = data_dir else { return };
        if let (Source::Restore(set), Ok(plan)) = (&self.source, &self.plan) {
            self.notes.extend(restore_notes(set, plan, data_dir));
        }
        if let Err(e) = history::load(data_dir) {
            let file = history::path(data_dir);
            self.notes.push(Note {
                title: "The link history can't be read".into(),
                text: if e.kind() == io::ErrorKind::InvalidData {
                    format!(
                        "The link history {} can't be read: {e}. It will be kept under another \
                         name, and a new history started.",
                        file.display()
                    )
                } else {
                    format!("The link history {} can't be read: {e}", file.display())
                },
                warns: true,
            });
        }
    }

    /// The steps in the order of the list: the changes first, and of the others those that could be
    /// removed.
    fn steps(&self) -> Vec<&Step> {
        let mut steps: Vec<&Step> = self.plan.iter().flat_map(|plan| &plan.steps).collect();
        steps.sort_by_key(|step| match step.action {
            Action::Keep if self.removable.contains(&step.name) => 1,
            Action::Keep => 2,
            _ => 0,
        });
        steps
    }

    /// The problems of the project that is applied, as they are now.
    fn problems<'a>(&self, app: &'a App) -> &'a [Diagnostic] {
        match (&self.source, &app.ws) {
            (Source::Project(_), Some(ws)) => ws.diagnostics(),
            _ => &[],
        }
    }

    /// How many files are unsaved, when that matters.
    fn unsaved(&self, app: &App) -> usize {
        match self.source {
            Source::Project(_) => app.dirty_count(),
            Source::Restore(_) => 0,
        }
    }

    /// The rows of "Check": what is about the install and the unsaved files, the problems, and what
    /// else is to know.
    fn checks(&self, app: &App) -> Vec<Check> {
        let mut out = Vec::new();
        if self.plan.is_err() {
            out.push(Check::Refused);
        }
        if self.unsaved(app) > 0 {
            out.push(Check::Unsaved);
        }
        if let Some(install) = &app.install {
            if install.config_override.is_some() {
                out.push(Check::OtherConfig);
            }
            if install.found_by != FoundBy::Registry {
                out.push(Check::Unconfirmed);
            }
        }
        if let Source::Project(_) = self.source {
            out.push(Check::Problems);
            out.extend((0..self.problems(app).len()).map(Check::Problem));
        }
        out.extend((0..self.notes.len()).map(Check::Note));
        out
    }

    /// Whether `check` stops it or warns.
    fn warns(&self, app: &App, check: Check) -> bool {
        match check {
            Check::Refused | Check::Unsaved | Check::OtherConfig | Check::Unconfirmed => true,
            Check::Note(i) => self.notes[i].warns,
            Check::Problems => counts(self.problems(app)) != (0, 0),
            Check::Problem(i) => self.problems(app)[i].severity != Severity::Info,
        }
    }

    /// The place of the chosen one of `rows`: at first that of the first that stops or warns.
    fn chosen_check(&self, app: &App, rows: &[Check]) -> Option<usize> {
        let first = || rows.iter().copied().find(|check| self.warns(app, *check));
        position(rows, self.check.or_else(first))
    }

    /// What "Check" found in short, and whether any of it stops or warns.
    fn checked(&self, app: &App) -> (String, bool) {
        if self.plan.is_err() {
            return (format!("{} can't start", self.source.noun()), true);
        }
        let (errors, warnings) = counts(self.problems(app));
        let of_problems = |check: &Check| matches!(check, Check::Problems | Check::Problem(_));
        let checks = self.checks(app).into_iter();
        let others = checks.filter(|check| !of_problems(check) && self.warns(app, *check));
        let others = others.count();
        let mut found = Vec::new();
        if errors > 0 {
            found.push(plural(errors, "error", "errors"));
        }
        if warnings > 0 {
            found.push(plural(warnings, "warning", "warnings"));
        }
        if others > 0 {
            found.push(match found.is_empty() {
                true => format!("{} to look at", plural(others, "thing", "things")),
                false => format!("{others} more to look at"),
            });
        }
        match (found.is_empty(), &self.source) {
            (false, _) => (found.join(", "), true),
            (true, Source::Project(_)) => ("No errors or warnings".into(), false),
            (true, Source::Restore(_)) => ("Nothing to look at".into(), false),
        }
    }

    fn afterwards(&self) -> Vec<After> {
        let mut out = vec![After::Reload];
        if let Source::Project(_) = self.source {
            out.push(After::Save);
        }
        if self.plan.as_ref().is_ok_and(RelinkPlan::moves_real_entries) {
            out.push(After::Backup);
        }
        out.push(After::SwitchBack);
        out
    }
}

/// How many errors and warnings there are.
fn counts(problems: &[Diagnostic]) -> (usize, usize) {
    let count = |s: Severity| problems.iter().filter(|d| d.severity == s).count();
    (count(Severity::Error), count(Severity::Warning))
}

/// What a restore of `set` does not bring back as the user may expect.
fn restore_notes(set: &LinkSet, plan: &RelinkPlan, data_dir: &Path) -> Vec<Note> {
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
            (Action::Keep, Some(at)) if real_now => notes.push(Note {
                title: format!("{name} stays as it is now"),
                text: format!(
                    "{name} is a real entry now and stays. The earlier one is still at {}.",
                    at.display()
                ),
                warns: false,
            }),
            (_, Some(at)) => notes.push(Note {
                title: format!("{name} will be missing"),
                text: format!(
                    "{name} will be missing: it can't be moved back. It is at {}.",
                    at.display()
                ),
                warns: true,
            }),
            (_, None) if was_real && !real_now => notes.push(Note {
                title: format!("{name} will be missing"),
                text: format!(
                    "{name} was a real entry then, but no backup of it was found: it will be \
                     missing."
                ),
                warns: true,
            }),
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
/// `App::install_is_detected`), an open project, and no Apply that runs. The active project
/// counts: it may have entries the install doesn't link yet (the page says when it has none).
pub(crate) fn can_apply(app: &App) -> bool {
    app.ws.is_some() && app.install_is_detected() && !app.is_applying()
}

/// Whether the page for the open project is open.
pub(crate) fn is_open(app: &App) -> bool {
    matches!(&app.over, Some(Over::Apply(p)) if matches!(p.source, Source::Project(_)))
}

/// Opens the page for the open project, or closes it when it is open. `opener` gets the focus back.
pub(crate) fn toggle(app: &mut App, opener: egui::Id) {
    if is_open(app) {
        return app.close_over();
    }
    if !can_apply(app) {
        return;
    }
    app.drop_over();
    if !inspector::finish_title(app) {
        return;
    }
    app.refresh_install_state();
    let (Some(install), Some(ws)) = (app.install.as_ref(), app.ws.as_ref()) else {
        return;
    };
    let source = Source::Project(ws.root().to_path_buf());
    open(
        app,
        ApplyPage::new(source, install, app.data_dir.as_deref()),
        Some(opener),
    );
}

/// Opens the page to restore `set`, from Switch back. When its plan can't be built, the page says
/// why.
pub(crate) fn open_restore(app: &mut App, set: LinkSet) {
    if app.is_applying() {
        return;
    }
    let Some(install) = app.install.as_ref() else {
        return;
    };
    let page = ApplyPage::new(Source::Restore(set), install, app.data_dir.as_deref());
    let opener = app.take_focus_before_dialog();
    // A result gives way without its question, which stays owed: the restore asks in the end.
    if app.over.take_if(|o| matches!(o, Over::Apply(_))).is_none() {
        app.drop_over();
    }
    open(app, page, opener);
}

fn open(app: &mut App, mut page: ApplyPage, opener: Option<egui::Id>) {
    if page.checked(app).1 {
        // In a narrow window the list itself: what warns is read before Apply is pressed.
        (page.part, page.column) = (Part::Check, Column::Rows);
    }
    app.open_over(Over::Apply(Box::new(page)), opener);
}

/// The app has another install now: a plan that was not started is not for that one.
pub(crate) fn install_changed(app: &mut App) {
    if matches!(&app.over, Some(Over::Apply(p)) if matches!(p.phase, Phase::Confirm)) {
        app.close_over();
    }
}

/// Takes the result of a plan that ran, once it is there.
pub(crate) fn poll(app: &mut App, ctx: &egui::Context) {
    if let Some(Over::Apply(mut page)) = app.over.take_if(|page| page.is_busy()) {
        page.poll(app, ctx);
        app.over = Some(Over::Apply(page));
    }
}

enum Act {
    Start,
    /// Out of the page.
    Leave,
    /// Out of the result, to the prompt to reload Shell.
    Reload,
    /// The way back, from what was applied before.
    SwitchBack,
    /// To this problem in the text.
    Text(Box<Diagnostic>),
    /// Copy this backup to a folder the user picks, and open the copy.
    CopyBackup(PathBuf),
}

/// The height of the buttons under the columns of a narrow window.
const FOOT: f32 = 56.0;
/// The width of text that has the window for itself.
const TEXT_WIDTH: f32 = 640.0;

impl ApplyPage {
    pub(crate) fn show(mut self: Box<Self>, app: &mut App, ui: &mut egui::Ui) -> Next {
        let act = match &self.phase {
            Phase::Confirm => self.confirm(app, ui),
            Phase::Running { .. } => {
                self.waiting(app, &mut alone(ui));
                None
            }
            Phase::Finished(_) => self.finished(app, &mut alone(ui)),
        };
        match act {
            None => {}
            Some(Act::Start) => self.start(app, ui.ctx()),
            Some(Act::Leave) => return self.leave(app),
            Some(Act::Reload) => {
                reload::open(app);
                return Next::Leave;
            }
            Some(Act::SwitchBack) => switch_back::open(app),
            Some(Act::Text(d)) => {
                swallow_press(ui);
                problems::show_in_text(app, &d);
                return Next::Done;
            }
            Some(Act::CopyBackup(backup)) => {
                self.error = None;
                app.ask(Ask::CopyBackup(backup));
            }
        }
        Next::Stay(Over::Apply(self))
    }

    /// The backup could not be copied to a new project.
    pub(crate) fn copy_failed(&mut self, why: String) {
        self.error = Some(why);
    }

    /// One step back: a narrow window's column before, or out of the page.
    pub(crate) fn back(mut self: Box<Self>, app: &mut App, narrow: bool) -> Next {
        if self.is_running() {
            return Next::Stay(Over::Apply(self));
        }
        let confirming = matches!(self.phase, Phase::Confirm);
        (self.column, self.focus) = match self.column {
            Column::Details if narrow && confirming => (Column::Rows, Some(Focus::Rows)),
            Column::Rows if narrow && confirming => (Column::Parts, Some(Focus::Parts)),
            _ => return self.leave(app),
        };
        Next::Stay(Over::Apply(self))
    }

    fn leave(self: Box<Self>, app: &mut App) -> Next {
        if matches!(
            (&self.phase, &self.source),
            (Phase::Confirm, Source::Restore(_))
        ) {
            // Back to the list the entry was picked from.
            switch_back::open(app);
        }
        if app.dialogs.switch_back.is_none() {
            self.forget(app);
        }
        Next::Leave
    }

    /// The page goes: when it, or one before it, changed the install, the user is asked to reload
    /// Shell.
    pub(crate) fn forget(&self, app: &mut App) {
        reload::open_if_owed(app);
    }

    /// Takes the result of the running plan, once it is there.
    fn poll(&mut self, app: &mut App, ctx: &egui::Context) {
        let Phase::Running {
            rx,
            plan,
            kept_history,
        } = &self.phase
        else {
            return;
        };
        let result = match rx.try_recv() {
            Ok(e) => e,
            Err(TryRecvError::Disconnected) => {
                Elevation::Failed("the elevation thread stopped".into())
            }
            Err(TryRecvError::Empty) => {
                return ctx.request_repaint_after(Duration::from_millis(100));
            }
        };
        let mut outcome = outcome(self.source.noun(), result, plan);
        if let Some(at) = kept_history {
            let text = format!("The damaged link history was kept as {}", at.display());
            outcome.lines.push((text, false));
        }
        app.shell_log.owed |= outcome.ok;
        // The title follows.
        app.refresh_active();
        self.phase = Phase::Finished(outcome);
        self.focus = Some(Focus::Safe);
    }

    /// Whether `focus` is next to get the keyboard focus. Not in the frame of a click on something
    /// else, which would take it away again, and not behind a dialog.
    fn takes_focus(&mut self, ui: &egui::Ui, focus: Focus) -> bool {
        if self.focus != Some(focus) || ui.memory(|m| m.top_modal_layer().is_some()) {
            return false;
        }
        if ui.input(|i| i.pointer.any_click()) {
            ui.ctx().request_repaint();
            return false;
        }
        self.focus = None;
        true
    }

    /// Whether the button that changes nothing gets the focus now: when it is next to, and whenever
    /// nothing else has it, as after a change of the layout.
    fn takes_safe_focus(&mut self, app: &App, ui: &egui::Ui) -> bool {
        let lost = self.focus.is_none()
            && ui.memory(|m| m.focused().is_none())
            && !app.focus_is_coming_back()
            && !egui::Popup::is_any_open(ui.ctx());
        let before = self.focus;
        self.focus = before.or(lost.then_some(Focus::Safe));
        let takes = self.takes_focus(ui, Focus::Safe);
        if !takes {
            // Not later: something else may have the focus then.
            self.focus = before;
        }
        takes
    }

    fn confirm(&mut self, app: &App, ui: &mut egui::Ui) -> Option<Act> {
        let narrow = over::is_narrow(ui.ctx());
        let mut all = ui.max_rect();
        let mut foot = None;
        if narrow {
            let (top, bottom) = all.split_top_bottom_at_y(all.bottom() - FOOT);
            all = top;
            foot = Some(bottom);
        }
        let width = all.width();
        let widths = [
            (width * 0.29 - 45.0).clamp(200.0, 326.0),
            (width * 0.36 - 54.0).clamp(260.0, 406.0),
        ];
        let mut act = None;
        let mut body = ui.new_child(UiBuilder::new().id_salt("columns").max_rect(all));
        over::columns(&mut body, &widths, self.column as usize, |ui, i| match i {
            0 => self.parts(app, ui),
            1 => self.rows(app, ui),
            _ => act = self.details(app, ui, !narrow),
        });
        let Some(foot) = foot else { return act };
        let look = palette(ui.visuals());
        ui.painter().rect_filled(foot, 0.0, look.panel);
        let line = egui::Stroke::new(1.0, look.hairline);
        ui.painter().hline(foot.x_range(), foot.top() + 0.5, line);
        let place = foot.shrink2(vec2(INSET + MARGIN, 10.0));
        let mut ui = ui.new_child(UiBuilder::new().id_salt("foot").max_rect(place));
        self.buttons(app, &mut ui).or(act)
    }

    fn parts(&mut self, app: &App, ui: &mut egui::Ui) {
        over::column_heading(ui, self.source.noun());
        let changes = match &self.plan {
            Ok(plan) if plan.changes_anything() => will_change(plan),
            Ok(_) => "Nothing to change".into(),
            Err(_) => "Not known".into(),
        };
        let abouts = [self.checked(app).0, changes, "Reload Shell".into()];
        let items: Vec<Item> = PARTS
            .iter()
            .zip(&abouts)
            .map(|((_, title), about)| item(title, about))
            .collect();
        let chosen = PARTS.iter().position(|(part, _)| *part == self.part);
        let focus = self.takes_focus(ui, Focus::Parts);
        let did = over::list(ui, "Parts", &items, chosen, focus);
        if let Some(i) = did.chosen {
            self.part = PARTS[i].0;
            ui.ctx().request_repaint();
        }
        self.go_on(ui, did.click || did.enter, Column::Rows, Focus::Rows);
    }

    /// To the next column, in a narrow window.
    fn go_on(&mut self, ui: &egui::Ui, go_on: bool, to: Column, focus: Focus) {
        if go_on && over::is_narrow(ui.ctx()) {
            (self.column, self.focus) = (to, Some(focus));
            ui.ctx().request_repaint();
        }
    }

    /// The list of the chosen part.
    fn rows(&mut self, app: &App, ui: &mut egui::Ui) {
        let focus = self.takes_focus(ui, Focus::Rows);
        let did = match self.part {
            Part::Check => {
                over::column_heading(ui, "What was checked");
                let rows = self.checks(app);
                let chosen = self.chosen_check(app, &rows);
                let did = over::list_of(ui, "Checks", rows.len(), true, chosen, focus, |ui, at| {
                    let is_chosen = chosen == Some(at.index);
                    if let Check::Problem(i) = rows[at.index] {
                        return problems::row(app, ui, at, &self.problems(app)[i], is_chosen);
                    }
                    let (title, about) = self.check_title(app, rows[at.index]);
                    over::row(ui, at, &item(&title, &about), is_chosen, Sense::CLICK)
                });
                self.check = did.chosen.map(|i| rows[i]).or(self.check);
                did
            }
            Part::Changes => {
                over::column_heading(
                    ui,
                    &match &self.plan {
                        Ok(plan) if plan.changes_anything() => will_change(plan),
                        _ => "Entries of the install".into(),
                    },
                );
                let steps = self.steps();
                let abouts: Vec<String> = steps.iter().map(|s| self.in_short(s)).collect();
                let mut items: Vec<Item> = steps
                    .iter()
                    .zip(&abouts)
                    .map(|(step, about)| item(&step.name, about))
                    .collect();
                // Below the changes, when there are any.
                let stay = steps.iter().position(|s| s.action == Action::Keep);
                if let Some(first) = stay.filter(|i| *i > 0) {
                    items[first].heading = Some("Stay as they are");
                }
                let chosen = self.chosen_step(&steps);
                let did = over::list(ui, "Entries", &items, chosen, focus);
                if let Some(name) = did.chosen.map(|i| steps[i].name.clone()) {
                    self.entry = Some(name);
                }
                did
            }
            Part::After => {
                over::column_heading(ui, "What comes after");
                let rows = self.afterwards();
                let items: Vec<Item> = rows
                    .iter()
                    .map(|row| match row {
                        After::Reload => item("Reload Shell", "Until then it shows the old menu"),
                        After::Save => item("Save", "Shell reads the saved files of the project"),
                        After::Backup => item("Backup folder", "Keeps the real files and folders"),
                        After::SwitchBack => item("Switch back", "Puts the install back"),
                    })
                    .collect();
                let chosen = position(&rows, self.after);
                let did = over::list(ui, "Afterwards", &items, chosen, focus);
                self.after = did.chosen.map(|i| rows[i]).or(self.after);
                did
            }
        };
        if did.chosen.is_some() {
            ui.ctx().request_repaint();
        }
        self.go_on(ui, did.click || did.enter, Column::Details, Focus::Safe);
    }

    fn chosen_step(&self, steps: &[&Step]) -> Option<usize> {
        let named = steps
            .iter()
            .position(|s| Some(&s.name) == self.entry.as_ref());
        named.or((!steps.is_empty()).then_some(0))
    }

    /// The row of a check that is no problem of the project.
    fn check_title(&self, app: &App, check: Check) -> (String, String) {
        let noun = self.source.noun();
        let (title, about): (&str, String) = match check {
            Check::Refused => return (format!("{noun} can't start"), "Nothing is changed".into()),
            Check::Unsaved => {
                let files = plural(self.unsaved(app), "file", "files");
                let saved = match self.save_first {
                    true => "saved first",
                    false => "not saved first",
                };
                ("Unsaved changes", format!("{files}, {saved}"))
            }
            Check::OtherConfig => (
                "Shell reads another file",
                "The links won't take effect".into(),
            ),
            Check::Unconfirmed => (
                "The install folder isn't confirmed",
                "Not named in the registry".into(),
            ),
            Check::Note(i) => {
                let note = &self.notes[i];
                return (note.title.clone(), note.text.clone());
            }
            Check::Problems | Check::Problem(_) => {
                let about = match counts(self.problems(app)) {
                    (0, 0) => "None".into(),
                    (errors, warnings) => format!(
                        "{}, {}",
                        plural(errors, "error", "errors"),
                        plural(warnings, "warning", "warnings")
                    ),
                };
                ("Errors and warnings", about)
            }
        };
        (title.into(), about)
    }

    /// The explanation of the chosen row; with `buttons` under it.
    fn details(&mut self, app: &App, ui: &mut egui::Ui, buttons: bool) -> Option<Act> {
        let steps = self.steps();
        let step = self.chosen_step(&steps).map(|i| steps[i].clone());
        let check = {
            let rows = self.checks(app);
            self.chosen_check(app, &rows).map(|i| rows[i])
        };
        let heading = match (self.part, &step, check) {
            (Part::Check, _, Some(Check::Problem(i))) => match self.problems(app)[i].severity {
                Severity::Error => "Error".into(),
                Severity::Warning => "Warning".into(),
                Severity::Info => "To know".into(),
            },
            (Part::Check, _, Some(check)) => self.check_title(app, check).0,
            (Part::Changes, Some(step), _) => step.name.clone(),
            (Part::After, ..) => match self.chosen_after() {
                After::Reload => "Reload Shell",
                After::Save => "Save",
                After::Backup => "Backup folder",
                After::SwitchBack => "Switch back",
            }
            .into(),
            _ => self.source.noun().into(),
        };
        let mut place = ui.max_rect().shrink2(vec2(INSET + MARGIN, 0.0));
        place.min.y += 14.0;
        place.max.y -= if buttons { 16.0 } else { 0.0 };
        let mut ui = ui.new_child(UiBuilder::new().id_salt("inside").max_rect(place));
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        let content = |ui: &mut egui::Ui, page: &mut Self| {
            // The scroll bar has room of its own.
            ui.set_max_width(ui.available_width() - 8.0);
            ui.label(shown(ui, RichText::new(&heading).heading()));
            let mut act = None;
            if let Err(e) = &page.plan {
                page_error(ui, "apply_plan_error", e);
            }
            if let Some(e) = &page.error {
                page_error(ui, "apply_error", e);
            }
            match page.part {
                Part::Check => act = check.and_then(|check| page.check_details(app, ui, check)),
                Part::Changes => page.change_details(app, ui, step.as_ref()),
                Part::After => page.after_details(ui),
            }
            ui.add_space(4.0);
            if let Some(install) = &app.install {
                muted(ui, page.what_it_does(install));
            }
            muted(
                ui,
                "You can switch back later. Windows asks for administrator rights.",
            );
            act
        };
        if !buttons {
            let scroll = egui::ScrollArea::vertical().id_salt("apply_details");
            let scroll = scroll.auto_shrink(false);
            return scroll.show(&mut ui, |ui| content(ui, self)).inner;
        }
        let act = over::above_buttons(&mut ui, "apply_details", |ui| content(ui, self));
        self.buttons(app, &mut ui).or(act)
    }

    fn chosen_after(&self) -> After {
        let rows = self.afterwards();
        position(&rows, self.after).map_or(After::Reload, |i| rows[i])
    }

    /// Which folders it is about.
    fn what_it_does(&self, install: &Install) -> String {
        match &self.source {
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
        }
    }

    fn check_details(&mut self, app: &App, ui: &mut egui::Ui, check: Check) -> Option<Act> {
        let look = palette(ui.visuals());
        match check {
            // What `details` says first.
            Check::Refused => {}
            Check::Unsaved => {
                let files = plural(self.unsaved(app), "file", "files");
                ui.colored_label(
                    look.sometimes,
                    format!("Unsaved changes in {files}; Shell will read the saved versions"),
                );
                ui.checkbox(&mut self.save_first, "Save all first");
            }
            Check::OtherConfig => {
                let file = app.install.as_ref()?.config_override.as_ref()?;
                let text = format!(
                    "The registry config value points at {}; Shell reads that file, so these links won't take effect",
                    file.display()
                );
                ui.label(shown(ui, RichText::new(text).color(look.sometimes)));
            }
            Check::Unconfirmed => {
                let text = format!(
                    "Install folder: {} (not confirmed by the registry)",
                    app.install.as_ref()?.dir.display()
                );
                ui.label(shown(ui, RichText::new(text).color(look.sometimes)));
            }
            Check::Note(i) => {
                let note = &self.notes[i];
                let color = if note.warns {
                    look.sometimes
                } else {
                    look.text
                };
                ui.label(shown(ui, RichText::new(&note.text).color(color)));
            }
            Check::Problems => {
                let (errors, warnings) = counts(self.problems(app));
                let number = plural(warnings, "warning", "warnings");
                match (errors, warnings) {
                    (0, 0) => ui.label("This project has no errors or warnings"),
                    (0, _) => ui.label(format!("This project has no errors and {number}")),
                    _ => ui.colored_label(
                        look.danger,
                        format!(
                            "This project has {} and {number}; Shell may fail to load it",
                            plural(errors, "error", "errors")
                        ),
                    ),
                };
            }
            Check::Problem(i) => {
                let d = &self.problems(app)[i];
                let (title, about) = problems::said(app, d);
                ui.label(shown(ui, title));
                muted(ui, about);
                if ui.button("Show it in Text").clicked() {
                    return Some(Act::Text(Box::new(d.clone())));
                }
            }
        }
        None
    }

    fn change_details(&mut self, app: &App, ui: &mut egui::Ui, step: Option<&Step>) {
        let Ok(plan) = &self.plan else { return };
        let mut toggled = None;
        if !plan.changes_anything() {
            ui.label(match self.source {
                Source::Project(_) => {
                    "Nothing to change: the install already links to this project"
                }
                Source::Restore(_) => "Nothing to change: the install is already as it was then",
            });
        }
        if let Some(step) = step {
            let removable = self.removable.contains(&step.name);
            ui.label(shown(ui, self.in_full(step, removable)));
            let line = |ui: &mut egui::Ui, what: &str, text: String| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_min_width(40.0);
                        muted(ui, what);
                    });
                    // The arrow stays with its path.
                    let text = text.replacen("→ ", "→\u{a0}", 1);
                    ui.add(Label::new(shown(ui, text)).wrap());
                });
            };
            line(ui, "Now", step.expect.to_string());
            line(ui, "After", after_text(plan, step));
            if removable {
                let mut ticked = step.action == Action::Unlink;
                let tick = ui.checkbox(&mut ticked, "remove link (target kept)");
                toggled = tick.changed().then(|| step.name.clone());
            }
        }
        if plan.moves_real_entries() {
            ui.add_space(4.0);
            muted(ui, kept_in_backup(plan));
        }
        if let (Some(name), Some(install)) = (toggled, &app.install) {
            if !self.remove.remove(&name) {
                self.remove.insert(name);
            }
            self.refresh(install, app.data_dir.as_deref());
            ui.ctx().request_repaint();
        }
    }

    fn after_details(&self, ui: &mut egui::Ui) {
        let text = match (self.chosen_after(), &self.plan) {
            (After::Reload, _) => {
                "Shell reads the config when it loads. You are asked to reload it: Ctrl+right-click, \
                 or restart Explorer."
                    .into()
            }
            (After::Save, _) => {
                "The install then links to your project, so later changes don't need Apply: saving \
                 and reloading Shell is enough. New files and folders beside shell.nss do."
                    .into()
            }
            (After::Backup, Ok(plan)) => kept_in_backup(plan),
            (After::Backup, Err(_)) => return,
            (After::SwitchBack, _) => {
                "Before anything changes, the links the install has now are written down. \
                 Switch back lists them, and can put them back."
                    .into()
            }
        };
        ui.label(text);
    }

    /// What the entry is and becomes, for its row.
    fn in_short(&self, step: &Step) -> String {
        let now = match step.expect {
            Expect::RealFile => "Real file",
            Expect::RealDir => "Real folder",
            Expect::Link(_) => "Link",
            Expect::Missing => "Not there",
        };
        match (&step.action, &self.source) {
            (Action::Link { .. }, Source::Project(_)) => {
                format!("{now}, then link to your project")
            }
            (Action::Link { .. }, Source::Restore(_)) => match step.expect {
                Expect::Link(_) => format!("{now}, then another link"),
                _ => format!("{now}, then a link"),
            },
            (Action::Unlink, _) => format!("{now}, then nothing"),
            (Action::PutBack { dir, .. }, _) => {
                let what = if *dir { "folder" } else { "file" };
                format!("{now}, then the earlier real {what}")
            }
            (Action::Keep, _) => match step.expect {
                Expect::Missing => now.into(),
                _ => format!("{now}, stays"),
            },
        }
    }

    /// The same in sentences.
    fn in_full(&self, step: &Step, removable: bool) -> String {
        let link = match self.source {
            Source::Project(_) => "a link to your project",
            Source::Restore(_) => "the earlier link",
        };
        let only_stays = |plan: &RelinkPlan| {
            let state = entry_state(&plan.install_dir.join(&step.name));
            matches!(step.expect, Expect::Link(_)) && !can_be_made_again(&step.name, &state)
        };
        let now = match step.expect {
            Expect::RealFile => "Now a real file.",
            Expect::RealDir => "Now a real folder.",
            Expect::Link(_) => "Now a link.",
            Expect::Missing => "Not there now.",
        };
        let then = match (&step.action, &step.expect) {
            (Action::Link { .. }, Expect::RealFile | Expect::RealDir) => {
                format!("It moves to the backup folder first, and {link} takes its place.")
            }
            (Action::Link { .. }, Expect::Link(_)) => format!("It is replaced by {link}."),
            (Action::Link { .. }, Expect::Missing) => format!("It becomes {link}."),
            (Action::Unlink, _) => "The link is removed; what it leads to is kept.".into(),
            (Action::PutBack { .. }, Expect::Link(_)) => {
                "The link is removed, and the real one moves back from its backup.".into()
            }
            (Action::PutBack { .. }, _) => "The real one moves back from its backup.".into(),
            (Action::Keep, Expect::Missing) => match self.source {
                Source::Project(_) => {
                    return "Not there now. Your project has nothing of this name either, so there \
                            is nothing to link."
                        .into();
                }
                Source::Restore(_) => "It stays that way.".into(),
            },
            (Action::Keep, _) if removable => {
                "It stays: your project has nothing of this name. You can have it removed.".into()
            }
            (Action::Keep, _) if self.plan.as_ref().is_ok_and(only_stays) => {
                "It stays: the app never makes such a link, so it could not be put back.".into()
            }
            (Action::Keep, _) => "It stays as it is.".into(),
        };
        format!("{now} {then}")
    }

    /// The buttons that end the question, the same ones with every row.
    fn buttons(&mut self, app: &App, ui: &mut egui::Ui) -> Option<Act> {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = INSET;
            let why_not = match &self.plan {
                Err(why) => Some(why.as_str()),
                Ok(plan) if !plan.changes_anything() => Some("There is nothing to change"),
                Ok(_) => None,
            };
            let text = format!("{} (administrator)", self.source.noun());
            let start = over::main_button(ui, &text, why_not).clicked();
            let cancel = ui.add(flat("Cancel"));
            if self.takes_safe_focus(app, ui) {
                cancel.request_focus();
            }
            let back = matches!(self.source, Source::Project(_)) && {
                let can = switch_back::can_open(app);
                ui.add_enabled(can, flat("Switch back…")).clicked()
            };
            match () {
                () if start => Some(Act::Start),
                () if cancel.clicked() => Some(Act::Leave),
                () if back => Some(Act::SwitchBack),
                () => None,
            }
        })
        .inner
    }

    fn waiting(&self, app: &App, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(16.0));
            ui.label("Waiting for the administrator prompt and the helper…");
        });
        if let Some(install) = &app.install {
            muted(ui, self.what_it_does(install));
        }
        muted(ui, "The rest of the window is off until it is done.");
    }

    fn finished(&mut self, app: &App, ui: &mut egui::Ui) -> Option<Act> {
        let Phase::Finished(outcome) = &self.phase else {
            return None;
        };
        let ok = outcome.ok;
        let act = over::above_buttons(ui, "apply_outcome", |ui| {
            let danger = palette(ui.visuals()).danger;
            if let Some(e) = &self.error {
                page_error(ui, "apply_error", e);
            }
            for (i, (line, bad)) in outcome.lines.iter().enumerate() {
                let label = |ui: &mut egui::Ui| match bad {
                    true => ui.label(shown(ui, RichText::new(line).color(danger))),
                    false => ui.label(shown(ui, line)),
                };
                // The first one says how it went; the others are there to be read.
                match i {
                    0 => announced(ui, "apply_outcome", Live::Assertive, label),
                    _ => label(ui),
                };
            }
            if ok {
                muted(ui, "Shell shows the change once it is reloaded.");
            }
            let dir = outcome.backup.as_ref()?;
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Copy the backup's path").clicked() {
                    ui.ctx().copy_text(dir.display().to_string());
                }
                let copy =
                    outcome.is_project && ui.button("Copy the backup to a new project…").clicked();
                copy.then(|| Act::CopyBackup(dir.clone()))
            })
            .inner
        });
        let done = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = INSET;
            // Closing asks the same, but only when nobody was asked since the change.
            let reload = ok && over::main_button(ui, "Reload Shell…", None).clicked();
            let close = ui.button("Close");
            if self.takes_safe_focus(app, ui) {
                close.request_focus();
            }
            let back = ui.add_enabled(switch_back::can_open(app), flat("Switch back…"));
            match () {
                () if reload => Some(Act::Reload),
                () if close.clicked() => Some(Act::Leave),
                () if back.clicked() => Some(Act::SwitchBack),
                () => None,
            }
        });
        done.inner.or(act)
    }

    /// Runs the plan that is shown, or says why not.
    fn start(&mut self, app: &mut App, ctx: &egui::Context) {
        match self.run(app, ctx) {
            Ok(phase) => {
                self.error = None;
                self.phase = phase;
            }
            Err(e) => {
                self.error = Some(e);
                // Where it is said.
                self.column = Column::Details;
            }
        }
        ctx.request_repaint();
    }

    /// Saves (Apply, when asked), checks that the plan is still the one shown, records the install's
    /// entries in the history, writes the plan file, and starts the elevator on a background thread.
    /// Any failure stops before elevating; the error says so.
    fn run(&mut self, app: &mut App, ctx: &egui::Context) -> Result<Phase, String> {
        let install = app
            .install
            .clone()
            .ok_or(format!("No Shell install was found{UNCHANGED}"))?;
        let data_dir = app.data_dir.clone().ok_or_else(no_data_dir)?;
        if let Source::Project(_) = self.source
            && self.save_first
            && app.dirty_count() > 0
            && !app.save_all()
        {
            let why = app.save_error().unwrap_or("Could not save".into());
            return Err(format!("{why}{UNCHANGED}"));
        }
        // The user confirmed what the page shows: nothing else runs.
        let confirmed = self.plan.clone();
        self.refresh(&install, Some(&data_dir));
        if self.plan != confirmed {
            self.part = Part::Changes;
            return Err(format!(
                "The install or the project changed since this list was made. The list is up to date \
                 now: check it, then press {} again{UNCHANGED}",
                self.source.noun()
            ));
        }
        let plan = confirmed?;
        // The way back is recorded before anything changes.
        let restoring = match &self.source {
            Source::Restore(set) => Some(set),
            Source::Project(_) => None,
        };
        let before = LinkSet::before(&plan, self.now);
        let kept_history = history::record(&data_dir, before, restoring)
            .map_err(|e| format!("Could not record the link history: {e}{UNCHANGED}"))?;
        let plan_file = write_plan(&data_dir, &plan, self.now)
            .map_err(|e| format!("Could not write the plan: {e}{UNCHANGED}"))?;
        let (tx, rx) = mpsc::channel();
        let elevator = Arc::clone(&app.elevator);
        let owner = app.owner_window;
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = elevator.relink(&plan_file, owner);
            remove_plan(&plan_file.path);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        Ok(Phase::Running {
            rx,
            plan,
            kept_history,
        })
    }
}

/// The place of what is chosen of `rows`: what was, when it is still there, else the first.
fn position<T: PartialEq>(rows: &[T], chosen: Option<T>) -> Option<usize> {
    let there = chosen.and_then(|c| rows.iter().position(|row| *row == c));
    there.or((!rows.is_empty()).then_some(0))
}

fn item<'a>(title: &'a str, about: &'a str) -> Item<'a> {
    Item {
        title,
        name: title.into(),
        description: about.into(),
        about: Some(about),
        ..Item::default()
    }
}

/// The whole page as one text.
fn alone(ui: &mut egui::Ui) -> egui::Ui {
    let all = ui.max_rect();
    ui.painter()
        .rect_filled(all, 0.0, palette(ui.visuals()).panel);
    let mut place = all.shrink2(vec2(INSET + MARGIN, 16.0));
    place.max.x = place.max.x.min(place.left() + TEXT_WIDTH);
    let mut ui = ui.new_child(UiBuilder::new().id_salt("alone").max_rect(place));
    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
    ui
}

fn muted(ui: &mut egui::Ui, text: impl Into<String>) {
    let color = palette(ui.visuals()).muted;
    ui.add(Label::new(shown(ui, RichText::new(text).color(color))).wrap());
}

/// "3 entries will change"
fn will_change(plan: &RelinkPlan) -> String {
    let changes = plan.steps.iter().filter(|s| s.action != Action::Keep);
    format!(
        "{} will change",
        plural(changes.count(), "entry", "entries")
    )
}

fn kept_in_backup(plan: &RelinkPlan) -> String {
    format!(
        "Real files and folders are kept: they move to {} first. Switch back can move them back.",
        plan.backup_dir.display()
    )
}

/// Copies the backup to `dest` (empty, or not there yet) as a project the user can edit. The
/// backup itself keeps the permissions its entries had in the install, normally read-only for
/// the user; a copy made here, not as administrator, takes the folder's.
pub(crate) fn copy_backup(
    backup: &Path,
    dest: &Path,
    progress: &Progress,
) -> io::Result<CopyReport> {
    let report = copy_project(backup, dest, progress)?;
    for file in &report.files {
        let file = dest.join(file);
        let mut permissions = std::fs::metadata(&file)?.permissions();
        if permissions.readonly() {
            // The read-only attribute is copied along.
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            std::fs::set_permissions(&file, permissions)?;
        }
    }
    Ok(report)
}

/// What the entry becomes, as the page says it.
fn after_text(plan: &RelinkPlan, step: &Step) -> String {
    match &step.action {
        Action::Link { target, .. } => format!("→ {}", state::shown(target).display()),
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

/// The outcome of running `plan` as the page shows it. Whatever the helper said, it names the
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
                "Applied, but the helper left no report of what it changed".to_string(),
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
        let copied = copy_backup(&backup, &dest, &Progress::default());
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
