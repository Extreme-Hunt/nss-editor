//! The Apply dialog (with a fake elevator: nothing is ever elevated) and the `--relink` helper
//! (against tempdir installs; never the real one, never the registry).
#![cfg(windows)]

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use common::{H, copy_dir, harness_for, make_junction};
use eframe::egui::ViewportCommand;
use eframe::egui::accesskit::Toggled;
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::App;
use nss_editor::install::{
    Elevate, Elevation, ExecReport, FakeLinks, FoundBy, Install, RealLinks, RelinkPlan, build_plan,
    entry_state, execute, history, relink_helper, result_path,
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
}

/// What the fake saw when it was called.
#[derive(Default)]
struct Seen {
    calls: usize,
    /// The number of history sets on disk at the moment of the call.
    history_at_call: Option<usize>,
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
    fn relink(&self, plan_path: &Path, owner: Option<isize>) -> Elevation {
        {
            let mut seen = self.seen.lock().unwrap();
            seen.calls += 1;
            seen.history_at_call = Some(history::load(&self.data_dir).len());
            seen.owner = owner;
        }
        match self.script {
            Script::Cancel => Elevation::Cancelled,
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
                let text = std::fs::read_to_string(plan_path).unwrap();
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
    let mut app = App::new(Some(project.clone()), None)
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

/// Opens the Project menu (the menu bar's button: the outline has a "Project" toggle too).
fn open_project_menu(h: &mut H) {
    h.get_all_by_label("Project").next().unwrap().click();
    h.run();
}

fn open_apply(h: &mut H) {
    open_project_menu(h);
    h.get_by_label("Apply…").click();
    h.run();
}

fn apply_button_disabled(h: &mut H) -> bool {
    open_project_menu(h);
    let disabled = h.get_by_label("Apply…").accesskit_node().is_disabled();
    h.key_press(eframe::egui::Key::Escape);
    h.run();
    disabled
}

/// Steps frames until a label containing `text` shows (the elevator runs on a thread).
fn wait_for(h: &mut H, text: &str) {
    for _ in 0..500 {
        h.step();
        if h.query_by_label_contains(text).is_some() {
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
    let old = link_target(&s.inst.join("imports"));
    h.get_by_label(&format!("→ {}", old.display()));
    h.get_by_label("real file");
    assert!(h.query_all_by_label("missing").count() >= 2); // themes, scripts
    // New states.
    h.get_by_label(&format!("→ {}", s.project.join("imports").display()));
    h.get_by_label(&format!("→ {}", s.project.join("shell.nss").display()));
    assert!(h.query_all_by_label("unchanged").count() >= 2); // extras, scripts
    // The real file goes to the backup first.
    h.get_by_label_contains("moves to backups\\");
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
    let sets = history::load(&s.data);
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
    // The failed step is named; the plan file was written under the data folder.
    s.h.get_by_label_contains("shell.nss failed");
    assert_eq!(
        std::fs::read_dir(s.data.join("plans")).unwrap().count(),
        1,
        "one plan file"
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
    wait_for(&mut s.h, "Apply cancelled; nothing changed");
    assert_eq!(install_snapshot(&s.inst), before);
    assert_eq!(s.seen.lock().unwrap().calls, 1);
    // A harness has no window: no owner for the UAC prompt.
    assert_eq!(s.seen.lock().unwrap().owner, None);
    // Closing it leaves Apply available again.
    s.h.get_by_label("Close").click();
    s.h.run();
    assert!(!apply_button_disabled(&mut s.h));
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
    wait_for(&mut s.h, "Apply cancelled; nothing changed");
    // Once it has finished, a close goes through.
    s.h.get_by_label("Close").click();
    s.h.run();
    common::request_close(&mut s.h);
    assert!(!common::sent_commands(&s.h).contains(&ViewportCommand::CancelClose));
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
    h.get_by_label(&format!(
        "This project has {errors} errors; Shell may fail to load it"
    ));
    h.get_by_label(&format!(
        "The registry config value points at {}; Shell reads that file, so these links won't take effect",
        override_file.display()
    ));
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
        texts.iter().any(|l| l.ends_with("; nothing was changed")),
        "{texts:?}"
    );
    assert_eq!(s.seen.lock().unwrap().calls, 0);
    assert!(history::load(&s.data).is_empty());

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
    s.h.get_by_label_contains("nothing was changed");
    assert_eq!(s.seen.lock().unwrap().calls, 0);
}

#[test]
fn apply_disabled_when_active_or_no_install() {
    let mut s = setup(Options {
        install: false,
        ..Options::default()
    });
    assert!(apply_button_disabled(&mut s.h));

    // The `config` override names the open project's shell.nss: it is the active one.
    let mut s = setup(Options::default());
    assert!(!apply_button_disabled(&mut s.h));
    let project = s.project.clone();
    let inst = s.inst.clone();
    s.h.state_mut().set_install(Some(Install {
        dir: inst,
        found_by: FoundBy::Registry,
        config_override: Some(project.join("shell.nss")),
    }));
    s.h.run();
    assert!(apply_button_disabled(&mut s.h));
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

#[test]
fn helper_runs_a_valid_plan() {
    let td = tempfile::tempdir().unwrap();
    let (install, plan) = keep_only_plan(td.path());
    let plan_path = write_plan(td.path(), &plan);
    let code = relink_helper(&plan_path, || Some(install.clone()), &RealLinks);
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
        relink_helper(&plan_path, || Some(detected.clone()), &RealLinks),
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
    assert_eq!(relink_helper(&plan_path, || None, &RealLinks), 2);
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
            relink_helper(&plan_path, || Some(install.clone()), &RealLinks),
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
        relink_helper(&plan_path, || Some(install.clone()), &RealLinks),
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
        relink_helper(&plan_path, || Some(install.clone()), &RealLinks),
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
        relink_helper(&plan_path, || Some(install.clone()), &RealLinks),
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
    assert_eq!(relink_helper(&via, || Some(install.clone()), &RealLinks), 2);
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
        relink_helper(&plan_path, || Some(install.clone()), &RealLinks),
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
        relink_helper(&plan_path, || Some(install.clone()), &RealLinks),
        0
    );
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
}
