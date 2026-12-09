//! Switch back, the Reload Shell prompt, `shell.log` in the problems list and the Install
//! folder dialog. Against tempdir installs with a fake elevator: nothing is ever elevated, no
//! process is started, and the real install and the registry are never touched.
#![cfg(windows)]

mod common;

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use common::{H, harness_for, make_junction};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::App;
use nss_editor::config::{Settings, load_settings, save_settings};
use nss_editor::install::history::{self, LinkSet};
use nss_editor::install::{
    Elevate, Elevation, EntryState, FoundBy, Install, LinkOps, PlanError, RealLinks, RelinkPlan,
    build_plan, build_restore_plan, entry_state, execute, write_plan,
};

// The fake elevator ------------------------------------------------------------------------

#[derive(Default)]
struct Seen {
    relinks: usize,
    restarts: Vec<PathBuf>,
}

/// Runs plans on the real tempdir install, making folder links as junctions (no privilege
/// needed); records Restart Explorer requests and starts nothing.
#[derive(Clone)]
struct FakeElevate(Arc<Mutex<Seen>>);

impl Elevate for FakeElevate {
    fn relink(&self, plan_path: &Path, _: Option<isize>) -> Elevation {
        self.0.lock().unwrap().relinks += 1;
        let plan: RelinkPlan =
            serde_json::from_str(&std::fs::read_to_string(plan_path).unwrap()).unwrap();
        Elevation::Done(execute(&plan, &JunctionLinks))
    }

    fn restart_explorer(&self, shell_exe: &Path, _: Option<isize>) -> std::io::Result<()> {
        self.0
            .lock()
            .unwrap()
            .restarts
            .push(shell_exe.to_path_buf());
        Ok(())
    }
}

/// [`RealLinks`], but folder links are junctions. The test plans link folders only.
struct JunctionLinks;

impl LinkOps for JunctionLinks {
    fn state(&self, p: &Path) -> EntryState {
        RealLinks.state(p)
    }

