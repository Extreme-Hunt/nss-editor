//! The Apply dialog (with a fake elevator: nothing is ever elevated) and the `--relink` helper
//! (against tempdir installs; never the real one, never the registry).
#![cfg(windows)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use common::{H, click_in_list, copy_dir, harness_for, list_rows, make_junction};
use eframe::egui::accesskit::{Live, Role, Toggled};
use eframe::egui::{Key, Modifiers, ViewportCommand, ViewportEvent, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Tab};
use nss_editor::install::{
    Elevate, Elevation, ExecReport, FakeLinks, FoundBy, Install, LinkOps, PlanFile, RealLinks,
    RelinkPlan, build_plan, build_restore_plan, entry_state, execute, history, plan_hash,
    relink_helper, result_path, write_plan as write_plan_file,
};
use nss_model::diagnostics::Severity;

// The fake elevator ------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Script {
    /// UAC declined.
    Cancel,
    /// Runs the plan on a fake copy of the install whose second change fails.
    FailSecondChange,
    /// Waits until `Seen::release` is set, then cancels.
    Block,
    /// Exits 0 without a report.
    NoReport,
    /// Moves the real `shell.nss` to the backup, then dies.
    DieMidway,
}

/// What the fake saw when it was called.
#[derive(Default)]
struct Seen {
    calls: usize,
    /// The number of history sets on disk at the moment of the call.
    history_at_call: Option<usize>,
    /// The plan it was given was in the data folder.
    plan_at_call: bool,
    /// The UAC prompt's owner window it was given.
    owner: Option<isize>,
    /// Lets a `Block` script finish.
    release: bool,
}

struct FakeElevate {
    script: Script,
    data_dir: PathBuf,
    seen: Arc<Mutex<Seen>>,
}

impl Elevate for FakeElevate {
    fn relink(&self, plan: &PlanFile, owner: Option<isize>) -> Elevation {
        {
            let mut seen = self.seen.lock().unwrap();
            seen.calls += 1;
            seen.history_at_call = Some(history::load(&self.data_dir).unwrap().len());
            seen.owner = owner;
            seen.plan_at_call =
                plan.path.is_file() && plan.path.starts_with(self.data_dir.join("plans"));
        }
        match self.script {
            Script::Cancel => Elevation::Cancelled,
            Script::NoReport => Elevation::Applied,
            Script::DieMidway => {
                let text = std::fs::read_to_string(&plan.path).unwrap();
                let plan: RelinkPlan = serde_json::from_str(&text).unwrap();
                std::fs::create_dir_all(&plan.backup_dir).unwrap();
                std::fs::rename(
                    plan.install_dir.join("shell.nss"),
                    plan.backup_dir.join("shell.nss"),
                )
                .unwrap();
                Elevation::Failed("the helper died".into())
            }
            Script::Block => {
                for _ in 0..1000 {
                    if self.seen.lock().unwrap().release {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Elevation::Cancelled
            }
            Script::FailSecondChange => {
                let text = std::fs::read_to_string(&plan.path).unwrap();
                let plan: RelinkPlan = serde_json::from_str(&text).unwrap();
                // The fake install mirrors the real tempdir install, which stays untouched.
                let fake = FakeLinks::new();
                for step in &plan.steps {
                    let p = plan.install_dir.join(&step.name);
                    match entry_state(&p) {
                        nss_editor::install::EntryState::Link { target, dir } => {
                            fake.link(&p, &target, dir)
                        }
                        nss_editor::install::EntryState::RealFile => fake.file(&p, b"real"),
                        nss_editor::install::EntryState::RealDir => fake.dir(&p),
                        nss_editor::install::EntryState::Missing => {}
                    }
                }
                let changes: Vec<usize> = plan
                    .steps
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.action != nss_editor::install::Action::Keep)
                    .map(|(i, _)| i)
                    .collect();
                fake.fail_at(changes[1]);
                Elevation::Done(execute(&plan, &fake))
            }
        }
    }

    fn restart_explorer(&self, _: &Path, _: Option<isize>) -> std::io::Result<()> {
        unreachable!("the Apply tests never restart Explorer")
    }
}

// Fixtures ---------------------------------------------------------------------------------

/// A fake install: `shell.dll`, a real `shell.nss`, `imports` linked (a junction) to an old
/// folder, and `extras`, a junction the project lacks. `themes` and `scripts` are missing.
struct Setup {
    _tds: Vec<tempfile::TempDir>,
    project: PathBuf,
    inst: PathBuf,
    data: PathBuf,
    seen: Arc<Mutex<Seen>>,
    h: H,
}

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user")
}

fn fake_install(root: &Path) -> PathBuf {
    let inst = root.join("inst");
    std::fs::create_dir_all(&inst).unwrap();
    std::fs::write(inst.join("shell.dll"), "dll").unwrap();
    std::fs::write(inst.join("shell.nss"), "real").unwrap();
    let old = root.join("old_imports");
    std::fs::create_dir_all(&old).unwrap();
    std::fs::write(old.join("a.nss"), "// a\n").unwrap();
    assert!(make_junction(&old, &inst.join("imports")));
    let extras = root.join("extras_target");
    std::fs::create_dir_all(&extras).unwrap();
    assert!(make_junction(&extras, &inst.join("extras")));
    inst
}

struct Options {
    found_by: FoundBy,
    config_override: Option<PathBuf>,
    data_dir: bool,
    install: bool,
    script: Script,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            found_by: FoundBy::Registry,
            config_override: None,
            data_dir: true,
            install: true,
            script: Script::Cancel,
        }
    }
}

fn setup_with(project_files: Option<&[(&str, &str)]>, opts: Options) -> Setup {
    let project_td = tempfile::tempdir().unwrap();
    let project = project_td.path().to_path_buf();
    match project_files {
        None => copy_dir(&fixture_dir(), &project),
        Some(files) => {
            for (rel, text) in files {
                std::fs::write(project.join(rel), text).unwrap();
            }
        }
    }
    let inst_td = tempfile::tempdir().unwrap();
    let inst = fake_install(inst_td.path());
    let data_td = tempfile::tempdir().unwrap();
    let data = data_td.path().join("nss-editor");
    let seen = Arc::new(Mutex::new(Seen::default()));
    let helper_finds = Install {
        dir: inst.clone(),
        found_by: FoundBy::Registry,
        config_override: None,
    };
    let mut app = App::new(Some(project.clone()), None)
        .with_helper_detector(move || Some(helper_finds.clone()))
        .with_install(opts.install.then(|| Install {
            dir: inst.clone(),
            found_by: opts.found_by,
            config_override: opts.config_override.clone(),
        }))
        .with_elevator(Box::new(FakeElevate {
            script: opts.script,
            data_dir: data.clone(),
            seen: seen.clone(),
        }));
    if opts.data_dir {
        app = app.with_data_dir(data.clone());
    }
    let h = harness_for(app);
    Setup {
        _tds: vec![project_td, inst_td, data_td],
        project,
        inst,
        data,
        seen,
        h,
    }
}

fn setup(opts: Options) -> Setup {
    setup_with(None, opts)
}

fn open_apply(h: &mut H) {
    h.get_by_label("Apply…").click();
    h.run();
}

/// Shows a part of the page: Check, Changes or After.
fn part(h: &mut H, name: &str) {
    click_in_list(h, "Parts", name);
}

/// Shows what happens to the install's entry `name`.
fn entry(h: &mut H, name: &str) {
    part(h, "Changes");
    click_in_list(h, "Entries", name);
}

/// How many entries the page says this of, one after the other.
fn entries_with(h: &mut H, text: &str) -> usize {
    part(h, "Changes");
    let names = list_rows(h, "Entries").into_iter().map(|(name, _)| name);
    let names: Vec<String> = names.collect();
    let mut says = |name: &String| {
        click_in_list(h, "Entries", name);
        h.query_all_by_label_contains(text).next().is_some()
    };
    names.iter().filter(|n| says(n)).count()
}

