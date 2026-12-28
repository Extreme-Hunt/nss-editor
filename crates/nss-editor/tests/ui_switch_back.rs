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

use common::{
    H, SHARE, click_in_list, harness_for, link_by_device, link_to, list_rows, make_junction,
};
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::App;
use nss_editor::config::{Settings, load_settings, save_settings};
use nss_editor::install::history::{self, LinkSet};
use nss_editor::install::{
    Action, Elevate, Elevation, EntryState, FoundBy, Install, LinkOps, Live, PlanError, PlanFile,
    RealLinks, RelinkPlan, build_plan, build_restore_plan, entry_state, execute, relink_helper,
    result_path, write_plan,
};

// The fake elevator ------------------------------------------------------------------------

#[derive(Default)]
struct Seen {
    relinks: usize,
    restarts: Vec<PathBuf>,
    /// How the next one ends, without anything being run.
    ends: Option<Elevation>,
}

/// Runs plans on the real tempdir install, making folder links as junctions (no privilege
/// needed); records Restart Explorer requests and starts nothing.
#[derive(Clone)]
struct FakeElevate(Arc<Mutex<Seen>>);

impl Elevate for FakeElevate {
    fn relink(&self, plan: &PlanFile, _: Option<isize>) -> Elevation {
        let mut seen = self.0.lock().unwrap();
        seen.relinks += 1;
        if let Some(end) = seen.ends.take() {
            return end;
        }
        let plan: RelinkPlan =
            serde_json::from_str(&std::fs::read_to_string(&plan.path).unwrap()).unwrap();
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

/// [`RealLinks`], but folder links are junctions, and file links fail.
struct JunctionLinks;

impl LinkOps for JunctionLinks {
    fn state(&self, p: &Path) -> EntryState {
        RealLinks.state(p)
    }

    fn symlink(&self, target: &Path, link: &Path, dir: bool) -> std::io::Result<()> {
        // A file link needs a privilege: the plan fails there, and is undone.
        if !dir {
            return Err(std::io::Error::other("no privilege for a file link"));
        }
        // `read_link` gives a junction's target as `\\?\C:\...`; mklink wants `C:\...`.
        let t = target.to_string_lossy();
        let plain = Path::new(t.strip_prefix(r"\\?\").unwrap_or(&t));
        if entry_state(link) != EntryState::Missing {
            return Err(std::io::ErrorKind::AlreadyExists.into());
        }
        link_to(link, plain.to_str().unwrap());
        Ok(())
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
    let helper_finds = install_at(&inst);
    let app = build(&root, &inst)
        .with_helper_detector(move || Some(helper_finds.clone()))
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
    history::record(&s.data, LinkSet::before(&plan, now), None).unwrap();
    let written = write_plan(&s.data, &plan, now).unwrap();
    match s.elevator.relink(&written, None) {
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

fn open_shell_menu(h: &mut H) {
    common::open_more(h, &["Shell"]);
}

fn menu_item(h: &mut H, label: &str) {
    let menu = match label {
        "Open active project" => "File",
        _ => "Shell",
    };
    common::open_more(h, &[menu]);
    // The start screen may have a button of the same name, off without an install.
    let enabled = |i: &egui_kittest::Node| !i.accesskit_node().is_disabled();
    h.get_all_by_label(label).find(enabled).unwrap().click();
    h.run();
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

/// What the list of Switch back says of each entry.
fn links(h: &H) -> Vec<String> {
    let rows = list_rows(h, "Earlier links").into_iter();
    rows.map(|(_, about)| about).collect()
}

/// Chooses the last entry of Switch back; two of the same second have the same name.
fn choose_oldest(h: &mut H) {
    let list = h.get_by_role_and_label(Role::ListBox, "Earlier links");
    let rows = list.query_all_by_role(Role::ListBoxOption);
    rows.last().unwrap().click();
    h.run();
}

/// What the open page says of the install's entries.
fn entries(h: &mut H) -> Vec<(String, String)> {
    click_in_list(h, "Parts", "Changes");
    list_rows(h, "Entries")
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
    let sets = history::load(&s.data).unwrap();
    assert_eq!(sets.len(), 2);

    // The plan for the newest set (recorded before B: A's links) links back to A.
    let plan =
        build_restore_plan(&install_at(&s.inst), &sets[1], SystemTime::now(), &s.data).unwrap();
    let names: Vec<&str> = plan.steps.iter().map(|st| st.name.as_str()).collect();
    assert_eq!(names, ["imports", "scripts", "shell.nss", "themes"]);

    // The list, newest first, names the project each set pointed at and how it differs.
    menu_item(&mut s.h, "Switch back…");
    let rows = links(&s.h);
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows[0].starts_with("Links into ") && rows[0].contains("project-a"));
    assert!(!rows[1].contains("project-"), "{rows:?}");
    for row in &rows {
        assert!(
            row.ends_with("Differs from now: imports, themes"),
            "{rows:?}"
        );
    }
    // The chosen one, the newest at first, in full.
    s.h.get_by_label("Differs from now: imports, themes");
    s.h.get_by_label_contains("project-a");

    // Restore the newest: the confirm table, then the elevator.
    s.h.get_all_by_label("Restore").next().unwrap().click();
    s.h.run();
    assert!(s.h.query_all_by_label("Restore links").next().is_some());
    for (name, _) in entries(&mut s.h) {
        click_in_list(&mut s.h, "Entries", &name);
        assert!(s.h.query_all_by_label("link removed").next().is_none());
    }
    s.h.get_by_label("Restore (administrator)").click();
    wait_for(&mut s.h, "Applied:");
    assert!(links_into(&s.inst, "imports", &s.a) && links_into(&s.inst, "themes", &s.a));
    assert_eq!(entry_state(&s.inst.join("shell.nss")), EntryState::RealFile);
    assert_eq!(s.seen.lock().unwrap().relinks, 3);

    // The links before the restore (B's) were recorded first: Switch back can undo it.
    let sets = history::load(&s.data).unwrap();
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
    let oldest = history::load(&s.data).unwrap().remove(0);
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
    let sets = history::load(&s.data).unwrap();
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
    let refusal = format!("Restore refused: {err}; the install was not changed");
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
    let picked = s.root.join("picked");
    std::fs::create_dir_all(&picked).unwrap();
    std::fs::write(picked.join("shell.dll"), "dll").unwrap();
    let mut install = install_at(&picked);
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
        open_shell_menu(h);
        let on = !h
            .get_by_label("Check shell.log")
            .accesskit_node()
            .is_disabled();
        common::close_menus(h);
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
fn the_top_bar_says_whether_the_project_is_live() {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), "item(title='x')\n").unwrap();
    let project = td.path().to_path_buf();
    let mut s = setup_app(|_, _| App::new(Some(project.clone()), None));
    // The names, which are the whole sentences.
    let status = |s: &Setup| {
        let bar = s.h.get_by_label("Top bar");
        let names = bar.children_recursive();
        let names = names.filter_map(|n| {
            let n = n.accesskit_node();
            n.label().or_else(|| n.value())
        });
        names.collect::<Vec<_>>().join(" | ")
    };
    assert!(
        status(&s).contains("Not live: Apply to use it"),
        "{}",
        status(&s)
    );

    let mut install = install_at(&s.inst);
    install.config_override = Some(project.join("shell.nss"));
    s.h.state_mut().set_install(Some(install));
    s.h.run();
    assert!(
        status(&s).contains("Live: saving is enough"),
        "{}",
        status(&s)
    );

    let mut install = install_at(&s.inst);
    install.config_override = Some(s.a.join("shell.nss"));
    s.h.state_mut().set_install(Some(install));
    s.h.run();
    assert!(status(&s).contains("Not live"), "{}", status(&s));

    s.h.state_mut().set_install(None);
    s.h.run();
    assert!(!status(&s).contains("ive"), "{}", status(&s));
}

/// A link changed behind the editor's back shows once its window is used again.
#[test]
fn live_is_read_again_when_the_window_gets_the_focus() {
    let mut s = setup_app(|_, _| App::new(None, None));
    // A folder of that name can stand in for the file: a junction needs no privilege.
    let project = s.root.join("project-c");
    std::fs::create_dir_all(project.join("sub")).unwrap();
    std::fs::write(project.join("shell.nss"), "item(title='x')\n").unwrap();
    common::open_project(&mut s.h, &project);
    s.h.run();
    assert_eq!(*s.h.state().live(), Live::No);
    std::fs::remove_file(s.inst.join("shell.nss")).unwrap();
    assert!(make_junction(
        &project.join("sub"),
        &s.inst.join("shell.nss")
    ));
    s.h.input_mut()
        .events
        .push(eframe::egui::Event::WindowFocused(true));
    s.h.run();
    assert!(matches!(s.h.state().live(), Live::Yes { .. }));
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

/// A hand-picked folder that is the install the helper finds is trusted like it: Apply, Switch back and Restart Explorer work, and no warning shows.
/// Any other folder disables all three before any UAC prompt, also one the registry names: a
/// user-level program can register it under HKCU.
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
    common::open_project(&mut s.h, &s.a);
    let other = s.root.join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("shell.dll"), "dll").unwrap();
    const WARNING: &str = "Apply and Switch back work only";

    let manual = |dir: &Path| Install {
        dir: dir.to_path_buf(),
        found_by: FoundBy::Manual,
        config_override: None,
    };
    for (install, trusted) in [
        (manual(&s.inst), true),
        (manual(&other), false),
        (install_at(&other), false),
    ] {
        let dir = install.dir.clone();
        s.h.state_mut().set_install(Some(install));
        s.h.run();
        open_shell_menu(&mut s.h);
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

/// The active marker and the registry's `config` override are read again as the More menu
/// opens (another program may have changed them), but not on other frames.
#[test]
fn more_refreshes_the_active_marker() {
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
    common::open_project(&mut s.h, &s.a);
    s.h.run();
    let active = |s: &Setup| s.h.state().window_title().contains("(active)");
    assert!(!active(&s));

    *config_override.lock().unwrap() = Some(s.a.join("shell.nss"));
    for _ in 0..5 {
        s.h.step();
    }
    assert!(!active(&s), "read only as the menu opens");
    common::open_more(&mut s.h, &[]);
    assert!(active(&s));
    common::close_menus(&mut s.h);

    *config_override.lock().unwrap() = None;
    s.h.run();
    assert!(active(&s));
    common::open_more(&mut s.h, &[]);
    assert!(!active(&s));
}

/// With no install, "Open active project" says so instead of blaming the install's files.
#[test]
fn open_active_project_without_an_install() {
    let mut h = harness_for(App::new(None, None));
    menu_item(&mut h, "Open active project");
    assert!(common::status_text(&h).contains("No Shell install was found"));
    assert!(h.query_by_label_contains("holds real files").is_none());
}

/// With Shell's own files in use it says where the way to a copy of them is.
#[test]
fn open_active_project_with_shells_own_files() {
    let td = tempfile::tempdir().unwrap();
    let install = install_at(td.path());
    let mut h = harness_for(App::new(None, None).with_install(Some(install)));
    menu_item(&mut h, "Open active project");
    let said = common::status_text(&h);
    assert!(
        said.contains("choose More > File > Start from Shell's current menu"),
        "{said}"
    );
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

// On disk: real entries out and back ---------------------------------------------------------

/// Every file under `dir` with its bytes, without following links.
fn files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        match entry_state(&e.path()) {
            EntryState::RealDir => out.extend(files(&e.path())),
            EntryState::RealFile => out.push((e.path(), std::fs::read(e.path()).unwrap())),
            _ => {}
        }
    }
    out.sort();
    out
}

/// A plain install: `imports` and `themes` are real folders with files in them.
fn plain_install(s: &Setup) {
    std::fs::remove_dir(s.inst.join("imports")).unwrap();
    for sub in ["imports", "themes"] {
        std::fs::create_dir_all(s.inst.join(sub).join("deep")).unwrap();
        std::fs::write(s.inst.join(sub).join("deep").join("own.nss"), sub).unwrap();
    }
}

/// Runs `plan` through the elevated helper's own code, as the app does: history first.
fn run_helper(s: &Setup, plan: &RelinkPlan, now: SystemTime) -> (i32, String) {
    history::record(&s.data, LinkSet::before(plan, now), None).unwrap();
    let written = write_plan(&s.data, plan, now).unwrap();
    let code = relink_helper(
        &written.path,
        &written.hash,
        || Some(install_at(&s.inst)),
        &JunctionLinks,
    );
    (
        code,
        std::fs::read_to_string(result_path(&written.path)).unwrap(),
    )
}

/// Folders of the project that was live lead to other computers: one that is there and one that
/// isn't. Shell could use them, so switching back makes the same links, and looks at neither.
#[test]
fn links_to_other_computers_are_put_back() {
    let mut s = setup();
    let there = s.root.join("there");
    std::fs::create_dir(&there).unwrap();
    for name in ["imports", "themes"] {
        std::fs::remove_dir_all(s.a.join(name)).unwrap();
    }
    link_to(&s.a.join("imports"), SHARE);
    link_by_device(&s.a.join("themes"), &there);
    std::fs::remove_dir(s.inst.join("imports")).unwrap();
    for name in ["imports", "themes"] {
        link_to(&s.inst.join(name), s.a.join(name).to_str().unwrap());
    }
    apply(&s, &s.b);
    assert!(links_into(&s.inst, "imports", &s.b) && links_into(&s.inst, "themes", &s.b));

    // Not with `links_into`, which follows them.
    let is_back = |s: &Setup, name| link_target(&s.inst.join(name)) == s.a.join(name);
    let set = history::load(&s.data).unwrap().pop().unwrap();
    let now = SystemTime::now();
    let plan = build_restore_plan(&install_at(&s.inst), &set, now, &s.data).unwrap();
    let (code, report) = run_helper(&s, &plan, now);
    assert_eq!(code, 0, "{report}");
    assert!(is_back(&s, "imports") && is_back(&s, "themes"));

    // And by the list.
    apply(&s, &s.b);
    menu_item(&mut s.h, "Switch back…");
    restore_chosen(&mut s.h);
    s.h.get_by_label("Restore (administrator)").click();
    wait_for(&mut s.h, "Applied:");
    assert!(is_back(&s, "imports"));
}

/// The install linked to another computer itself, also in a history of before kinds were recorded.
#[test]
fn an_entry_that_links_to_a_share_is_put_back() {
    let s = setup();
    std::fs::remove_dir(s.inst.join("imports")).unwrap();
    let share = format!(r"{SHARE}\imports");
    link_to(&s.inst.join("imports"), &share);
    apply(&s, &s.b);
    let mut set = history::load(&s.data).unwrap().pop().unwrap();
    assert!(set.folders.as_ref().unwrap().contains("imports"));
    for folders in [set.folders.take(), None] {
        set.folders = folders;
        let now = SystemTime::now();
        let plan = build_restore_plan(&install_at(&s.inst), &set, now, &s.data).unwrap();
        let (code, report) = run_helper(&s, &plan, now);
        assert_eq!(code, 0, "{report}");
        assert_eq!(link_target(&s.inst.join("imports")), Path::new(&share));
        apply(&s, &s.b);
    }
}

/// A drive letter that a share is mapped to is only known to the user, not to the administrator
/// the helper runs as: there the recorded target is on no drive at all.
#[test]
fn a_link_to_a_drive_the_helper_does_not_know_is_put_back() {
    let s = setup();
    let letters = ('D'..='Z').rev();
    let unknown = |l: &char| nss_model::links::drive_type(*l as u8) == 1; // DRIVE_NO_ROOT_DIR
    let letter = letters.into_iter().find(unknown).unwrap();
    let target = format!(r"{letter}:\imports");
    std::fs::remove_dir(s.inst.join("imports")).unwrap();
    link_to(&s.inst.join("imports"), &target);
    apply(&s, &s.b);
    let now = SystemTime::now();
    // What the app makes, which sees the drive.
    let mut plan = build_plan(&install_at(&s.inst), &s.a, &BTreeSet::new(), now, &s.data).unwrap();
    plan.steps.retain(|step| step.name == "imports");
    let link = |target: String| Action::Link {
        target: target.into(),
        dir: true,
    };
    for (to, restore, why) in [
        (target.clone(), false, "does not exist"),
        (format!(r"{letter}:\other"), true, "not in the link history"),
        (
            s.inst.join("other").display().to_string(),
            true,
            "is inside the install folder",
        ),
    ] {
        plan.steps[0].action = link(to);
        plan.restore = restore;
        let (code, report) = run_helper(&s, &plan, now);
        assert_eq!(code, 2, "{report}");
        assert!(report.contains(why), "{report}");
    }
    plan.steps[0].action = link(target.clone());
    let (code, report) = run_helper(&s, &plan, now);
    assert_eq!(code, 0, "{report}");
    assert_eq!(link_target(&s.inst.join("imports")), Path::new(&target));
}

/// Links the app never makes: once one is removed, "Switch back" could not make it again, and
/// would refuse all of that entry of the history.
#[test]
fn a_link_that_can_not_be_made_again_is_never_removed() {
    let s = setup();
    apply(&s, &s.a);
    let old = history::load(&s.data).unwrap().pop().unwrap();
    let folder = s.root.join("local");
    std::fs::create_dir(&folder).unwrap();
    for name in ["x.local", ".old"] {
        assert!(make_junction(&folder, &s.inst.join(name)));
    }
    let now = SystemTime::now();
    let plan = build_restore_plan(&install_at(&s.inst), &old, now, &s.data).unwrap();
    for name in ["x.local", ".old"] {
        let step = plan.steps.iter().find(|s| s.name == name).unwrap();
        assert_eq!(step.action, Action::Keep, "{name}");
    }
    let (code, report) = run_helper(&s, &plan, now);
    assert_eq!(code, 0, "{report}");
    let set = history::load(&s.data).unwrap().pop().unwrap();
    build_restore_plan(&install_at(&s.inst), &set, now, &s.data).unwrap();
}

/// The mark of a restore doesn't open a way to link something new.
#[test]
fn a_plan_that_only_says_it_is_a_restore_is_refused() {
    let s = setup();
    apply(&s, &s.a);
    apply(&s, &s.b);
    let set = history::load(&s.data).unwrap().pop().unwrap();
    let now = SystemTime::now();
    let real = build_restore_plan(&install_at(&s.inst), &set, now, &s.data).unwrap();
    let before = files(&s.inst);
    for (target, restore, why) in [
        (format!(r"{SHARE}\imports"), true, "not in the link history"),
        (format!(r"{SHARE}\imports"), false, "does not exist"),
        // Nor something new on this one.
        (
            s.b.join("themes").display().to_string(),
            true,
            "not in the link history",
        ),
    ] {
        let mut plan = real.clone();
        plan.restore = restore;
        let step = plan.steps.iter_mut().find(|s| s.name == "imports");
        step.unwrap().action = Action::Link {
            target: target.into(),
            dir: true,
        };
        let (code, report) = run_helper(&s, &plan, now);
        assert_eq!(code, 2, "{report}");
        assert!(report.contains(why), "{report}");
        assert_eq!(files(&s.inst), before);
        assert!(links_into(&s.inst, "imports", &s.b));
    }
    // Each link of it was recorded, but never together.
    let mut mixed = real.clone();
    mixed
        .steps
        .iter_mut()
        .find(|s| s.name == "imports")
        .unwrap()
        .action = Action::Link {
        target: s.root.join("old").join("imports"),
        dir: true,
    };
    let (code, report) = run_helper(&s, &mixed, now);
    assert_eq!(code, 2, "{report}");
    // Without a history nothing is known.
    let written = write_plan(&s.data, &real, now).unwrap();
    std::fs::remove_file(history::path(&s.data)).unwrap();
    let install = || Some(install_at(&s.inst));
    let code = relink_helper(&written.path, &written.hash, install, &JunctionLinks);
    assert_eq!(code, 2);
}

/// Apply moves the real folders to the backup and links the project; restoring the entry
/// recorded before it leaves the install exactly as it was.
#[test]
fn apply_then_restore_on_disk() {
    let s = setup();
    plain_install(&s);
    let before = files(&s.inst);
    let project_before = files(&s.a);
    let install = install_at(&s.inst);

    let now = SystemTime::now();
    let plan = build_plan(&install, &s.a, &BTreeSet::new(), now, &s.data).unwrap();
    let (code, report) = run_helper(&s, &plan, now);
    assert_eq!(code, 0, "{report}");
    assert!(links_into(&s.inst, "imports", &s.a) && links_into(&s.inst, "themes", &s.a));
    assert_eq!(
        std::fs::read(plan.backup_dir.join("imports").join("deep").join("own.nss")).unwrap(),
        b"imports"
    );

    let set = history::load(&s.data).unwrap().remove(0);
    let later = now + Duration::from_secs(60);
    let restore = build_restore_plan(&install, &set, later, &s.data).unwrap();
    let (code, report) = run_helper(&s, &restore, later);
    assert_eq!(code, 0, "{report}");
    assert_eq!(files(&s.inst), before);
    assert_eq!(entry_state(&s.inst.join("themes")), EntryState::RealDir);
    assert_eq!(files(&s.a), project_before, "the project was touched");

    // Out and back once more: the first set now finds the folders in the second backup.
    let again = later + Duration::from_secs(60);
    let plan = build_plan(&install, &s.b, &BTreeSet::new(), again, &s.data).unwrap();
    assert_eq!(run_helper(&s, &plan, again).0, 0);
    let last = again + Duration::from_secs(60);
    let restore = build_restore_plan(&install, &set, last, &s.data).unwrap();
    assert_eq!(run_helper(&s, &restore, last).0, 0);
    assert_eq!(files(&s.inst), before);
}

/// A step that fails after real folders were moved and links made: everything goes back.
#[test]
fn a_failed_apply_rolls_back_on_disk() {
    let s = setup();
    plain_install(&s);
    // A file link: `JunctionLinks` fails there, after `imports` and before `themes`.
    std::fs::write(s.a.join("shell.nss"), "// a\n").unwrap();
    let before = files(&s.inst);
    let now = SystemTime::now();
    let plan = build_plan(&install_at(&s.inst), &s.a, &BTreeSet::new(), now, &s.data).unwrap();
    let (code, report) = run_helper(&s, &plan, now);
    assert_eq!(code, 1, "{report}");
    assert!(report.contains("no privilege for a file link"), "{report}");
    assert!(report.contains(r#""rolled_back": true"#), "{report}");
    assert_eq!(files(&s.inst), before);
    assert_eq!(entry_state(&s.inst.join("imports")), EntryState::RealDir);
    assert_eq!(files(&plan.backup_dir), []);
}

/// The helper moves nothing back through a link in the user-writable data folder.
#[test]
fn helper_refuses_a_linked_backup() {
    let s = setup();
    plain_install(&s);
    let install = install_at(&s.inst);
    let now = SystemTime::now();
    let plan = build_plan(&install, &s.a, &BTreeSet::new(), now, &s.data).unwrap();
    assert_eq!(run_helper(&s, &plan, now).0, 0);
    let set = history::load(&s.data).unwrap().remove(0);
    let later = now + Duration::from_secs(60);
    let restore = build_restore_plan(&install, &set, later, &s.data).unwrap();
    // The backup folder is swapped for a junction to a copy of it.
    let elsewhere = s.root.join("elsewhere");
    std::fs::rename(&plan.backup_dir, &elsewhere).unwrap();
    assert!(make_junction(&elsewhere, &plan.backup_dir));
    let held = files(&elsewhere);
    let (code, report) = run_helper(&s, &restore, later);
    assert_eq!(code, 2, "{report}");
    assert!(report.contains("is a link or junction"), "{report}");
    assert!(links_into(&s.inst, "imports", &s.a));
    assert_eq!(files(&elsewhere), held);
}

/// The Restore dialog says what it moves back, and from where; the list then has nothing to
/// restore for that entry, and Cancel leads back to the list.
#[test]
fn restore_brings_real_folders_back() {
    let mut s = setup();
    plain_install(&s);
    let before = files(&s.inst);
    apply(&s, &s.a);
    let set = history::load(&s.data).unwrap().remove(0);
    menu_item(&mut s.h, "Switch back…");
    s.h.get_by_label("Differs from now: imports, themes");
    s.h.get_by_label("Restore").click();
    s.h.run();
    entries(&mut s.h);
    click_in_list(&mut s.h, "Entries", "imports");
    let from = s.data.join("backups").join(&set.time).join("imports");
    s.h.get_by_label(&format!("real folder, moved back from {}", from.display()));
    s.h.key_press(eframe::egui::Key::Escape);
    s.h.run();
    s.h.get_by_label("Switch back");
    s.h.get_by_label("Restore").click();
    s.h.run();
    s.h.get_by_label("Restore (administrator)").click();
    wait_for(&mut s.h, "Applied: 2 entries changed");
    assert_eq!(files(&s.inst), before);
    s.h.get_by_label("Close").click();
    s.h.run();
    s.h.get_by_label("I'll Ctrl+right-click myself").click();
    s.h.run();

    menu_item(&mut s.h, "Switch back…");
    assert!(links(&s.h).iter().any(|l| l.ends_with("Same as now")));
    choose_oldest(&mut s.h);
    let oldest = s.h.get_by_label("Restore");
    assert!(oldest.accesskit_node().is_disabled());
}

/// A real entry whose backup is gone can't come back: the dialog warns that it will be missing.
#[test]
fn restore_warns_when_a_backup_is_gone() {
    let mut s = setup();
    plain_install(&s);
    apply(&s, &s.a);
    std::fs::remove_dir_all(s.data.join("backups")).unwrap();
    menu_item(&mut s.h, "Switch back…");
    s.h.get_by_label("Restore").click();
    s.h.run();
    click_in_list(&mut s.h, "Checks", "imports will be missing");
    s.h.get_by_label(
        "imports was a real entry then, but no backup of it was found: it will be missing.",
    );
}

#[test]
fn switch_back_reports_a_damaged_history() {
    let mut s = setup();
    std::fs::create_dir_all(&s.data).unwrap();
    let file = history::path(&s.data);
    std::fs::write(&file, [0u8; 400]).unwrap();
    menu_item(&mut s.h, "Switch back…");
    s.h.get_by_label_contains(&format!(
        "The link history {} can't be read",
        file.display()
    ));
    assert!(s.h.query_by_label_contains("No earlier links").is_none());
    assert!(s.h.get_by_label("Close").accesskit_node().is_focused());
    assert_eq!(std::fs::read(&file).unwrap(), [0u8; 400]);
}

/// Every install dialog keeps its buttons inside a small, zoomed window.
#[test]
fn the_other_dialogs_fit_small_windows() {
    let size = eframe::egui::vec2(507.0, 373.0);
    let window = eframe::egui::Rect::from_min_size(eframe::egui::Pos2::ZERO, size);
    let mut s = setup();
    for _ in 0..4 {
        apply(&s, &s.a);
        apply(&s, &s.b);
    }
    for (item, buttons) in [
        ("Switch back…", vec!["Close"]),
        (
            "Reload Shell…",
            vec!["I'll Ctrl+right-click myself", "Check shell.log"],
        ),
        ("Install folder…", vec!["Choose folder…", "Reset", "Close"]),
    ] {
        s.h.set_size(eframe::egui::vec2(1200.0, 800.0));
        s.h.run();
        menu_item(&mut s.h, item);
        s.h.set_size(size);
        s.h.run();
        s.h.run();
        for b in &buttons {
            let rect = s.h.get_by_label(b).rect();
            assert!(window.contains_rect(rect), "{item} {b} {rect:?}");
        }
        s.h.key_press(eframe::egui::Key::Escape);
        s.h.run();
    }
}

// The page of a restore ---------------------------------------------------------------------

/// Without a project, too: the page is about the install.
#[test]
fn cancelling_a_restore_leads_back_to_the_list() {
    let mut s = setup();
    apply(&s, &s.a);
    menu_item(&mut s.h, "Switch back…");
    s.h.get_by_role_and_label(Role::Dialog, "Switch back");
    s.h.get_by_label("Restore").click();
    s.h.run();
    assert!(s.h.query_by_role(Role::Dialog).is_none());
    // Not from here: it is what the list is for.
    assert!(s.h.query_by_label("Switch back…").is_none());
    s.h.get_by_label("Cancel").click();
    s.h.run();
    s.h.get_by_role_and_label(Role::Dialog, "Switch back");
    s.h.get_by_label("Close").click();
    s.h.run();
    assert!(s.h.query_by_role(Role::Dialog).is_none());
    assert!(s.h.query_all_by_label("Restore links").next().is_none());
    assert_eq!(s.seen.lock().unwrap().relinks, 1);
}

/// The one that is chosen is restored, not the newest.
#[test]
fn an_older_entry_can_be_chosen() {
    let mut s = setup();
    apply(&s, &s.a);
    apply(&s, &s.b);
    menu_item(&mut s.h, "Switch back…");
    choose_oldest(&mut s.h);
    s.h.get_by_label("Restore").click();
    s.h.run();
    let all = entries(&mut s.h);
    let themes = all.iter().find(|e| e.0 == "themes").unwrap();
    assert_eq!(themes.1, "Link, then nothing");
    let imports = all.iter().find(|e| e.0 == "imports").unwrap();
    assert_eq!(imports.1, "Link, then another link");
}

// Reload Shell after a restore ---------------------------------------------------------------

/// The result of a restore that changed the install: nobody was asked to reload Shell yet.
fn restored() -> Setup {
    let mut s = setup();
    apply(&s, &s.a);
    apply(&s, &s.b);
    menu_item(&mut s.h, "Switch back…");
    restore_chosen(&mut s.h);
    s.h.get_by_label("Restore (administrator)").click();
    wait_for(&mut s.h, "Applied:");
    s
}

/// From the list to the page about its chosen entry.
fn restore_chosen(h: &mut H) {
    h.get_by_role_and_label(Role::Dialog, "Switch back")
        .get_by_label("Restore")
        .click();
    h.run();
    assert!(h.query_by_role(Role::Dialog).is_none());
}

fn press(h: &mut H, button: &str) {
    h.get_by_label(button).click();
    h.run();
}

/// The question to reload Shell is there, and doesn't come again.
fn asks_once(h: &mut H) {
    h.get_by_role_and_label(Role::Dialog, "Reload Shell");
    press(h, "I'll Ctrl+right-click myself");
    h.run();
    assert!(h.query_by_role(Role::Dialog).is_none());
    assert!(h.query_all_by_label("Restore links").next().is_none());
    // Nor after a look at the list, when nothing has changed since.
    menu_item(h, "Switch back…");
    press(h, "Close");
    h.run();
    assert!(h.query_by_role(Role::Dialog).is_none());
}

#[test]
fn a_cancelled_restore_still_asks_for_the_change_before_it() {
    for way in ["Cancel", "Back"] {
        let mut s = restored();
        press(&mut s.h, "Switch back…");
        restore_chosen(&mut s.h);
        press(&mut s.h, way);
        // The list first; the question when that ends, too.
        s.h.get_by_role_and_label(Role::Dialog, "Switch back");
        press(&mut s.h, "Close");
        asks_once(&mut s.h);
    }
}

#[test]
fn a_restore_that_did_not_happen_still_asks_for_the_change_before_it() {
    for (end, says) in [
        (Elevation::Cancelled, "Restore cancelled"),
        (Elevation::Failed("no helper".into()), "Restore failed"),
    ] {
        let mut s = restored();
        press(&mut s.h, "Switch back…");
        restore_chosen(&mut s.h);
        s.seen.lock().unwrap().ends = Some(end);
        s.h.get_by_label("Restore (administrator)").click();
        wait_for(&mut s.h, says);
        press(&mut s.h, "Close");
        asks_once(&mut s.h);
    }
}

#[test]
fn a_look_at_the_list_does_not_ask_twice() {
    let mut s = restored();
    press(&mut s.h, "Switch back…");
    s.h.get_by_role_and_label(Role::Dialog, "Switch back");
    s.h.key_press(eframe::egui::Key::Escape);
    s.h.run();
    // The result is still open: it asks when it is left.
    assert!(s.h.query_by_role(Role::Dialog).is_none());
    s.h.get_by_label_contains("Applied:");
    press(&mut s.h, "Close");
    asks_once(&mut s.h);
}

#[test]
fn a_second_restore_asks_once_for_both() {
    let mut s = restored();
    press(&mut s.h, "Switch back…");
    restore_chosen(&mut s.h);
    s.h.get_by_label("Restore (administrator)").click();
    wait_for(&mut s.h, "Applied:");
    press(&mut s.h, "Close");
    asks_once(&mut s.h);
    assert_eq!(s.seen.lock().unwrap().relinks, 4);
}