    fn symlink(&self, target: &Path, link: &Path, dir: bool) -> std::io::Result<()> {
        assert!(dir, "the test plans link folders only");
        // `read_link` gives a junction's target as `\\?\C:\...`; mklink wants `C:\...`.
        let t = target.to_string_lossy();
        let plain = Path::new(t.strip_prefix(r"\\?\").unwrap_or(&t));
        if make_junction(plain, link) {
            Ok(())
        } else {
            Err(std::io::Error::other("mklink /J failed"))
        }
    }

    fn unlink(&self, link: &Path, dir: bool) -> std::io::Result<()> {
        RealLinks.unlink(link, dir)
    }

    fn move_to(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        RealLinks.move_to(from, to)
    }

    fn create_dir_all(&self, p: &Path) -> std::io::Result<()> {
        RealLinks.create_dir_all(p)
    }
}

// Fixtures ---------------------------------------------------------------------------------

/// A fake install (`shell.dll`, a real `shell.nss`, `shell.log`, `imports` a junction to an
/// old folder), projects A and B of folders only (`imports`, `themes`), and no open project.
struct Setup {
    _td: tempfile::TempDir,
    root: PathBuf,
    inst: PathBuf,
    data: PathBuf,
    a: PathBuf,
    b: PathBuf,
    seen: Arc<Mutex<Seen>>,
    elevator: FakeElevate,
    h: H,
}

fn folder_project(dir: &Path, tag: &str) {
    for sub in ["imports", "themes"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
        std::fs::write(dir.join(sub).join(format!("{tag}.nss")), "// x\n").unwrap();
    }
}

fn install_at(inst: &Path) -> Install {
    Install {
        dir: inst.to_path_buf(),
        found_by: FoundBy::Registry,
        config_override: None,
    }
}

fn setup_app(build: impl FnOnce(&Path, &Path) -> App) -> Setup {
    let td = tempfile::tempdir().unwrap();
    let root = td.path().to_path_buf();
    let inst = root.join("inst");
    std::fs::create_dir_all(&inst).unwrap();
    std::fs::write(inst.join("shell.dll"), "dll").unwrap();
    std::fs::write(inst.join("shell.nss"), "real").unwrap();
    std::fs::write(inst.join("shell.log"), "earlier run\r\n").unwrap();
    let old = root.join("old_imports");
    std::fs::create_dir_all(&old).unwrap();
    assert!(make_junction(&old, &inst.join("imports")));
    let (a, b) = (root.join("project-a"), root.join("project-b"));
    folder_project(&a, "a");
    folder_project(&b, "b");
    let data = root.join("data");
    let seen = Arc::new(Mutex::new(Seen::default()));
    let elevator = FakeElevate(seen.clone());
    let app = build(&root, &inst)
        .with_install(Some(install_at(&inst)))
        .with_data_dir(data.clone())
        .with_elevator(Box::new(elevator.clone()));
    let h = harness_for(app);
    Setup {
        _td: td,
        root,
        inst,
        data,
        a,
        b,
        seen,
        elevator,
        h,
    }
}

fn setup() -> Setup {
    setup_app(|_, _| App::new(None, None))
}

/// Applies `project` as the Apply dialog does (history first, then the elevator), without the
/// dialog: the test projects have no `shell.nss`, so they can't be opened.
fn apply(s: &Setup, project: &Path) {
    let now = SystemTime::now();
    let plan = build_plan(
        &install_at(&s.inst),
        project,
        &BTreeSet::new(),
        now,
        &s.data,
    )
    .unwrap();
    history::record(&s.data, LinkSet::before(&plan, now)).unwrap();
    let path = write_plan(&s.data, &plan, now).unwrap();
    match s.elevator.relink(&path, None) {
        Elevation::Done(r) => assert!(r.ok, "{r:?}"),
        other => panic!("{other:?}"),
    }
}

fn link_target(p: &Path) -> PathBuf {
    match entry_state(p) {
        EntryState::Link { target, .. } => target,
        other => panic!("{} is {other:?}", p.display()),
    }
}

/// Whether the install's `name` links to `project\name`.
fn links_into(inst: &Path, name: &str, project: &Path) -> bool {
    let target = link_target(&inst.join(name));
    std::fs::canonicalize(target).unwrap() == std::fs::canonicalize(project.join(name)).unwrap()
}

fn open_project_menu(h: &mut H) {
    h.get_all_by_label("Project").next().unwrap().click();
    h.run();
}

fn menu_item(h: &mut H, label: &str) {
    open_project_menu(h);
    h.get_by_label(label).click();
    h.run();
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

/// Every label's text (a `Role::Label` keeps it in `value`).
fn texts(h: &H) -> Vec<String> {
    h.root()
        .children_recursive()
        .filter_map(|n| {
            let n = n.accesskit_node();
            n.label().or_else(|| n.value())
        })
        .collect()
}

fn append(path: &Path, text: &str) {
    std::fs::OpenOptions::new()
        .append(true)
        .open(path)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}

// Switch back ------------------------------------------------------------------------------

#[test]
fn restore_builds_inverse_plan() {
    let mut s = setup();
    apply(&s, &s.a);
    apply(&s, &s.b);
    assert!(links_into(&s.inst, "imports", &s.b) && links_into(&s.inst, "themes", &s.b));
    let sets = history::load(&s.data);
    assert_eq!(sets.len(), 2);

    // The plan for the newest set (recorded before B: A's links) links back to A.
    let plan =
        build_restore_plan(&install_at(&s.inst), &sets[1], SystemTime::now(), &s.data).unwrap();
    let names: Vec<&str> = plan.steps.iter().map(|st| st.name.as_str()).collect();
    assert_eq!(names, ["imports", "scripts", "shell.nss", "themes"]);

    // The list, newest first, names the project each set pointed at and how it differs.
    menu_item(&mut s.h, "Switch back…");
    let mut rows: Vec<String> = texts(&s.h)
        .into_iter()
        .filter(|t| t.starts_with("Links into "))
        .collect();
    // A label's node and its text run both carry the text.
    rows.dedup();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows[0].ends_with("project-a"), "{rows:?}");
    assert!(!rows[1].contains("project-"), "{rows:?}");
    assert_eq!(
        s.h.query_all_by_label("Differs from now: imports, themes")
            .count(),
        2
    );

    // Restore the newest: the confirm table, then the elevator.
    s.h.get_all_by_label("Restore").next().unwrap().click();
    s.h.run();
    s.h.get_by_label("Restore links");
    assert!(s.h.query_all_by_label("link removed").next().is_none());
    s.h.get_by_label("Restore (administrator)").click();
    wait_for(&mut s.h, "applied:");
    assert!(links_into(&s.inst, "imports", &s.a) && links_into(&s.inst, "themes", &s.a));
    assert_eq!(entry_state(&s.inst.join("shell.nss")), EntryState::RealFile);
    assert_eq!(s.seen.lock().unwrap().relinks, 3);

    // The links before the restore (B's) were recorded first: Switch back can undo it.
    let sets = history::load(&s.data);
    assert_eq!(sets.len(), 3);
    let b_imports = sets[2].links["imports"].clone().unwrap();
    assert_eq!(
        std::fs::canonicalize(b_imports).unwrap(),
        std::fs::canonicalize(s.b.join("imports")).unwrap()
    );

    // A successful restore offers the Reload prompt; its default starts nothing.
    s.h.get_by_label("Close").click();
    s.h.run();
    s.h.get_by_label("I'll Ctrl+right-click myself").click();
    s.h.run();
    assert!(s.h.query_by_label("Restart Explorer").is_none());
    assert!(s.seen.lock().unwrap().restarts.is_empty());
}

#[test]
fn restore_unlinks_links_made_since() {
    let s = setup();
    apply(&s, &s.a);
    // The oldest set: before any Apply, `themes` was no link.
    let oldest = history::load(&s.data).remove(0);
    let plan =
        build_restore_plan(&install_at(&s.inst), &oldest, SystemTime::now(), &s.data).unwrap();
    let themes = plan.steps.iter().find(|st| st.name == "themes").unwrap();
    assert_eq!(themes.action, nss_editor::install::Action::Unlink);
    let imports = plan.steps.iter().find(|st| st.name == "imports").unwrap();
    assert!(matches!(
        &imports.action,
        nss_editor::install::Action::Link { target, dir: true } if target.ends_with("old_imports")
    ));
    // A link the set doesn't name at all is removed too.
    let extra = s.root.join("extra_target");
    std::fs::create_dir_all(&extra).unwrap();
    assert!(make_junction(&extra, &s.inst.join("extra")));
    let plan =
        build_restore_plan(&install_at(&s.inst), &oldest, SystemTime::now(), &s.data).unwrap();
    let extra_step = plan.steps.iter().find(|st| st.name == "extra").unwrap();
    assert_eq!(extra_step.action, nss_editor::install::Action::Unlink);
    // A set of another install is refused.
    let mut other = oldest.clone();
    other.install_dir = s.root.join("elsewhere");
    assert!(matches!(
        build_restore_plan(&install_at(&s.inst), &other, SystemTime::now(), &s.data),
        Err(PlanError::InstallDir(_))
    ));
    // A recorded link Apply never makes (a file that is no .nss) is refused.
    let notes = s.root.join("notes.txt");
    std::fs::write(&notes, "x").unwrap();
    let mut bad = oldest.clone();
    bad.links.insert("notes.txt".into(), Some(notes));
    assert_eq!(
        build_restore_plan(&install_at(&s.inst), &bad, SystemTime::now(), &s.data),
        Err(PlanError::NotLinkable("notes.txt".into()))
    );
    // Such a link that is already there, to exactly the recorded target, is kept: the set
    // can still be restored.
    let local = s.root.join("local_target");
    std::fs::create_dir_all(&local).unwrap();
    assert!(make_junction(&local, &s.inst.join("x.local")));
    let mut kept = oldest.clone();
    kept.links
        .insert("x.local".into(), Some(link_target(&s.inst.join("x.local"))));
    let plan = build_restore_plan(&install_at(&s.inst), &kept, SystemTime::now(), &s.data).unwrap();
    let step = plan.steps.iter().find(|st| st.name == "x.local").unwrap();
    assert_eq!(step.action, nss_editor::install::Action::Keep);
    // A different recorded target would make a new such link: refused.
    let mut moved = oldest;
    moved.links.insert("x.local".into(), Some(extra));
    assert_eq!(
        build_restore_plan(&install_at(&s.inst), &moved, SystemTime::now(), &s.data),
        Err(PlanError::NotLinkable("x.local".into()))
    );
}

#[test]
fn restore_refuses_missing_target() {
    let mut s = setup();
    apply(&s, &s.a);
    apply(&s, &s.b);
    std::fs::remove_dir_all(s.a.join("themes")).unwrap();
    let sets = history::load(&s.data);
    let missing = sets[1].links["themes"].clone().unwrap();

    let err =
        build_restore_plan(&install_at(&s.inst), &sets[1], SystemTime::now(), &s.data).unwrap_err();
    let PlanError::Target(name, why) = &err else {
        panic!("{err:?}")
    };
    assert_eq!(name, "themes");
    assert!(why.contains(&missing.display().to_string()), "{why}");

    menu_item(&mut s.h, "Switch back…");
    s.h.get_all_by_label("Restore").next().unwrap().click();
    s.h.run();
    let refusal = format!("Restore refused: {err}; nothing was changed");
    assert!(texts(&s.h).contains(&refusal), "{:?}", texts(&s.h));
    assert!(
        s.h.get_by_label("Restore (administrator)")
            .accesskit_node()
            .is_disabled()
    );
    s.h.get_by_label("Cancel").click();
    s.h.run();
    assert_eq!(s.seen.lock().unwrap().relinks, 2);
    assert!(links_into(&s.inst, "imports", &s.b));
}

// Reload Shell and shell.log ---------------------------------------------------------------

#[test]
fn reload_default_runs_nothing() {
    let mut s = setup();
    menu_item(&mut s.h, "Reload Shell…");
    s.h.get_by_label("Reload Shell");
    s.h.get_by_label("I'll Ctrl+right-click myself").click();
    s.h.run();
    assert!(s.h.query_by_label("Reload Shell").is_none());
    let seen = s.seen.lock().unwrap();
    assert!(seen.restarts.is_empty());
    assert_eq!(seen.relinks, 0);
}

#[test]
fn shell_log_in_problems() {
    let mut s = setup();
    let log = s.inst.join("shell.log");
    menu_item(&mut s.h, "Reload Shell…");
    // Shell writes after the prompt recorded the log's length.
    append(&log, "line 3: unexpected '}'\r\n");
    s.h.get_by_label("Check shell.log").click();
    s.h.run();
    s.h.get_by_label("Shell: line 3: unexpected '}'");
    assert!(s.h.query_by_label_contains("earlier run").is_none());

    // The lines stay until the next check, which reads everything after the same length.
    append(&log, "second\r\n");
    s.h.run();
    assert!(s.h.query_by_label("Shell: second").is_none());
    menu_item(&mut s.h, "Check shell.log");
    s.h.get_by_label("Shell: line 3: unexpected '}'");
    s.h.get_by_label("Shell: second");
}

#[test]
fn no_restart_for_a_hand_picked_install() {
    let mut s = setup();
    let mut install = install_at(&s.inst);
    install.found_by = FoundBy::Manual;
    s.h.state_mut().set_install(Some(install));
    s.h.run();
    menu_item(&mut s.h, "Reload Shell…");
    let button = s.h.get_by_label("Restart Explorer");
    assert!(button.accesskit_node().is_disabled());
    button.click();
    for _ in 0..10 {
        s.h.step();
    }
    assert!(s.seen.lock().unwrap().restarts.is_empty());
}

#[test]
fn a_failed_log_read_clears_the_shell_rows() {
    let mut s = setup();
    let log = s.inst.join("shell.log");
    menu_item(&mut s.h, "Reload Shell…");
    append(&log, "boom\n");
    s.h.get_by_label("Check shell.log").click();
    s.h.run();
    s.h.get_by_label("Shell: boom");

    // A folder where the log was: it can't be read, and it is no missing log.
    std::fs::remove_file(&log).unwrap();
    std::fs::create_dir(&log).unwrap();
    menu_item(&mut s.h, "Check shell.log");
    assert!(s.h.query_by_label("Shell: boom").is_none());
    let status = common::status_text(&s.h);
    assert!(status.contains("Could not read"), "{status}");
}

#[test]
fn changing_the_install_forgets_the_log_mark() {
    let mut s = setup();
    menu_item(&mut s.h, "Reload Shell…");
    s.h.get_by_label("I'll Ctrl+right-click myself").click();
    s.h.run();
    let check_enabled = |h: &mut H| {
        open_project_menu(h);
        let on = !h
            .get_by_label("Check shell.log")
            .accesskit_node()
            .is_disabled();
        h.key_press(eframe::egui::Key::Escape);
        h.run();
        on
    };
    assert!(check_enabled(&mut s.h));
    let inst = s.inst.clone();
    s.h.state_mut().set_install(Some(install_at(&inst)));
    s.h.run();
    assert!(!check_enabled(&mut s.h));
}

#[test]
fn restart_explorer_checks_the_log_after_3_s() {
    let mut s = setup();
    let log = s.inst.join("shell.log");
    menu_item(&mut s.h, "Reload Shell…");
    s.h.get_by_label("Restart Explorer").click();
    // The request runs on a thread; its outcome schedules the check.
    wait_for(&mut s.h, "shell.log is checked in 3 seconds");
    assert_eq!(
        s.seen.lock().unwrap().restarts,
        [s.inst.join("shell.exe")],
        "the install's shell.exe"
    );
    append(&log, "after restart\n");
    s.h.run();
    assert!(s.h.query_by_label("Shell: after restart").is_none());
    std::thread::sleep(Duration::from_millis(3100));
    wait_for(&mut s.h, "Shell: after restart");
}

#[test]
fn reload_after_saving_the_active_project() {
    // The `config` override names the project's shell.nss: Shell loads this project.
    let project_td = tempfile::tempdir().unwrap();
    common::copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user"),
        project_td.path(),
    );
    let project = project_td.path().to_path_buf();
    let mut s = setup_app(|_, _| App::new(Some(project.clone()), None));
    let mut install = install_at(&s.inst);
    install.config_override = Some(project.join("shell.nss"));
    s.h.state_mut().set_install(Some(install));
    s.h.run();

    common::open_develop(&mut s.h);
    common::type_in_editor(&mut s.h, "x");
    s.h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::S);
    s.h.run();
    s.h.get_by_label("Reload Shell");
    s.h.get_by_label("Don't ask again after saving (this session)")
        .click();
    s.h.run();
    s.h.get_by_label("I'll Ctrl+right-click myself").click();
    s.h.run();