/// Whether the page of Apply is open.
fn page_is_open(h: &H) -> bool {
    h.query_all_by_label("Apply project").next().is_some()
}

fn apply_button_disabled(h: &H) -> bool {
    h.get_by_label("Apply…").accesskit_node().is_disabled()
}

/// Steps frames until a label containing `text` shows (the elevator runs on a thread).
fn wait_for(h: &mut H, text: &str) {
    for _ in 0..500 {
        h.step();
        if h.query_by_label_contains(text).is_some() {
            // The dialog is centred for its new size (a spinner never settles).
            let _ = h.run_ok();
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("{text:?} never showed");
}

/// Every install entry with its state.
fn install_snapshot(inst: &Path) -> BTreeMap<String, String> {
    std::fs::read_dir(inst)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            (
                e.file_name().to_string_lossy().into_owned(),
                format!("{:?}", entry_state(&e.path())),
            )
        })
        .collect()
}

fn link_target(p: &Path) -> PathBuf {
    match entry_state(p) {
        nss_editor::install::EntryState::Link { target, .. } => target,
        other => panic!("{} is {other:?}", p.display()),
    }
}

// The dialog -------------------------------------------------------------------------------

#[test]
fn apply_dialog_lists_entries() {
    let mut s = setup(Options::default());
    open_apply(&mut s.h);
    let h = &mut s.h;

    // Current states: a link, a real file, missing.
    entry(h, "imports");
    let old = link_target(&s.inst.join("imports"));
    h.get_by_label(&format!("→\u{a0}{}", old.display()));
    // New states.
    h.get_by_label(&format!("→\u{a0}{}", s.project.join("imports").display()));
    entry(h, "shell.nss");
    h.get_by_label("real file");
    h.get_by_label(&format!("→\u{a0}{}", s.project.join("shell.nss").display()));
    // The real file goes to the backup first.
    h.get_by_label_contains("moves to the backup folder first");
    for name in ["themes", "scripts"] {
        entry(h, name);
        h.get_by_label("missing");
    }
    h.get_by_label("unchanged");
    entry(h, "extras");
    h.get_by_label("unchanged");
    let backups = s.data.join("backups");
    h.get_by_label_contains(&format!("they move to {}", backups.display()));
    // The extra install link: a checkbox, unticked.
    let cb = h.get_by_label("remove link (target kept)");
    assert_eq!(cb.accesskit_node().toggled(), Some(Toggled::False));
    cb.click();
    h.run();
    h.get_by_label("link removed");
    h.get_by_label("Apply (administrator)");
    h.get_by_label("Cancel").click();
    h.run();
    assert!(h.query_by_label("Apply (administrator)").is_none());
    assert_eq!(s.seen.lock().unwrap().calls, 0);
}

/// "Switch back" could not make such a link again.
#[test]
fn a_link_the_app_never_makes_is_not_offered_for_removal() {
    let mut s = setup(Options::default());
    let local = s.inst.join("x.local");
    assert!(make_junction(&s.project.join("imports"), &local));
    open_apply(&mut s.h);
    entry(&mut s.h, "extras");
    s.h.get_by_label("remove link (target kept)");
    entry(&mut s.h, "x.local");
    let tick = s.h.query_by_label("remove link (target kept)");
    assert!(tick.is_none());
    s.h.get_by_label_contains("could not be put back");
}

#[test]
fn apply_records_history_first() {
    let mut s = setup(Options {
        script: Script::FailSecondChange,
        ..Options::default()
    });
    let before = install_snapshot(&s.inst);
    let imports_target = link_target(&s.inst.join("imports"));
    let extras_target = link_target(&s.inst.join("extras"));
    open_apply(&mut s.h);
    s.h.get_by_label("Apply (administrator)").click();
    wait_for(&mut s.h, "rolled back");

    // Recorded before the elevator was called.
    let seen = s.seen.lock().unwrap();
    assert_eq!(seen.calls, 1);
    assert_eq!(seen.history_at_call, Some(1));
    assert!(seen.plan_at_call);
    let sets = history::load(&s.data).unwrap();
    assert_eq!(sets.len(), 1);
    let set = &sets[0];
    assert_eq!(set.install_dir, s.inst);
    let expected: BTreeMap<String, Option<PathBuf>> = [
        ("extras", Some(extras_target)),
        ("imports", Some(imports_target)),
        ("scripts", None),
        ("shell.nss", None),
        ("themes", None),
    ]
    .into_iter()
    .map(|(n, t)| (n.to_string(), t))
    .collect();
    assert_eq!(set.links, expected);
    // The failed step is named; the plan is of no use any more.
    s.h.get_by_label_contains("shell.nss failed");
    assert_eq!(
        std::fs::read_dir(s.data.join("plans")).unwrap().count(),
        0,
        "the plan file"
    );
    assert_eq!(install_snapshot(&s.inst), before);
    // Not active: nothing changed.
    assert!(!s.h.state().window_title().contains("(active)"));
}

#[test]
fn apply_cancelled_changes_nothing() {
    let mut s = setup(Options::default());
    let before = install_snapshot(&s.inst);
    open_apply(&mut s.h);
    s.h.get_by_label("Apply (administrator)").click();
    wait_for(&mut s.h, "Apply cancelled; the install was not changed");
    // A screen reader says it once, and at once.
    let said = common::live(&s.h);
    let texts: Vec<_> = said.iter().map(|(_, how, text)| (*how, &**text)).collect();
    let outcome = "Apply cancelled; the install was not changed";
    assert_eq!(texts, [(Live::Assertive, outcome)]);
    s.h.run();
    assert_eq!(common::live(&s.h), said);
    assert_eq!(install_snapshot(&s.inst), before);
    assert_eq!(s.seen.lock().unwrap().calls, 1);
    // A harness has no window: no owner for the UAC prompt.
    assert_eq!(s.seen.lock().unwrap().owner, None);
    // Closing it leaves Apply available again.
    s.h.get_by_label("Close").click();
    s.h.run();
    assert!(!apply_button_disabled(&s.h));
}

#[test]
fn closing_the_window_waits_for_a_running_apply() {
    let mut s = setup(Options {
        script: Script::Block,
        ..Options::default()
    });
    open_apply(&mut s.h);
    s.h.get_by_label("Apply (administrator)").click();
    wait_for(&mut s.h, "Waiting for the administrator prompt");
    common::request_close(&mut s.h);
    assert!(common::sent_commands(&s.h).contains(&ViewportCommand::CancelClose));
    s.h.step();
    assert!(common::status_text(&s.h).contains("Apply is still running"));

    s.seen.lock().unwrap().release = true;
    wait_for(&mut s.h, "Apply cancelled; the install was not changed");
    // Once it has finished, a close goes through.
    s.h.get_by_label("Close").click();
    s.h.run();
    common::request_close(&mut s.h);
    assert!(!common::sent_commands(&s.h).contains(&ViewportCommand::CancelClose));
}

/// eframe runs no more than `App::logic` then.
#[test]
fn closing_the_minimised_window_waits_for_a_running_apply() {
    let mut s = setup(Options {
        script: Script::Block,
        ..Options::default()
    });
    open_apply(&mut s.h);
    s.h.get_by_label("Apply (administrator)").click();
    wait_for(&mut s.h, "Waiting for the administrator prompt");
    common::close_minimised(&mut s.h);
    s.h.step();
    assert!(common::status_text(&s.h).contains("Apply is still running"));

    // It finishes while the window is minimised: from then on it can be closed.
    s.seen.lock().unwrap().release = true;
    let close = |h: &mut H| common::tick_minimised(h, vec![ViewportEvent::Close]);
    let closes = (0..500).any(|_| {
        std::thread::sleep(Duration::from_millis(10));
        !close(&mut s.h).contains(&ViewportCommand::CancelClose)
    });
    assert!(closes, "its result was never taken");
    s.h.run();
    s.h.get_by_label("Apply cancelled; the install was not changed");
}

#[test]
fn apply_warns_on_override_and_errors() {
    let elsewhere = tempfile::tempdir().unwrap();
    let override_file = elsewhere.path().join("other.nss");
    let mut s = setup_with(
        Some(&[("shell.nss", "menu(title='x'\n{\n")]),
        Options {
            found_by: FoundBy::Default,
            config_override: Some(override_file.clone()),
            ..Options::default()
        },
    );
    let errors =
        s.h.state()
            .workspace()
            .unwrap()
            .diagnostics()
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count();
    assert!(errors > 0);
    open_apply(&mut s.h);
    let h = &mut s.h;
    click_in_list(h, "Checks", "Errors and warnings");
    h.get_by_label(&format!(
        "This project has {} and 0 warnings; Shell may fail to load it",
        if errors == 1 {
            "1 error".to_string()
        } else {
            format!("{errors} errors")
        }
    ));
    click_in_list(h, "Checks", "Shell reads another file");
    h.get_by_label(&format!(
        "The registry config value points at {}; Shell reads that file, so these links won't take effect",
        override_file.display()
    ));
    click_in_list(h, "Checks", "The install folder isn't confirmed");
    h.get_by_label(&format!(
        "Install folder: {} (not confirmed by the registry)",
        s.inst.display()
    ));
}

#[test]
fn apply_saves_first() {
    let mut s = setup(Options::default());
    common::open_develop(&mut s.h);
    common::type_in_editor(&mut s.h, "x");
    let edited = common::active_text(&s.h);
    let develop = s.project.join("imports").join("develop.nss");
    open_apply(&mut s.h);
    click_in_list(&mut s.h, "Checks", "Unsaved changes");
    s.h.get_by_label("Unsaved changes in 1 file; Shell will read the saved versions");
    let cb = s.h.get_by_label("Save all first");
    assert_eq!(cb.accesskit_node().toggled(), Some(Toggled::True));
    s.h.get_by_label("Apply (administrator)").click();
    wait_for(&mut s.h, "Apply cancelled");
    let disk = std::fs::read_to_string(&develop).unwrap();
    assert_eq!(disk.trim_start_matches('\u{feff}'), edited);
}

#[test]
fn apply_stops_when_saving_fails() {
    let mut s = setup(Options::default());
    common::open_develop(&mut s.h);
    common::type_in_editor(&mut s.h, "x");
    let develop = s.project.join("imports").join("develop.nss");
    let mut perms = std::fs::metadata(&develop).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&develop, perms.clone()).unwrap();

    open_apply(&mut s.h);
    s.h.get_by_label("Apply (administrator)").click();
    s.h.run();
    // In the dialog (the status bar says it too).
    let texts: Vec<String> =
        s.h.query_all_by_label_contains("Could not save")
            .filter_map(|n| {
                // A `Role::Label` keeps its text in `value`.
                let n = n.accesskit_node();
                n.label().or_else(|| n.value())
            })
            .collect();
    assert!(
        texts
            .iter()
            .any(|l| l.ends_with("; the install was not changed")),
        "{texts:?}"
    );
    assert_eq!(s.seen.lock().unwrap().calls, 0);
    assert!(history::load(&s.data).unwrap().is_empty());

    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    std::fs::set_permissions(&develop, perms).unwrap();
}

#[test]
fn apply_needs_a_data_folder() {
    let mut s = setup(Options {
        data_dir: false,
        ..Options::default()
    });
    open_apply(&mut s.h);
    s.h.get_by_label("Apply (administrator)").click();
    s.h.run();
    s.h.get_by_label_contains("the install was not changed");
    assert_eq!(s.seen.lock().unwrap().calls, 0);
}

#[test]
fn apply_disabled_without_an_install() {
    let s = setup(Options {
        install: false,
        ..Options::default()
    });
    assert!(apply_button_disabled(&s.h));

    // The active project can be applied: it may have entries that aren't linked yet.
    let mut s = setup(Options::default());
    assert!(!apply_button_disabled(&s.h));
    let project = s.project.clone();
    let inst = s.inst.clone();
    s.h.state_mut().set_install(Some(Install {
        dir: inst,
        found_by: FoundBy::Registry,
        config_override: Some(project.join("shell.nss")),
    }));
    s.h.run();
    assert!(s.h.state().window_title().contains("(active)"));
    assert!(!apply_button_disabled(&s.h));
}

// The helper ------------------------------------------------------------------------------

/// A project with nothing in it, so every step is a Keep of a missing entry: a plan that runs
/// on a real tempdir without changing anything.
fn keep_only_plan(root: &Path) -> (Install, RelinkPlan) {
    let inst = root.join("inst");
    std::fs::create_dir_all(&inst).unwrap();
    std::fs::write(inst.join("shell.dll"), "dll").unwrap();
    let project = root.join("empty-project");
    std::fs::create_dir_all(&project).unwrap();
    let install = Install {
        dir: inst,
        found_by: FoundBy::Registry,
        config_override: None,
    };
    let plan = build_plan(
        &install,
        &project,
        &BTreeSet::new(),
        SystemTime::now(),
        &root.join("data"),
    )
    .unwrap();
    (install, plan)
}

/// Writes `plan` where the editor does: `<root>\data\plans\plan.json`, so its backup folder
/// (`<root>\data\backups\<stamp>`, from `keep_only_plan`) is the one the helper accepts.
fn write_plan(root: &Path, plan: &RelinkPlan) -> PathBuf {
    let dir = root.join("data").join("plans");
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("plan.json");
    std::fs::write(&p, serde_json::to_string(plan).unwrap()).unwrap();
    p
}

/// [`relink_helper`] with the hash of the plan as it is.
fn run_helper(
    plan_path: &Path,
    detect: impl FnOnce() -> Option<Install>,
    ops: &dyn LinkOps,
) -> i32 {
    relink_helper(plan_path, &hash_of(plan_path), detect, ops)
}

fn hash_of(plan_path: &Path) -> String {
    plan_hash(&std::fs::read(plan_path).unwrap()).unwrap()
}

fn read_result(plan_path: &Path) -> ExecReport {
    serde_json::from_str(&std::fs::read_to_string(result_path(plan_path)).unwrap()).unwrap()
}

/// Why the helper refused the plan, from its result file.
fn refusal(plan_path: &Path) -> String {
    let report = read_result(plan_path);
    assert!(!report.ok && report.done.is_empty(), "{report:?}");
    let (step, why) = report.failed.unwrap();
    assert_eq!(step, "plan");
    why
}

fn run_cli(plan_path: &Path) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_nss-editor"))
        .arg("--relink")
        .arg(plan_path)
        .arg(hash_of(plan_path))
        .output()
        .unwrap()
}

#[test]
fn relink_cli_rejects_invalid() {
    let td = tempfile::tempdir().unwrap();
    let inst_root = td.path().join("install");
    let inst = fake_install(&inst_root);
    let before = install_snapshot(&inst);
    let project = td.path().join("project");
    copy_dir(&fixture_dir(), &project);
    let install = Install {
        dir: inst.clone(),
        found_by: FoundBy::Registry,
        config_override: None,
    };
    let mut plan = build_plan(
        &install,
        &project,
        &BTreeSet::new(),
        SystemTime::now(),
        &td.path().join("data"),
    )
    .unwrap();
    // Fails `validate` before the helper looks for an install.
    plan.version = 2;
    let plan_path = write_plan(td.path(), &plan);
    let out = run_cli(&plan_path);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert_eq!(install_snapshot(&inst), before);
    assert_eq!(refusal(&plan_path), "plan version 2 is not 1");

    // A name with a separator, likewise.
    plan.version = 1;
    plan.steps[0].name = r"imports\x".into();
    std::fs::remove_file(result_path(&plan_path)).unwrap();
    let plan_path = write_plan(td.path(), &plan);
    let out = run_cli(&plan_path);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert_eq!(install_snapshot(&inst), before);
    assert!(
        refusal(&plan_path).contains("is not a plain entry name"),
        "{}",
        refusal(&plan_path)
    );
}