    common::type_in_editor(&mut s.h, "y");
    s.h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::S);
    s.h.run();
    assert!(s.h.query_by_label("Reload Shell").is_none());
    assert_eq!(s.h.state().workspace().unwrap().dirty_files().len(), 0);
}

#[test]
fn no_reload_prompt_after_saving_an_inactive_project() {
    let project_td = tempfile::tempdir().unwrap();
    common::copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user"),
        project_td.path(),
    );
    let project = project_td.path().to_path_buf();
    let mut s = setup_app(|_, _| App::new(Some(project.clone()), None));
    common::open_develop(&mut s.h);
    common::type_in_editor(&mut s.h, "x");
    s.h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, eframe::egui::Key::S);
    s.h.run();
    assert!(s.h.query_by_label("Reload Shell").is_none());
}

/// A hand-picked folder that is the detected install (the detector with default settings finds
/// it) is trusted like it: Apply, Switch back and Restart Explorer work, and no warning shows.
/// Any other hand-picked folder disables all three before any UAC prompt.
#[test]
fn hand_picked_install_is_trusted_only_when_it_is_the_detected_one() {
    let mut s = setup_app(|root, _| {
        let inst = root.join("inst");
        App::new(None, None).with_detector(move |settings: &Settings| {
            Some(match &settings.install_dir {
                Some(dir) => Install {
                    dir: dir.clone(),
                    found_by: FoundBy::Manual,
                    config_override: None,
                },
                None => install_at(&inst),
            })
        })
    });
    // A project that can be opened, and isn't active.
    std::fs::write(s.a.join("shell.nss"), "// a\n").unwrap();
    s.h.state_mut().open_project(&s.a).unwrap();
    let other = s.root.join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("shell.dll"), "dll").unwrap();
    const WARNING: &str = "Apply and Switch back work only";

    let manual = |dir: &Path| Install {
        dir: dir.to_path_buf(),
        found_by: FoundBy::Manual,
        config_override: None,
    };
    for (dir, trusted) in [(s.inst.clone(), true), (other, false)] {
        s.h.state_mut().set_install(Some(manual(&dir)));
        s.h.run();
        open_project_menu(&mut s.h);
        for item in ["Apply…", "Switch back…"] {
            assert_eq!(
                s.h.get_by_label(item).accesskit_node().is_disabled(),
                !trusted,
                "{item} for {}",
                dir.display()
            );
        }
        s.h.get_by_label("Reload Shell…").click();
        s.h.run();
        assert_eq!(
            s.h.get_by_label("Restart Explorer")
                .accesskit_node()
                .is_disabled(),
            !trusted
        );
        s.h.get_by_label("I'll Ctrl+right-click myself").click();
        s.h.run();
        menu_item(&mut s.h, "Install folder…");
        assert_eq!(
            s.h.query_by_label_contains(WARNING).is_some(),
            !trusted,
            "{}",
            dir.display()
        );
        s.h.get_by_label("Close").click();
        s.h.run();
    }
    assert!(s.seen.lock().unwrap().restarts.is_empty());
}

/// The active marker and the registry's `config` override are read again as the Project menu
/// opens (another program may have changed them), but not on other frames.
#[test]
fn project_menu_refreshes_the_active_marker() {
    let config_override: Arc<Mutex<Option<PathBuf>>> = Arc::default();
    let shared = config_override.clone();
    let mut s = setup_app(move |root, _| {
        let inst = root.join("inst");
        App::new(None, None).with_detector(move |settings: &Settings| {
            Some(Install {
                dir: settings.install_dir.clone().unwrap_or(inst.clone()),
                found_by: FoundBy::Registry,
                config_override: shared.lock().unwrap().clone(),
            })
        })
    });
    std::fs::write(s.a.join("shell.nss"), "// a\n").unwrap();
    s.h.state_mut().open_project(&s.a).unwrap();
    s.h.run();
    let active = |s: &Setup| s.h.state().window_title().contains("(active)");
    assert!(!active(&s));

    *config_override.lock().unwrap() = Some(s.a.join("shell.nss"));
    for _ in 0..5 {
        s.h.step();
    }
    assert!(!active(&s), "read only as the menu opens");
    open_project_menu(&mut s.h);
    assert!(active(&s));
    assert!(s.h.get_by_label("Apply…").accesskit_node().is_disabled());
    s.h.key_press(eframe::egui::Key::Escape);
    s.h.run();

    *config_override.lock().unwrap() = None;
    s.h.run();
    assert!(active(&s));
    open_project_menu(&mut s.h);
    assert!(!active(&s));
}