/// Any program of the user's can change the file while the administrator prompt is up.
#[test]
fn helper_refuses_a_plan_that_was_swapped() {
    let td = tempfile::tempdir().unwrap();
    let (install, plan) = keep_only_plan(td.path());
    let data = td.path().join("data");
    let written = write_plan_file(&data, &plan, SystemTime::now()).unwrap();
    assert_eq!(written.hash, hash_of(&written.path));
    let mut other = plan.clone();
    other.backup_dir = data.join("backups").join("another");
    std::fs::write(&written.path, serde_json::to_string(&other).unwrap()).unwrap();
    let detect = || -> Option<Install> { panic!("the plan is refused before") };
    for hash in [written.hash.as_str(), ""] {
        let _ = std::fs::remove_file(result_path(&written.path));
        let code = relink_helper(&written.path, hash, detect, &RealLinks);
        assert_eq!(code, 2);
        let why = refusal(&written.path);
        assert_eq!(why, "the plan is not the one that was confirmed");
    }
    // The other one is fine in itself.
    std::fs::remove_file(result_path(&written.path)).unwrap();
    assert_eq!(run_helper(&written.path, || Some(install), &RealLinks), 0);
}

/// As an earlier version was started: without a hash nothing is even read.
#[test]
fn relink_cli_needs_the_hash() {
    let td = tempfile::tempdir().unwrap();
    let (_, mut plan) = keep_only_plan(td.path());
    plan.version = 2;
    let plan_path = write_plan(td.path(), &plan);
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_nss-editor"))
        .arg("--relink")
        .arg(&plan_path)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(!result_path(&plan_path).exists());
}

#[test]
fn helper_runs_a_valid_plan() {
    let td = tempfile::tempdir().unwrap();
    let (install, plan) = keep_only_plan(td.path());
    let plan_path = write_plan(td.path(), &plan);
    let code = run_helper(&plan_path, || Some(install.clone()), &RealLinks);
    assert_eq!(code, 0);
    assert!(read_result(&plan_path).ok);
}

#[test]
fn helper_refuses_another_install() {
    let td = tempfile::tempdir().unwrap();
    let (_, plan) = keep_only_plan(td.path());
    let other = td.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("shell.dll"), "dll").unwrap();
    let plan_path = write_plan(td.path(), &plan);
    let detected = Install {
        dir: other,
        found_by: FoundBy::Registry,
        config_override: None,
    };
    assert_eq!(
        run_helper(&plan_path, || Some(detected.clone()), &RealLinks),
        2
    );
    let why = refusal(&plan_path);
    assert!(
        why.contains("is not the install found in the registry or the default folder")
            && why.ends_with("a manually set install folder can't be applied"),
        "{why}"
    );

    // No install found at all.
    std::fs::remove_file(result_path(&plan_path)).unwrap();
    assert_eq!(run_helper(&plan_path, || None, &RealLinks), 2);
    let why = refusal(&plan_path);
    assert!(why.starts_with("no Shell install was found"), "{why}");
}

/// The backup folder must be `<data>\backups\<one plain name>`, `<data>` being the folder that
/// holds the plan's `plans` folder: a swapped plan can't send real entries anywhere else.
#[test]
fn helper_refuses_a_backup_outside_the_data_folder() {
    let td = tempfile::tempdir().unwrap();
    let (install, mut plan) = keep_only_plan(td.path());
    let data = td.path().join("data");
    let stamp = plan.backup_dir.file_name().unwrap().to_owned();
    for backup in [
        td.path().join("elsewhere").join("backups").join(&stamp),
        data.join("other").join(&stamp),
        data.join("backups"),
        data.join("backups").join("a").join(&stamp),
        data.join("backups").join("..").join("backups").join(&stamp),
        data.join("plans").join("..").join("backups").join(&stamp),
        data.join("backups").join("x."),
    ] {
        plan.backup_dir = backup.clone();
        let plan_path = write_plan(td.path(), &plan);
        let _ = std::fs::remove_file(result_path(&plan_path));
        assert_eq!(
            run_helper(&plan_path, || Some(install.clone()), &RealLinks),
            2,
            "{backup:?}"
        );
        let why = refusal(&plan_path);
        assert!(
            // `validate` already refuses a `.` or `..` in it.
            why.starts_with("backup folder: ")
                && (why.contains("must be the data folder's") || why.contains(". or ..")),
            "{backup:?}: {why}"
        );
    }
    assert!(!td.path().join("elsewhere").exists());
    assert!(!data.join("other").exists());

    // The data folder named with a different case still counts as the same.
    plan.backup_dir = PathBuf::from(data.to_string_lossy().to_uppercase())
        .join("BACKUPS")
        .join(&stamp);
    let plan_path = write_plan(td.path(), &plan);
    let _ = std::fs::remove_file(result_path(&plan_path));
    assert_eq!(
        run_helper(&plan_path, || Some(install.clone()), &RealLinks),
        0
    );
}

#[test]
fn helper_refuses_links_on_the_way_to_the_backup_or_install() {
    let td = tempfile::tempdir().unwrap();
    let (install, mut plan) = keep_only_plan(td.path());
    let real_data = td.path().join("real-data");
    std::fs::create_dir_all(&real_data).unwrap();
    let linked_data = td.path().join("linked-data");
    assert!(make_junction(&real_data, &linked_data));
    plan.backup_dir = linked_data.join("backups").join("20261209-000000");
    let plan_path = write_plan(td.path(), &plan);
    assert_eq!(
        run_helper(&plan_path, || Some(install.clone()), &RealLinks),
        2
    );
    let why = refusal(&plan_path);
    assert!(
        why.starts_with("backup folder: ") && why.ends_with("is a link or junction"),
        "{why}"
    );
    assert!(!real_data.join("backups").exists());

    // The install reached through a junction: it resolves to the detected one, but is refused.
    let (install, mut plan) = keep_only_plan(td.path());
    let via = td.path().join("via");
    assert!(make_junction(&install.dir, &via));
    plan.install_dir = via;
    std::fs::remove_file(result_path(&plan_path)).unwrap();
    let plan_path = write_plan(td.path(), &plan);
    assert_eq!(
        run_helper(&plan_path, || Some(install.clone()), &RealLinks),
        2
    );
    let why = refusal(&plan_path);
    assert!(
        why.starts_with("install folder: ") && why.ends_with("is a link or junction"),
        "{why}"
    );
}

#[test]
fn helper_refuses_a_plan_reached_through_a_link() {
    let td = tempfile::tempdir().unwrap();
    let (install, plan) = keep_only_plan(td.path());
    let real_plans = td.path().join("real-plans");
    std::fs::create_dir_all(&real_plans).unwrap();
    let plan_path = write_plan(&real_plans, &plan);
    let linked = td.path().join("linked-plans");
    assert!(make_junction(&real_plans, &linked));
    let via = linked.join("data").join("plans").join("plan.json");
    assert_eq!(run_helper(&via, || Some(install.clone()), &RealLinks), 2);
    // Refused, and no result written through the junction either.
    assert!(!result_path(&plan_path).exists());
}

#[test]
fn helper_refuses_an_oversized_plan() {
    let td = tempfile::tempdir().unwrap();
    let (install, plan) = keep_only_plan(td.path());
    let mut json = serde_json::to_string(&plan).unwrap();
    json.push_str(&" ".repeat(2 << 20));
    let plan_path = td.path().join("big.json");
    std::fs::write(&plan_path, json).unwrap();
    assert_eq!(
        run_helper(&plan_path, || Some(install.clone()), &RealLinks),
        2
    );
    let why = refusal(&plan_path);
    assert!(
        why.starts_with("could not read the plan") && why.contains("is larger than"),
        "{why}"
    );
}

#[test]
fn helper_never_writes_through_a_planted_result_link() {
    let td = tempfile::tempdir().unwrap();
    let (install, plan) = keep_only_plan(td.path());
    let plan_path = write_plan(td.path(), &plan);
    let elsewhere = td.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    assert!(make_junction(&elsewhere, &result_path(&plan_path)));
    // The result can't be written, but the exit code still says how it went.
    assert_eq!(
        run_helper(&plan_path, || Some(install.clone()), &RealLinks),
        0
    );
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
}

// What is confirmed is what runs ----------------------------------------------------------

/// The install changed after the table was made: nothing runs until the user has seen the new
/// table.
#[test]
fn a_changed_install_is_shown_again_before_anything_runs() {
    let mut s = setup(Options::default());
    open_apply(&mut s.h);
    let moves = "moves to the backup folder first";
    assert_eq!(entries_with(&mut s.h, moves), 1);
    // Shell's installer, say, puts a real folder there.
    std::fs::create_dir(s.inst.join("themes")).unwrap();
    s.h.get_by_label("Apply (administrator)").click();
    s.h.run();
    s.h.get_by_label_contains("changed since this list was made");
    let said = common::live(&s.h);
    assert!(said[0].1 == Live::Assertive && said[0].2.contains("changed since"));
    assert_eq!(s.seen.lock().unwrap().calls, 0);
    assert!(history::load(&s.data).unwrap().is_empty());
    assert_eq!(entries_with(&mut s.h, moves), 2);
    s.h.get_by_label("Apply (administrator)").click();
    wait_for(&mut s.h, "Apply cancelled");
    assert_eq!(s.seen.lock().unwrap().calls, 1);
}

#[test]
fn cancelled_applies_leave_one_history_entry() {
    let mut s = setup(Options::default());
    for _ in 0..2 {
        open_apply(&mut s.h);
        s.h.get_by_label("Apply (administrator)").click();
        wait_for(&mut s.h, "Apply cancelled");
        s.h.get_by_label("Close").click();
        s.h.run();
    }
    assert_eq!(s.seen.lock().unwrap().calls, 2);
    assert_eq!(history::load(&s.data).unwrap().len(), 1);
}

/// A folder added to the active project can be linked; with nothing to change, Apply can't run.
#[test]
fn the_active_project_can_link_a_new_folder() {
    let project = tempfile::tempdir().unwrap();
    std::fs::write(project.path().join("shell.nss"), "// x\n").unwrap();
    for sub in ["imports", "themes"] {
        std::fs::create_dir(project.path().join(sub)).unwrap();
    }
    let mut s = setup(Options::default());
    // Everything is linked but `themes`; a junction stands in for the `shell.nss` link, so that
    // entry differs too: leave it out of the project's way by linking the folders only.
    std::fs::remove_dir(s.inst.join("imports")).unwrap();
    std::fs::remove_dir(s.inst.join("extras")).unwrap();
    assert!(make_junction(
        &project.path().join("imports"),
        &s.inst.join("imports")
    ));
    let mut install = s.h.state().install().unwrap().clone();
    install.config_override = Some(project.path().join("shell.nss"));
    common::open_project(&mut s.h, project.path());
    s.h.state_mut().set_install(Some(install));
    s.h.run();
    assert!(s.h.state().window_title().contains("(active)"));
    open_apply(&mut s.h);
    entry(&mut s.h, "themes");
    s.h.get_by_label("2 entries will change"); // shell.nss, themes
    s.h.get_by_label(&format!(
        "→\u{a0}{}",
        project.path().join("themes").display()
    ));
    s.h.get_by_label("Cancel").click();
    s.h.run();
}

#[test]
fn nothing_to_change_disables_the_button() {
    let mut s = setup_with(Some(&[("shell.nss", "// x\n")]), Options::default());
    // An open project whose folder is gone from disk has nothing to link.
    std::fs::remove_file(s.project.join("shell.nss")).unwrap();
    open_apply(&mut s.h);
    part(&mut s.h, "Changes");
    s.h.get_by_label_contains("Nothing to change");
    let start = s.h.get_by_label("Apply (administrator)");
    assert!(start.accesskit_node().is_disabled());
    // Ticking a link for removal is a change.
    entry(&mut s.h, "imports");
    s.h.get_by_label("remove link (target kept)").click();
    s.h.run();
    s.h.get_by_label("1 entry will change");
    let start = s.h.get_by_label("Apply (administrator)");
    assert!(!start.accesskit_node().is_disabled());
}

#[test]
fn a_damaged_history_is_kept_and_reported() {
    let mut s = setup(Options::default());
    std::fs::create_dir_all(&s.data).unwrap();
    std::fs::write(history::path(&s.data), [0u8; 400]).unwrap();
    open_apply(&mut s.h);
    click_in_list(&mut s.h, "Checks", "The link history can't be read");
    s.h.get_by_label_contains("can't be read: it is damaged");
    s.h.get_by_label("Cancel").click();
    s.h.run();
    // Looking changes nothing.
    assert_eq!(std::fs::read(history::path(&s.data)).unwrap(), [0u8; 400]);
    open_apply(&mut s.h);
    s.h.get_by_label("Apply (administrator)").click();
    wait_for(&mut s.h, "Apply cancelled");
    let bad = s.data.join("link-history.json.bad");
    assert_eq!(std::fs::read(&bad).unwrap(), [0u8; 400]);
    s.h.get_by_label_contains(&format!("was kept as {}", bad.display()));
}

#[test]
fn files_apply_leaves_out_are_named() {
    let mut s = setup_with(
        Some(&[("shell.nss", "// x\n"), ("logo.svg", "<svg/>")]),
        Options::default(),
    );
    open_apply(&mut s.h);
    part(&mut s.h, "Check");
    click_in_list(&mut s.h, "Checks", "Files that are not linked");
    s.h.get_by_label_contains("Not linked: logo.svg.");
}

#[test]
fn a_missing_report_is_no_failure() {
    let mut s = setup(Options {
        script: Script::NoReport,
        ..Options::default()
    });
    open_apply(&mut s.h);
    s.h.get_by_label("Apply (administrator)").click();
    wait_for(&mut s.h, "Applied, but the helper left no report");
    assert!(s.h.query_by_label_contains("failed").is_none());
    s.h.get_by_label("Close").click();
    s.h.run();
    s.h.get_by_label("Reload Shell");
}

/// A helper that died between the move and the link: the dialog says where the file is, and
/// Switch back puts it back.
#[test]
fn a_dead_helper_leaves_a_named_backup() {
    let mut s = setup(Options {
        script: Script::DieMidway,
        ..Options::default()
    });
    open_apply(&mut s.h);
    s.h.get_by_label("Apply (administrator)").click();
    wait_for(&mut s.h, "Apply failed: the helper died");
    let sets = history::load(&s.data).unwrap();
    let backup = s.data.join("backups").join(&sets[0].time);
    s.h.get_by_label(&format!(
        "Moved to the backup {}: shell.nss. Switch back can move them back",
        backup.display()
    ));
    s.h.get_by_label("Copy the backup to a new project…");
    assert!(s.h.get_by_label("Close").accesskit_node().is_focused());
    s.h.get_by_label("Close").click();
    s.h.run();

    let install = s.h.state().install().unwrap().clone();
    let plan = build_restore_plan(&install, &sets[0], SystemTime::now(), &s.data).unwrap();
    let plan_path = write_plan_file(&s.data, &plan, SystemTime::now())
        .unwrap()
        .path;
    assert_eq!(
        run_helper(&plan_path, || Some(install.clone()), &RealLinks),
        0
    );
    assert_eq!(std::fs::read(s.inst.join("shell.nss")).unwrap(), b"real");
}