/// With no install, "Open active project" says so instead of blaming the install's files.
#[test]
fn open_active_project_without_an_install() {
    let mut h = harness_for(App::new(None, None));
    menu_item(&mut h, "Open active project");
    h.get_by_label("No Shell install was found");
    assert!(h.query_by_label_contains("holds real files").is_none());
}

// The Install folder setting ---------------------------------------------------------------

#[test]
fn install_folder_reset_redetects() {
    let config_td = tempfile::tempdir().unwrap();
    let config = config_td.path().to_path_buf();
    let mut s = setup_app(|root, _| {
        let found = root.join("detected");
        std::fs::create_dir_all(&found).unwrap();
        std::fs::write(found.join("shell.dll"), "dll").unwrap();
        App::new(None, Some(config.clone())).with_detector(move |settings: &Settings| {
            Some(match &settings.install_dir {
                Some(dir) => Install {
                    dir: dir.clone(),
                    found_by: FoundBy::Manual,
                    config_override: None,
                },
                None => install_at(&found),
            })
        })
    });
    save_settings(
        &config,
        &Settings {
            install_dir: Some(s.inst.clone()),
            ..Settings::default()
        },
    )
    .unwrap();

    menu_item(&mut s.h, "Install folder…");
    s.h.get_by_label(&s.inst.display().to_string());
    s.h.get_by_label("Found in the registry");
    s.h.get_by_label("Reset").click();
    s.h.run();

    assert_eq!(load_settings(&config).install_dir, None);
    let detected = s.root.join("detected");
    assert_eq!(
        s.h.state().install().map(|i| i.dir.clone()),
        Some(detected.clone())
    );
    s.h.get_by_label(&detected.display().to_string());
}