// The page ---------------------------------------------------------------------------------

/// A project without a problem, for the page as it opens when nothing is to be said.
const CLEAN: &[(&str, &str)] = &[("shell.nss", "item(title='a' cmd='a.exe')\n")];

fn chosen_part(h: &H) -> String {
    let parts = h.get_by_role_and_label(Role::ListBox, "Parts");
    let rows = parts.query_all_by_role(Role::ListBoxOption);
    let mut chosen = rows.filter(|n| n.accesskit_node().is_selected() == Some(true));
    chosen.next().unwrap().accesskit_node().label().unwrap()
}

#[test]
fn check_changes_and_after_are_separate() {
    let mut s = setup_with(Some(CLEAN), Options::default());
    open_apply(&mut s.h);
    let h = &mut s.h;
    let row = |a: &str, b: &str| (a.to_string(), b.to_string());
    assert_eq!(
        list_rows(h, "Parts"),
        [
            row("Check", "No errors or warnings"),
            row("Changes", "1 entry will change"),
            row("After", "Reload Shell"),
        ]
    );
    assert_eq!(chosen_part(h), "Changes");
    let has = |h: &H, list: &str| h.query_by_role_and_label(Role::ListBox, list).is_some();
    for (name, list, text) in [
        ("Check", "Checks", "This project has no errors or warnings"),
        ("Changes", "Entries", "Now a real file. It moves"),
        (
            "After",
            "Afterwards",
            "Shell reads the config when it loads",
        ),
    ] {
        part(h, name);
        for other in ["Checks", "Entries", "Afterwards"] {
            assert_eq!(has(h, other), other == list, "{name}: {other}");
        }
        h.get_by_label_contains(text);
        h.get_by_label("You can switch back later. Windows asks for administrator rights.");
        for button in ["Apply (administrator)", "Cancel", "Switch back…"] {
            assert!(!h.get_by_label(button).accesskit_node().is_disabled());
        }
    }
    part(h, "Changes");
    let (name, about) = list_rows(h, "Entries").remove(0);
    assert_eq!(name, "shell.nss");
    assert_eq!(about, "Real file, then link to your project");
    // Without leaving the lists.
    h.key_press(Key::End);
    h.run();
    assert_eq!(chosen_part(h), "After");
    h.get_by_label("Cancel").click();
    h.run();
    assert!(!page_is_open(h));
}

#[test]
fn it_opens_on_what_stops_or_warns() {
    let warned: &[(&str, &str)] = &[("shell.nss", "item(title='a' titel='b' cmd='a.exe')\n")];
    for (files, found_by, summary) in [
        (warned, FoundBy::Registry, "1 warning"),
        (CLEAN, FoundBy::Default, "1 thing to look at"),
        (warned, FoundBy::Default, "1 warning, 1 more to look at"),
    ] {
        let mut s = setup_with(
            Some(files),
            Options {
                found_by,
                ..Options::default()
            },
        );
        open_apply(&mut s.h);
        assert_eq!(chosen_part(&s.h), "Check");
        assert_eq!(list_rows(&s.h, "Parts")[0].1, summary);
        // Warnings don't stop it.
        let start = s.h.get_by_label("Apply (administrator)");
        assert!(!start.accesskit_node().is_disabled());
    }
}

#[test]
fn a_problem_leads_to_its_place_in_the_text() {
    let mut s = setup_with(
        Some(&[("shell.nss", "// x\nitem(title='a' titel='b' cmd='a.exe')\n")]),
        Options::default(),
    );
    s.h.state_mut().set_tab(Tab::Menu);
    s.h.run();
    open_apply(&mut s.h);
    let rows = list_rows(&s.h, "Checks");
    let (name, about) = rows.iter().find(|r| r.1.contains("shell.nss:2:")).unwrap();
    assert!(about.starts_with("Warning"), "{about}");
    click_in_list(&mut s.h, "Checks", name);
    s.h.get_by_label("Show it in Text").click();
    s.h.run();
    s.h.run();
    assert!(!page_is_open(&s.h));
    assert_eq!(s.h.state().tab(), Tab::Text);
    assert_eq!(s.h.state().cursor_byte(), Some(20));
}

/// What the page says of the project is as it is now, not as it was when it opened.
#[test]
fn a_file_that_changes_meanwhile_is_checked_again() {
    let mut s = setup_with(
        Some(&[("shell.nss", "item(title='a'\n")]),
        Options::default(),
    );
    open_apply(&mut s.h);
    assert!(list_rows(&s.h, "Parts")[0].1.contains("error"));
    let file = s.project.join("shell.nss");
    common::change_on_disk(&mut s.h, &file, CLEAN[0].1);
    common::settle(&mut s.h);
    assert_eq!(list_rows(&s.h, "Parts")[0].1, "No errors or warnings");
    assert!(page_is_open(&s.h));
}

#[test]
fn a_running_apply_cannot_be_left() {
    let mut s = setup(Options {
        script: Script::Block,
        ..Options::default()
    });
    common::open_develop(&mut s.h);
    common::type_in_editor(&mut s.h, "x");
    let develop = s.project.join("imports").join("develop.nss");
    let before = std::fs::read(&develop).unwrap();
    open_apply(&mut s.h);
    click_in_list(&mut s.h, "Checks", "Unsaved changes");
    s.h.get_by_label("Save all first").click();
    s.h.run();
    s.h.get_by_label("Apply (administrator)").click();
    const WAITS: &str = "Waiting for the administrator prompt";
    wait_for(&mut s.h, WAITS);
    let stays = |h: &mut H, what: &str| {
        for _ in 0..4 {
            h.step();
        }
        assert!(h.query_by_label_contains(WAITS).is_some(), "{what}");
        assert!(page_is_open(h), "{what}");
    };
    for (modifiers, key) in [
        (Modifiers::NONE, Key::Escape),
        (Modifiers::NONE, Key::Enter),
        (Modifiers::COMMAND, Key::E),
        (Modifiers::COMMAND, Key::Num1),
        (Modifiers::COMMAND, Key::S),
        (Modifiers::COMMAND | Modifiers::SHIFT, Key::S),
        (Modifiers::COMMAND | Modifiers::SHIFT, Key::F),
    ] {
        s.h.key_press_modifiers(modifiers, key);
        stays(&mut s.h, &format!("{modifiers:?} {key:?}"));
    }
    assert_eq!(std::fs::read(&develop).unwrap(), before, "nothing is saved");
    for button in [
        "Back",
        "Menu",
        "Find",
        "Apply…",
        "More",
        "Save 1 unsaved file",
    ] {
        for node in s.h.query_all_by_label(button) {
            let node = node.accesskit_node();
            assert!(node.role() == Role::Label || node.is_disabled(), "{button}");
        }
    }
    assert!(s.h.query_by_label("Apply (administrator)").is_none());
    assert!(s.h.query_by_label("Cancel").is_none());
    // Nor from code.
    s.h.state_mut().set_tab(Tab::Menu);
    stays(&mut s.h, "a tab");
    // A question about a file waits.
    std::fs::write(&develop, "// theirs\n").unwrap();
    let change = nss_editor::workspace::FsChange::Modified(develop);
    let ws = s.h.state_mut().workspace_mut().unwrap();
    ws.handle_fs_change(change);
    stays(&mut s.h, "a conflict");
    assert!(s.h.query_by_label("Keep mine").is_none());

    s.seen.lock().unwrap().release = true;
    wait_for(&mut s.h, "Apply cancelled");
    assert_eq!(s.seen.lock().unwrap().calls, 1);
    s.h.get_by_label("Keep mine").click();
    s.h.run();
    s.h.key_press(Key::Escape);
    s.h.run();
    assert!(!page_is_open(&s.h));
}

/// Whatever way the result is left, the prompt to reload follows a change of the install.
#[test]
fn the_result_leads_to_reload_shell() {
    type Way = (&'static str, fn(&mut H));
    let ways: [Way; 4] = [
        ("its button", |h| h.get_by_label("Reload Shell…").click()),
        ("Back", |h| h.get_by_label("Back").click()),
        ("Esc", |h| h.key_press(Key::Escape)),
        ("a tab", |h| {
            h.get_by_label("Top bar").get_by_label("Menu").click()
        }),
    ];
    for (way, leave) in ways {
        let mut s = setup(Options {
            script: Script::NoReport,
            ..Options::default()
        });
        open_apply(&mut s.h);
        s.h.get_by_label("Apply (administrator)").click();
        wait_for(&mut s.h, "Applied, but the helper left no report");
        leave(&mut s.h);
        s.h.run();
        assert!(!page_is_open(&s.h), "{way}");
        s.h.get_by_label("Reload Shell");
    }
}

/// Once the prompt was open, only the button named after it opens it again.
#[test]
fn reload_shell_opens_the_question_every_time() {
    for (button, asks) in [("Reload Shell…", true), ("Close", false)] {
        let mut s = setup(Options {
            script: Script::NoReport,
            ..Options::default()
        });
        open_apply(&mut s.h);
        s.h.get_by_label("Apply (administrator)").click();
        wait_for(&mut s.h, "Applied, but the helper left no report");
        // From More: its menus come before the page, which has a button of that name.
        common::open_more(&mut s.h, &["Shell", "Reload Shell…"]);
        let asked = |h: &H| {
            h.query_by_role_and_label(Role::Dialog, "Reload Shell")
                .is_some()
        };
        assert!(asked(&s.h));
        s.h.key_press(Key::Escape);
        s.h.run();
        assert!(!asked(&s.h) && page_is_open(&s.h));
        s.h.get_by_label(button).click();
        s.h.run();
        assert!(!page_is_open(&s.h), "{button}");
        assert_eq!(asked(&s.h), asks, "{button}");
    }
}

/// Restore takes the place of the result, which then can't ask any more.
#[test]
fn switch_back_after_apply_still_leads_to_reload_shell() {
    let mut s = setup(Options {
        script: Script::NoReport,
        ..Options::default()
    });
    open_apply(&mut s.h);
    s.h.get_by_label("Apply (administrator)").click();
    wait_for(&mut s.h, "Applied, but the helper left no report");
    // The fake changes nothing: something for the restore to put back.
    std::fs::remove_dir(s.inst.join("imports")).unwrap();
    for button in ["Switch back…", "Restore", "Cancel", "Close"] {
        assert!(s.h.query_by_label("Reload Shell").is_none(), "{button}");
        s.h.get_by_label(button).click();
        s.h.run();
    }
    s.h.get_by_role_and_label(Role::Dialog, "Reload Shell");
}

/// What doesn't change is under a heading of its own, below what does.
#[test]
fn unchanged_entries_are_apart() {
    const STAY: &str = "Stay as they are";
    let names = |h: &H| -> Vec<String> {
        let rows = list_rows(h, "Entries").into_iter();
        rows.map(|(name, _)| name).collect()
    };
    let top = |h: &H, name: &str| {
        let list = h.get_by_role_and_label(Role::ListBox, "Entries");
        let row = list.get_by_role_and_label(Role::ListBoxOption, name);
        row.rect().top()
    };
    let mut s = setup(Options::default());
    open_apply(&mut s.h);
    let h = &mut s.h;
    part(h, "Changes");
    assert_eq!(
        names(h),
        ["imports", "shell.nss", "themes", "extras", "scripts"]
    );
    let changes = "It is replaced by a link to your project.";
    assert!(h.query_by_label_contains(changes).is_some());
    let heading = h.get_by_label(STAY).rect();
    assert!(top(h, "themes") < heading.top() && heading.bottom() <= top(h, "extras"));
    entry(h, "scripts");
    h.get_by_label(
        "Not there now. Your project has nothing of this name either, so there is nothing to link.",
    );
    // An entry goes over to the changes with its tick, and stays the chosen one.
    entry(h, "extras");
    h.get_by_label("remove link (target kept)").click();
    h.run();
    h.get_by_label("link removed");
    assert!(top(h, "extras") < h.get_by_label(STAY).rect().top());
    assert!(h.query_all_by_label("4 entries will change").count() > 0);
}

#[test]
fn a_plan_that_could_not_be_made_is_not_known() {
    let mut s = setup(Options {
        data_dir: false,
        ..Options::default()
    });
    open_apply(&mut s.h);
    assert_eq!(list_rows(&s.h, "Parts")[1].1, "Not known");
}

/// A note that is only to know neither comes before the problems nor is what the page opens on.
#[test]
fn the_first_check_shown_is_one_that_stops_or_warns() {
    let warned: &str = "item(title='a' titel='b' cmd='a.exe')\n";
    let mut s = setup_with(
        Some(&[("shell.nss", warned), ("notes.txt", "x")]),
        Options::default(),
    );
    open_apply(&mut s.h);
    let rows = list_rows(&s.h, "Checks");
    assert_eq!(rows[0].0, "Errors and warnings");
    assert_eq!(rows.last().unwrap().0, "Files that are not linked");
    s.h.get_by_label("This project has no errors and 1 warning");

    // The history warns; that the project has no problems doesn't.
    let mut s = setup_with(Some(CLEAN), Options::default());
    std::fs::create_dir_all(&s.data).unwrap();
    std::fs::write(history::path(&s.data), [0u8; 40]).unwrap();
    open_apply(&mut s.h);
    assert_eq!(list_rows(&s.h, "Checks")[0].0, "Errors and warnings");
    s.h.get_by_label_contains("It will be kept under another name");
}

/// Apply is beside the list in a narrow window: what warns is in it, not a column further.
#[test]
fn a_narrow_window_opens_on_what_warns() {
    for (found_by, list) in [(FoundBy::Default, "Checks"), (FoundBy::Registry, "Parts")] {
        let mut s = setup_with(
            Some(CLEAN),
            Options {
                found_by,
                ..Options::default()
            },
        );
        s.h.set_size(vec2(640.0, 400.0));
        s.h.run();
        open_apply(&mut s.h);
        s.h.get_by_role_and_label(Role::ListBox, list);
        assert!(s.h.get_by_label("Cancel").accesskit_node().is_focused());
    }
}

/// The safe button has the focus whenever nothing else has it, also in another layout.
#[test]
fn cancel_keeps_the_focus_when_the_window_gets_narrow() {
    let mut s = setup_with(Some(CLEAN), Options::default());
    open_apply(&mut s.h);
    let focused = |h: &H, name: &str| h.get_by_label(name).accesskit_node().is_focused();
    for width in [899.0, 901.0, 640.0, 1280.0] {
        s.h.set_size(vec2(width, 700.0));
        s.h.run();
        assert!(focused(&s.h, "Cancel"), "{width}");
    }
    // What has the focus keeps it, and gets it back after a dialog.
    s.h.get_by_label("Switch back…").focus();
    s.h.run();
    assert!(focused(&s.h, "Switch back…"));
    s.h.key_press(Key::Enter);
    s.h.run();
    assert!(focused(&s.h, "Close"));
    s.h.key_press(Key::Escape);
    s.h.run();
    assert!(focused(&s.h, "Switch back…"));
}

/// The plan is for one install, and Apply only works with the one the helper finds.
#[test]
fn another_install_closes_the_page() {
    let mut s = setup(Options::default());
    open_apply(&mut s.h);
    let other = tempfile::tempdir().unwrap();
    s.h.state_mut().set_install(Some(Install {
        dir: other.path().to_path_buf(),
        found_by: FoundBy::Manual,
        config_override: None,
    }));
    s.h.run();
    assert!(!page_is_open(&s.h));
    assert!(apply_button_disabled(&s.h));
}

#[test]
fn cancel_gives_the_focus_back() {
    let mut s = setup(Options::default());
    s.h.get_by_label("Apply…").focus();
    s.h.run();
    s.h.key_press(Key::Enter);
    s.h.run();
    assert!(s.h.get_by_label("Cancel").accesskit_node().is_focused());
    s.h.key_press(Key::Escape);
    s.h.run();
    assert!(!page_is_open(&s.h));
    assert!(s.h.get_by_label("Apply…").accesskit_node().is_focused());
}

/// Switch back is one step away, and leaves the page as it is when it is closed.
#[test]
fn switch_back_opens_over_the_page() {
    let mut s = setup(Options::default());
    open_apply(&mut s.h);
    s.h.get_by_label("Switch back…").click();
    s.h.run();
    s.h.get_by_role_and_label(Role::Dialog, "Switch back");
    s.h.key_press(Key::Escape);
    s.h.run();
    assert!(s.h.query_by_role(Role::Dialog).is_none());
    assert!(page_is_open(&s.h));
}

/// The buttons are in sight with every row, at every size.
#[test]
fn the_buttons_are_always_in_sight() {
    let texts: Vec<(String, String)> = (0..12)
        .map(|i| (format!("f{i}.nss"), "item(titel='a')\n".to_string()))
        .collect();
    let mut files: Vec<(&str, &str)> = vec![("shell.nss", "item(titel='a'\n")];
    files.extend(texts.iter().map(|(a, b)| (a.as_str(), b.as_str())));
    for size in [
        vec2(1280.0, 800.0),
        vec2(900.0, 700.0),
        vec2(640.0, 400.0),
        vec2(507.0, 373.0),
    ] {
        let mut s = setup_with(
            Some(&files),
            Options {
                found_by: FoundBy::Default,
                ..Options::default()
            },
        );
        s.h.set_size(size);
        s.h.run();
        open_apply(&mut s.h);
        let h = &mut s.h;
        let mut seen = 0;
        let mut check = |h: &H| {
            for label in ["Apply (administrator)", "Cancel", "Switch back…"] {
                assert!(inside(h, label, size), "{label} at {size:?}");
            }
            let cancel = h.get_by_label("Cancel").rect();
            assert!(cancel.max.y <= common::status_top(h), "{size:?}");
            seen += 1;
        };
        check(h);
        for (name, list) in [
            ("Check", "Checks"),
            ("Changes", "Entries"),
            ("After", "Afterwards"),
        ] {
            let back = |h: &mut H| {
                while h.query_by_role_and_label(Role::ListBox, "Parts").is_none() {
                    h.get_by_label("Back").click();
                    h.run();
                }
            };
            back(h);
            part(h, name);
            check(h);
            for row in list_rows(h, list).into_iter().take(6) {
                back(h);
                part(h, name);
                click_in_list(h, list, &row.0);
                check(h);
            }
        }
        assert!(seen > 10);
    }
}

// The dialog fits the window ----------------------------------------------------------------

/// Whether the node is wholly inside a window of this size.
fn inside(h: &H, label: &str, size: eframe::egui::Vec2) -> bool {
    let window = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, size);
    window.contains_rect(h.get_by_label(label).rect())
}

/// At the smallest window, and at 150 % zoom of it (507x373 points), the buttons are inside the
/// window and work with the mouse, however long the paths are; the paths are shown whole.
#[test]
fn the_dialog_fits_small_windows() {
    let deep = tempfile::tempdir().unwrap();
    let project = deep
        .path()
        .join("a-rather-long-folder-name-for-dotfiles")
        .join("another-long-folder-name-for-nilesoft");
    copy_dir(&fixture_dir(), &project);
    for size in [
        eframe::egui::vec2(760.0, 560.0),
        eframe::egui::vec2(507.0, 373.0),
    ] {
        let mut s = setup(Options::default());
        common::open_project(&mut s.h, &project);
        s.h.run();
        open_apply(&mut s.h);
        s.h.set_size(size);
        s.h.run();
        s.h.run();
        for label in ["Back", "Apply (administrator)", "Cancel"] {
            assert!(inside(&s.h, label, size), "{label} at {size:?}");
        }
        entry(&mut s.h, "imports");
        let text = format!("→\u{a0}{}", project.join("imports").display());
        let path = s.h.get_by_label(&text);
        assert!(path.rect().left() >= 0.0 && path.rect().right() <= size.x);
        s.h.get_by_label("Apply (administrator)").click();
        wait_for(&mut s.h, "Apply cancelled");
        s.h.run();
        assert!(inside(&s.h, "Close", size), "Close at {size:?}");
    }
}

/// The dialog opens with the harmless choice focused: Enter cancels.
#[test]
fn the_dialog_opens_on_cancel() {
    let mut s = setup(Options::default());
    open_apply(&mut s.h);
    assert!(s.h.get_by_label("Cancel").accesskit_node().is_focused());
    s.h.key_press(eframe::egui::Key::Enter);
    s.h.run();
    assert!(!page_is_open(&s.h));
    assert_eq!(s.seen.lock().unwrap().calls, 0);
}

// On disk with real symlinks ----------------------------------------------------------------

/// Apply and Restore through the helper, with the links the app really makes. The junction
/// version of this in `ui_switch_back.rs` always runs.
#[test]
#[ignore = "needs the symlink privilege (Developer Mode)"]
fn symlink_round_trip_on_disk() {
    let td = tempfile::tempdir().unwrap();
    common::require_symlinks(td.path());
    let inst = td.path().join("inst");
    std::fs::create_dir_all(inst.join("imports")).unwrap();
    std::fs::write(inst.join("shell.dll"), "dll").unwrap();
    std::fs::write(inst.join("shell.nss"), "real").unwrap();
    std::fs::write(inst.join("imports").join("a.nss"), "real a").unwrap();
    let before = install_snapshot(&inst);
    let project = td.path().join("project");
    copy_dir(&fixture_dir(), &project);
    let data = td.path().join("data");
    let install = Install {
        dir: inst.clone(),
        found_by: FoundBy::Registry,
        config_override: None,
    };
    let now = SystemTime::now();
    let run = |plan: &RelinkPlan| {
        let set = history::LinkSet::before(plan, now);
        history::record(&data, set, None).unwrap();
        let path = write_plan_file(&data, plan, now).unwrap().path;
        let code = run_helper(&path, || Some(install.clone()), &RealLinks);
        assert_eq!(code, 0, "{:?}", read_result(&path));
    };
    run(&build_plan(&install, &project, &BTreeSet::new(), now, &data).unwrap());
    assert_eq!(
        link_target(&inst.join("shell.nss")),
        project.join("shell.nss")
    );
    assert_eq!(link_target(&inst.join("imports")), project.join("imports"));
    let set = history::load(&data).unwrap().remove(0);
    run(&build_restore_plan(&install, &set, now, &data).unwrap());
    assert_eq!(install_snapshot(&inst), before);
    assert_eq!(std::fs::read(inst.join("shell.nss")).unwrap(), b"real");
    assert_eq!(
        std::fs::read(inst.join("imports").join("a.nss")).unwrap(),
        b"real a"
    );
    assert!(project.join("shell.nss").is_file());
}
