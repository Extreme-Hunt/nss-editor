//! The relink plan, its validator, the all-or-nothing executor and the link history.
//! Everything runs in tempdirs or against `FakeLinks`; real links only in tempdirs.

mod common;

use common::{make_link, require_symlinks};
use nss_editor::install::history::{self, LinkSet};
use nss_editor::install::{
    Action, EntryState, ExecReport, Expect, FakeLinks, FoundBy, Install, LinkOps, PlanError,
    RealLinks, RelinkPlan, Step, build_plan, build_restore_plan, entry_state, execute, validate,
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 2026-12-09 14:30:05 UTC.
fn now() -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_796_826_605)
}

fn make_install(root: &Path) -> Install {
    let dir = root.join("inst");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("shell.dll"), b"dll").unwrap();
    std::fs::write(dir.join("shell.exe"), b"exe").unwrap();
    Install {
        dir,
        found_by: FoundBy::Default,
        config_override: None,
    }
}

/// A project with `shell.nss` and an `imports` folder.
fn make_project(root: &Path, name: &str) -> PathBuf {
    let p = root.join(name);
    std::fs::create_dir_all(p.join("imports")).unwrap();
    std::fs::write(p.join("shell.nss"), format!("// {name}")).unwrap();
    std::fs::write(p.join("imports").join("a.nss"), "a").unwrap();
    p
}

fn step(name: &str, expect: Expect, action: Action) -> Step {
    Step {
        name: name.into(),
        expect,
        action,
    }
}

fn link_to(target: &Path, dir: bool) -> Action {
    Action::Link {
        target: target.to_path_buf(),
        dir,
    }
}

/// A plan by hand, for the fake: nothing in it needs to exist on disk.
fn fake_plan(base: &Path, steps: Vec<Step>) -> RelinkPlan {
    RelinkPlan {
        version: 1,
        install_dir: base.join("inst"),
        backup_dir: base.join("data").join("backups").join("20261209-143005"),
        steps,
        restore: false,
    }
}

/// The names of the files under `dir`, with their bytes.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if e.file_type().unwrap().is_dir() {
                walk(base, &p, out);
            } else {
                out.insert(
                    p.strip_prefix(base).unwrap().to_path_buf(),
                    std::fs::read(&p).unwrap(),
                );
            }
        }
    }
    walk(dir, dir, &mut out);
    out
}

// RF1 -------------------------------------------------------------------------------------

/// RF1, always run: a directory junction is a directory link; removing it removes only the
/// junction, never the folder it points to or anything in it.
#[cfg(windows)]
#[test]
fn removing_dir_link_keeps_target() {
    let td = tempfile::tempdir().unwrap();
    let install = make_install(td.path());
    let project = make_project(td.path(), "proj");
    let old = make_project(td.path(), "old");
    let before = tree(&old);
    assert!(
        common::make_junction(&old.join("imports"), &install.dir.join("imports")),
        "could not make a junction"
    );
    assert!(matches!(
        entry_state(&install.dir.join("imports")),
        EntryState::Link { dir: true, .. }
    ));

    let remove = BTreeSet::from(["imports".to_string()]);
    let plan = build_plan(&install, &project, &remove, now(), &td.path().join("data")).unwrap();
    let imports = plan.steps.iter().find(|s| s.name == "imports").unwrap();
    assert_eq!(imports.action, Action::Unlink);
    // Only the junction is touched: the project's `shell.nss` would need a file symlink.
    let only_imports = RelinkPlan {
        steps: vec![imports.clone()],
        ..plan
    };
    let report = execute(&only_imports, &RealLinks);
    assert!(report.ok, "{report:?}");
    assert_eq!(
        entry_state(&install.dir.join("imports")),
        EntryState::Missing
    );
    assert_eq!(tree(&old), before, "the junction's target changed");
}

/// RF1 with a real directory symlink.
#[test]
#[ignore = "needs the symlink privilege (Developer Mode)"]
fn removing_dir_symlink_keeps_target() {
    let td = tempfile::tempdir().unwrap();
    require_symlinks(td.path());
    let install = make_install(td.path());
    let project = make_project(td.path(), "proj");
    let old = make_project(td.path(), "old");
    let before = tree(&old);
    make_link(&old.join("imports"), &install.dir.join("imports"), true);

    let remove = BTreeSet::from(["imports".to_string()]);
    let plan = build_plan(&install, &project, &remove, now(), &td.path().join("data")).unwrap();
    let report = execute(&plan, &RealLinks);
    assert!(report.ok, "{report:?}");
    assert_eq!(
        entry_state(&install.dir.join("imports")),
        EntryState::Missing
    );
    assert_eq!(tree(&old), before, "the link's target changed");
    // The project's shell.nss is linked now.
    assert_eq!(
        entry_state(&install.dir.join("shell.nss")),
        EntryState::Link {
            target: project.join("shell.nss"),
            dir: false
        }
    );
}

/// RF1 on the fake: unlinking a directory link removes the link node only.
#[test]
fn removing_dir_link_keeps_target_fake() {
    let td = tempfile::tempdir().unwrap();
    let b = td.path();
    let fake = FakeLinks::new();
    let target = b.join("old").join("imports");
    fake.dir(&target);
    fake.file(&target.join("a.nss"), b"a");
    fake.link(&b.join("inst").join("imports"), &target, true);
    let plan = fake_plan(
        b,
        vec![step(
            "imports",
            Expect::Link(target.clone()),
            Action::Unlink,
        )],
    );
    let report = execute(&plan, &fake);
    assert!(report.ok, "{report:?}");
    assert_eq!(
        fake.state(&b.join("inst").join("imports")),
        EntryState::Missing
    );
    assert_eq!(fake.state(&target), EntryState::RealDir);
    assert_eq!(fake.read(&target.join("a.nss")), Some(b"a".to_vec()));
}

#[test]
fn real_unlink_refuses_a_real_entry() {
    let td = tempfile::tempdir().unwrap();
    let dir = td.path().join("d");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("f"), "x").unwrap();
    assert!(RealLinks.unlink(&dir, true).is_err());
    assert!(RealLinks.unlink(&dir.join("f"), false).is_err());
    assert_eq!(std::fs::read(dir.join("f")).unwrap(), b"x");
}

// RF2 -------------------------------------------------------------------------------------

/// An install with old links and real entries, and a project for every one of them.
fn fake_world(b: &Path) -> (FakeLinks, RelinkPlan) {
    let fake = FakeLinks::new();
    let inst = b.join("inst");
    let old = b.join("old");
    let new = b.join("new");
    fake.dir(&inst);
    fake.file(&inst.join("shell.dll"), b"dll");
    fake.link(&inst.join("imports"), &old.join("imports"), true);
    fake.dir(&inst.join("scripts"));
    fake.file(&inst.join("scripts").join("s.ps1"), b"script");
    fake.file(&inst.join("shell.nss"), b"real shell.nss");
    fake.link(&inst.join("themes"), &old.join("themes"), true);
    let plan = fake_plan(
        b,
        vec![
            step(
                "imports",
                Expect::Link(old.join("imports")),
                link_to(&new.join("imports"), true),
            ),
            step(
                "scripts",
                Expect::RealDir,
                link_to(&new.join("scripts"), true),
            ),
            step(
                "shell.nss",
                Expect::RealFile,
                link_to(&new.join("shell.nss"), false),
            ),
            step(
                "themes",
                Expect::Link(old.join("themes")),
                link_to(&new.join("themes"), true),
            ),
        ],
    );
    (fake, plan)
}

/// RF2: the third of four steps fails; afterwards every entry is as it was.
#[test]
fn failure_rolls_back() {
    let td = tempfile::tempdir().unwrap();
    let (fake, plan) = fake_world(td.path());
    let inst = td.path().join("inst");
    let before = fake.snapshot_under(&inst);
    fake.fail_at(2);
    let report = execute(&plan, &fake);
    assert!(!report.ok);
    assert_eq!(report.failed.as_ref().unwrap().0, "shell.nss");
    assert!(report.rolled_back, "{report:?}");
    assert!(report.rollback_errors.is_empty());
    assert_eq!(fake.snapshot_under(&inst), before);
    let summary = report.summary();
    assert!(summary.contains("shell.nss"), "{summary}");
    assert!(summary.contains("rolled back"), "{summary}");
}

/// Every sub-step of every step, failing, leaves the install as it was.
#[test]
fn failure_anywhere_rolls_back() {
    let td = tempfile::tempdir().unwrap();
    for step in 0..4 {
        for op in 0..2 {
            let (fake, plan) = fake_world(td.path());
            let inst = td.path().join("inst");
            let before = fake.snapshot_under(&inst);
            fake.fail_at_op(step, op);
            let report = execute(&plan, &fake);
            assert!(!report.ok, "step {step} op {op}");
            assert_eq!(report.failed.as_ref().unwrap().0, plan.steps[step].name);
            assert!(report.rolled_back, "step {step} op {op}: {report:?}");
            assert_eq!(fake.snapshot_under(&inst), before, "step {step} op {op}");
        }
    }
}

/// A full run on the fake: every entry ends up a link, the old real entries are in the backup.
#[test]
fn fake_run_relinks_everything() {
    let td = tempfile::tempdir().unwrap();
    let (fake, plan) = fake_world(td.path());
    let report = execute(&plan, &fake);
    assert!(report.ok, "{report:?}");
    assert_eq!(report.done, ["imports", "scripts", "shell.nss", "themes"]);
    let new = td.path().join("new");
    for (name, dir) in [
        ("imports", true),
        ("scripts", true),
        ("shell.nss", false),
        ("themes", true),
    ] {
        assert_eq!(
            fake.state(&plan.install_dir.join(name)),
            EntryState::Link {
                target: new.join(name),
                dir
            }
        );
    }
    assert_eq!(
        fake.read(&plan.backup_dir.join("scripts").join("s.ps1")),
        Some(b"script".to_vec())
    );
}

// RF3 -------------------------------------------------------------------------------------

/// RF3 on the fake: real entries are moved to the backup, same bytes, before their link exists.
#[test]
fn real_files_backed_up_first() {
    let td = tempfile::tempdir().unwrap();
    let (fake, plan) = fake_world(td.path());
    let report = execute(&plan, &fake);
    assert!(report.ok, "{report:?}");
    assert_eq!(
        fake.read(&plan.backup_dir.join("shell.nss")),
        Some(b"real shell.nss".to_vec())
    );
    assert_eq!(
        fake.read(&plan.backup_dir.join("scripts").join("s.ps1")),
        Some(b"script".to_vec())
    );
    let log = fake.log();
    for name in ["shell.nss", "scripts"] {
        let moved = log
            .iter()
            .position(|l| l.starts_with("move") && l.contains(name))
            .unwrap();
        let linked = log
            .iter()
            .position(|l| l.starts_with("symlink") && l.contains(name))
            .unwrap();
        assert!(moved < linked, "{name}: {log:?}");
    }
}

/// RF3 on disk: when the backup move fails, nothing changes, and an earlier backup is never
/// overwritten. Always runs: the move fails before any link is made.
#[test]
fn backup_move_failure_changes_nothing() {
    let td = tempfile::tempdir().unwrap();
    let install = make_install(td.path());
    let project = make_project(td.path(), "proj");
    std::fs::create_dir(install.dir.join("imports")).unwrap();
    std::fs::write(install.dir.join("imports").join("real.nss"), "real").unwrap();
    std::fs::write(install.dir.join("shell.nss"), "real shell").unwrap();
    let plan = build_plan(
        &install,
        &project,
        &BTreeSet::new(),
        now(),
        &td.path().join("data"),
    )
    .unwrap();
    assert_eq!(
        plan.backup_dir,
        td.path()
            .join("data")
            .join("backups")
            .join("20261209-143005")
    );
    // Something already sits where `imports` would be backed up.
    std::fs::create_dir_all(plan.backup_dir.join("imports")).unwrap();
    std::fs::write(plan.backup_dir.join("imports").join("earlier"), "keep").unwrap();
    let before = tree(&install.dir);

    let report = execute(&plan, &RealLinks);
    assert!(!report.ok);
    assert_eq!(report.failed.as_ref().unwrap().0, "imports");
    assert!(report.rolled_back);
    assert_eq!(tree(&install.dir), before);
    assert_eq!(
        entry_state(&install.dir.join("imports")),
        EntryState::RealDir
    );
    assert_eq!(
        std::fs::read(plan.backup_dir.join("imports").join("earlier")).unwrap(),
        b"keep"
    );
}

/// RF3 on disk with real links.
#[test]
#[ignore = "needs the symlink privilege (Developer Mode)"]
fn real_files_backed_up_first_on_disk() {
    let td = tempfile::tempdir().unwrap();
    require_symlinks(td.path());
    let install = make_install(td.path());
    let project = make_project(td.path(), "proj");
    std::fs::create_dir(install.dir.join("imports")).unwrap();
    std::fs::write(install.dir.join("imports").join("real.nss"), "real").unwrap();
    std::fs::write(install.dir.join("shell.nss"), "real shell").unwrap();
    let plan = build_plan(
        &install,
        &project,
        &BTreeSet::new(),
        now(),
        &td.path().join("data"),
    )
    .unwrap();
    let report = execute(&plan, &RealLinks);
    assert!(report.ok, "{report:?}");
    assert_eq!(
        std::fs::read(plan.backup_dir.join("shell.nss")).unwrap(),
        b"real shell"
    );
    assert_eq!(
        std::fs::read(plan.backup_dir.join("imports").join("real.nss")).unwrap(),
        b"real"
    );
    assert_eq!(
        entry_state(&install.dir.join("imports")),
        EntryState::Link {
            target: project.join("imports"),
            dir: true
        }
    );
    assert_eq!(
        std::fs::read(install.dir.join("shell.exe")).unwrap(),
        b"exe"
    );
}

// RF4 -------------------------------------------------------------------------------------

/// RF4: the helper trusts nothing in the JSON.
#[test]
fn helper_rejects_bad_plans() {
    let td = tempfile::tempdir().unwrap();
    let install = make_install(td.path());
    let project = make_project(td.path(), "proj");
    let good = build_plan(
        &install,
        &project,
        &BTreeSet::new(),
        now(),
        &td.path().join("data"),
    )
    .unwrap();
    assert_eq!(validate(&good), Ok(()));

    let with_step = |name: &str, action: Action| {
        let mut p = good.clone();
        p.steps.push(step(name, Expect::Missing, action));
        p
    };
    let target = project.join("shell.nss");
    let bad_name = |name: &str| with_step(name, link_to(&target, false));
    for name in [
        r"a\b",
        "a/b",
        "..",
        ".",
        "",
        "c:x",
        r"..\x",
        "SHELL.DLL",
        "shell.exe",
        "License",
        "readme.txt",
        "shell.log",
        "x.exe",
        "y.DLL",
        ".nss-editor",
        // Names Windows maps onto other entries: trailing dots or spaces, 8.3 short names.
        "shell.dll.",
        "shell.dll ",
        "LICENSE.",
        ".nss-editor.",
        "shell.nss..",
        "NSS-ED~1",
        "GIT~1",
        "SHELL~1.DLL",
        "~",
        // Reserved device names, with or without an extension.
        "CON",
        "nul",
        "NUL.txt",
        "nul .txt",
        "COM1",
        "lpt9.nss",
        "PRN",
        "AUX",
        "CONIN$",
        // Characters Windows refuses or treats specially.
        "a<b",
        "a>b",
        "a\"b",
        "a|b",
        "a?b",
        "a*b",
        "tab\there",
        "nul\0byte",
    ] {
        let err = validate(&bad_name(name)).unwrap_err();
        assert!(
            matches!(err, PlanError::BadName(_) | PlanError::Protected(_)),
            "{name:?}: {err:?}"
        );
    }
    // Links that could change how Shell's programs load: a `.local` folder (DLL redirection),
    // a manifest or config file; any file that is no `.nss`.
    let imports = project.join("imports");
    for (name, action) in [
        ("shell.exe.local", link_to(&imports, true)),
        ("SHELL.EXE.LOCAL", link_to(&imports, true)),
        ("shell.exe.manifest", link_to(&target, false)),
        ("x.config", link_to(&target, false)),
        ("notes.txt", link_to(&target, false)),
        // Dot-names (`.vscode`, `.github`, `.hidden.nss`) are a project's tooling, not config.
        (".vscode", link_to(&imports, true)),
        (".hidden", link_to(&imports, true)),
        (".hidden.nss", link_to(&target, false)),
    ] {
        assert_eq!(
            validate(&with_step(name, action.clone())),
            Err(PlanError::NotLinkable(name.into())),
            "{name}"
        );
    }
    // Removing an existing link of such a name stays allowed.
    let unlink = |name: &str| {
        let mut p = good.clone();
        p.steps
            .push(step(name, Expect::Link(target.clone()), Action::Unlink));
        p
    };
    assert_eq!(validate(&unlink("shell.exe.local")), Ok(()));
    assert_eq!(validate(&unlink("old.txt")), Ok(()));
    // A duplicate, compared case-insensitively.
    assert!(matches!(
        validate(&bad_name("Shell.NSS")),
        Err(PlanError::Duplicate(_))
    ));
    // A relative or missing target.
    assert!(matches!(
        validate(&with_step(
            "x.nss",
            link_to(Path::new(r"proj\shell.nss"), false)
        )),
        Err(PlanError::Target(..))
    ));
    assert!(matches!(
        validate(&with_step("x.nss", link_to(&project.join("nope"), false))),
        Err(PlanError::Target(..))
    ));
    // A link whose kind does not match its target: a file link to a folder, and back.
    assert!(matches!(
        validate(&with_step(
            "x.nss",
            link_to(&project.join("imports"), false)
        )),
        Err(PlanError::Target(..))
    ));
    assert!(matches!(
        validate(&with_step(
            "x.nss",
            link_to(&project.join("shell.nss"), true)
        )),
        Err(PlanError::Target(..))
    ));
    // A target inside the install, also when reached through a junction.
    assert!(matches!(
        validate(&with_step(
            "x.nss",
            link_to(&install.dir.join("shell.exe"), false)
        )),
        Err(PlanError::Target(..))
    ));
    #[cfg(windows)]
    {
        let j = td.path().join("j");
        assert!(common::make_junction(&install.dir, &j));
        let err = validate(&with_step("x.nss", link_to(&j.join("shell.exe"), false)));
        std::fs::remove_dir(&j).unwrap();
        assert!(matches!(err, Err(PlanError::Target(..))), "{err:?}");
    }
    // Names that are fine (as folder links: a file link must be a `.nss`).
    assert_eq!(validate(&bad_name("x.nss")), Ok(()));
    for name in ["my theme", "a.b.c", "console", "com10", "LPT"] {
        assert_eq!(
            validate(&with_step(name, link_to(&imports, true))),
            Ok(()),
            "{name:?}"
        );
    }
    // Unlink of anything but a link.
    assert!(matches!(
        validate(&with_step("x.nss", Action::Unlink)),
        Err(PlanError::NotALink(_))
    ));
    // The install folder: relative, missing, or without shell.dll.
    let mut p = good.clone();
    p.install_dir = PathBuf::from("inst");
    assert!(matches!(validate(&p), Err(PlanError::InstallDir(_))));
    let mut p = good.clone();
    p.install_dir = td.path().join("nope");
    assert!(matches!(validate(&p), Err(PlanError::InstallDir(_))));
    let mut p = good.clone();
    p.install_dir = td.path().join("no-dll");
    std::fs::create_dir(&p.install_dir).unwrap();
    assert!(matches!(validate(&p), Err(PlanError::InstallDir(_))));
    // The backup folder: relative, inside the install (also by `..` or a different case).
    for backup in [
        PathBuf::from(r"backups\x"),
        install.dir.join("backups"),
        install.dir.join("..").join("inst").join("b"),
        PathBuf::from(install.dir.to_string_lossy().to_uppercase()).join("b"),
    ] {
        let mut p = good.clone();
        p.backup_dir = backup.clone();
        assert!(
            matches!(validate(&p), Err(PlanError::BackupDir(_))),
            "{backup:?}"
        );
    }
    // A version mismatch.
    let mut p = good.clone();
    p.version = 2;
    assert_eq!(validate(&p), Err(PlanError::Version(2)));

    // The executor refuses a plan with a bad name even without `validate`, changing nothing.
    let fake = FakeLinks::new();
    let report = execute(&bad_name(r"..\x"), &fake);
    assert!(!report.ok);
    assert!(fake.log().is_empty());
}

/// `build_plan` refuses to remove anything that is not a link.
#[test]
fn removing_a_real_entry_is_refused() {
    let td = tempfile::tempdir().unwrap();
    let install = make_install(td.path());
    let project = make_project(td.path(), "proj");
    std::fs::write(install.dir.join("shell.nss"), "real").unwrap();
    let data = td.path().join("data");
    for name in ["shell.nss", "themes", "shell.dll", "nope"] {
        let remove = BTreeSet::from([name.to_string()]);
        assert!(
            build_plan(&install, &project, &remove, now(), &data).is_err(),
            "{name}"
        );
    }
}

/// What `build_plan` makes of each entry.
#[test]
fn plan_steps_follow_the_project() {
    let td = tempfile::tempdir().unwrap();
    let install = make_install(td.path());
    let project = make_project(td.path(), "proj");
    std::fs::write(install.dir.join("shell.nss"), "real").unwrap();
    std::fs::create_dir(install.dir.join("themes")).unwrap();
    let plan = build_plan(
        &install,
        &project,
        &BTreeSet::new(),
        now(),
        &td.path().join("data"),
    )
    .unwrap();
    assert_eq!(plan.version, 1);
    assert_eq!(plan.install_dir, install.dir);
    let got: Vec<_> = plan
        .steps
        .iter()
        .map(|s| (s.name.as_str(), s.expect.clone(), s.action.clone()))
        .collect();
    assert_eq!(
        got,
        [
            (
                "imports",
                Expect::Missing,
                link_to(&project.join("imports"), true)
            ),
            ("scripts", Expect::Missing, Action::Keep),
            (
                "shell.nss",
                Expect::RealFile,
                link_to(&project.join("shell.nss"), false)
            ),
            ("themes", Expect::RealDir, Action::Keep),
        ]
    );
}

// Stale plans -----------------------------------------------------------------------------

/// An entry that changed after the plan was built refuses the whole plan, before any change.
#[test]
fn stale_expect_refused() {
    let td = tempfile::tempdir().unwrap();
    let (fake, plan) = fake_world(td.path());
    // The last step's entry changed: its link now points elsewhere.
    let themes = plan.install_dir.join("themes");
    fake.remove(&themes);
    fake.link(&themes, &td.path().join("elsewhere"), true);
    let before = fake.snapshot_under(&plan.install_dir);
    let report = execute(&plan, &fake);
    assert!(!report.ok);
    assert_eq!(report.failed.as_ref().unwrap().0, "themes");
    assert!(report.done.is_empty());
    assert!(fake.log().is_empty(), "{:?}", fake.log());
    assert_eq!(fake.snapshot_under(&plan.install_dir), before);
}

// JSON ------------------------------------------------------------------------------------

#[test]
fn plan_roundtrips_json() {
    let td = tempfile::tempdir().unwrap();
    let (_, plan) = fake_world(td.path());
    let mut plan = plan;
    plan.steps
        .push(step("old.nss", Expect::Link("x".into()), Action::Unlink));
    plan.steps
        .push(step("readme.md", Expect::Missing, Action::Keep));
    let json = serde_json::to_string_pretty(&plan).unwrap();
    let back: RelinkPlan = serde_json::from_str(&json).unwrap();
    assert_eq!(back, plan);

    let report = ExecReport {
        ok: false,
        done: vec!["imports".into()],
        failed: Some(("themes".into(), "denied".into())),
        rolled_back: true,
        rollback_errors: vec![],
    };
    let back: ExecReport = serde_json::from_str(&serde_json::to_string(&report).unwrap()).unwrap();
    assert_eq!(back, report);
}

// History ---------------------------------------------------------------------------------

fn set(n: usize) -> LinkSet {
    LinkSet {
        time: format!("t{n}"),
        install_dir: PathBuf::from("inst"),
        links: BTreeMap::from([
            (
                "shell.nss".to_string(),
                Some(PathBuf::from(format!("p{n}"))),
            ),
            ("themes".to_string(), None),
        ]),
        folders: None,
        real: None,
    }
}

#[test]
fn history_keeps_50_and_survives_garbage() {
    let td = tempfile::tempdir().unwrap();
    let dir = td.path().join("data");
    assert!(history::load(&dir).unwrap().is_empty());
    for n in 0..60 {
        history::record(&dir, set(n), None).unwrap();
    }
    let all = history::load(&dir).unwrap();
    assert_eq!(all.len(), 50);
    assert_eq!(all.first().unwrap(), &set(10));
    assert_eq!(all.last().unwrap(), &set(59));
    // The one that is being put back stays: the helper looks for it.
    history::record(&dir, set(60), Some(&set(10))).unwrap();
    let kept = history::load(&dir).unwrap();
    assert_eq!(kept.len(), 50);
    assert_eq!(kept[..2], [set(10), set(12)]);
    history::record(&dir, set(61), None).unwrap();
    assert_eq!(history::load(&dir).unwrap()[0], set(12));

    // Garbage is an error, never an empty history, and the next record keeps it as `.bad` instead of overwriting.
    let file = dir.join("link-history.json");
    std::fs::write(&file, "{ not json").unwrap();
    assert_eq!(
        history::load(&dir).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );
    assert_eq!(
        history::record(&dir, set(1), None).unwrap(),
        Some(dir.join("link-history.json.bad"))
    );
    assert_eq!(history::load(&dir).unwrap(), [set(1)]);
    assert_eq!(
        std::fs::read_to_string(dir.join("link-history.json.bad")).unwrap(),
        "{ not json"
    );
    // A second bad file never replaces the first.
    std::fs::write(&file, "also bad").unwrap();
    history::record(&dir, set(2), None).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("link-history.json.bad")).unwrap(),
        "{ not json"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("link-history.json.bad.1")).unwrap(),
        "also bad"
    );
    assert_eq!(history::load(&dir).unwrap(), [set(2)]);
}

// Review fixes ----------------------------------------------------------------------------

/// When an undo itself fails, the report says so and never claims the install is as it was.
#[test]
fn failed_rollback_is_reported() {
    let td = tempfile::tempdir().unwrap();
    let (fake, plan) = fake_world(td.path());
    // Step 2 fails, and so does the first undo (removing the link step 1 made).
    fake.fail_at_op(2, 0);
    fake.fail_at_op(2, 1);
    let report = execute(&plan, &fake);
    assert!(!report.ok);
    assert_eq!(report.failed.as_ref().unwrap().0, "shell.nss");
    assert!(!report.rolled_back);
    assert!(!report.rollback_errors.is_empty());
    let summary = report.summary();
    assert!(summary.contains("rollback incomplete"), "{summary}");
    assert!(!summary.contains("as it was"), "{summary}");
    // The undo of step 0 still ran.
    assert_eq!(
        fake.state(&plan.install_dir.join("imports")),
        EntryState::Link {
            target: td.path().join("old").join("imports"),
            dir: true
        }
    );
}

/// The JSON the helper reads, pinned; anything it does not know is refused.
#[test]
fn plan_json_shape_is_pinned() {
    let plan = RelinkPlan {
        version: 1,
        install_dir: PathBuf::from(r"C:\i"),
        backup_dir: PathBuf::from(r"C:\b"),
        steps: vec![
            step(
                "shell.nss",
                Expect::RealFile,
                link_to(Path::new(r"C:\p\shell.nss"), false),
            ),
            step("old", Expect::Link(PathBuf::from(r"C:\o")), Action::Unlink),
            step("themes", Expect::Missing, Action::Keep),
        ],
        restore: false,
    };
    let expected = serde_json::json!({
        "version": 1,
        "install_dir": r"C:\i",
        "backup_dir": r"C:\b",
        "steps": [
            {"name": "shell.nss", "expect": "RealFile",
             "action": {"Link": {"target": r"C:\p\shell.nss", "dir": false}}},
            {"name": "old", "expect": {"Link": r"C:\o"}, "action": "Unlink"},
            {"name": "themes", "expect": "Missing", "action": "Keep"},
        ],
    });
    assert_eq!(serde_json::to_value(&plan).unwrap(), expected);
    assert_eq!(
        serde_json::from_value::<RelinkPlan>(expected.clone()).unwrap(),
        plan
    );

    let refused = |edit: &dyn Fn(&mut serde_json::Value)| {
        let mut v = expected.clone();
        edit(&mut v);
        serde_json::from_value::<RelinkPlan>(v).is_err()
    };
    assert!(refused(&|v| v["extra"] = 1.into()));
    assert!(refused(&|v| v["steps"][2]["extra"] = 1.into()));
    assert!(refused(
        &|v| v["steps"][0]["action"]["Link"]["extra"] = 1.into()
    ));
    assert!(refused(&|v| v["steps"][2]["action"] = "Delete".into()));
    assert!(refused(&|v| v["steps"][2]["expect"] = "Anything".into()));
}

/// A history file that cannot be read (here: a folder in its place) is left alone, not moved
/// to `.bad`, and nothing is recorded.
#[test]
fn unreadable_history_is_left_alone() {
    let td = tempfile::tempdir().unwrap();
    let dir = td.path().join("data");
    std::fs::create_dir_all(dir.join("link-history.json")).unwrap();
    assert!(history::load(&dir).is_err());
    assert!(history::record(&dir, set(1), None).is_err());
    assert!(dir.join("link-history.json").is_dir());
    assert!(!dir.join("link-history.json.bad").exists());
}

/// A drive letter other than the one the tempdir is on (validation only: it need not exist).
#[cfg(windows)]
fn other_drive(near: &Path) -> PathBuf {
    let here = near
        .to_string_lossy()
        .chars()
        .next()
        .unwrap()
        .to_ascii_uppercase();
    let letter = if here == 'Q' { 'R' } else { 'Q' };
    PathBuf::from(format!(r"{letter}:\nss-editor-data"))
}

/// Real entries are moved by a rename, so a backup on another drive is refused when anything
/// real would move, by `validate` and by `build_plan` alike; a plan that moves nothing may.
#[cfg(windows)]
#[test]
fn backup_on_another_drive_is_refused() {
    let td = tempfile::tempdir().unwrap();
    let install = make_install(td.path());
    let project = make_project(td.path(), "proj");
    let elsewhere = other_drive(td.path());
    let same_drive = "the backup folder must be on the same drive as the install";

    // Nothing real to move: fine.
    let plan = build_plan(&install, &project, &BTreeSet::new(), now(), &elsewhere).unwrap();
    assert_eq!(validate(&plan), Ok(()));

    // A real shell.nss would move: refused.
    std::fs::write(install.dir.join("shell.nss"), "real").unwrap();
    let err = build_plan(&install, &project, &BTreeSet::new(), now(), &elsewhere).unwrap_err();
    assert_eq!(err, PlanError::BackupDir(same_drive.into()));
    assert!(err.to_string().contains(same_drive));
    let mut plan = build_plan(
        &install,
        &project,
        &BTreeSet::new(),
        now(),
        &td.path().join("data"),
    )
    .unwrap();
    plan.backup_dir = elsewhere.join("backups").join("x");
    assert_eq!(
        validate(&plan),
        Err(PlanError::BackupDir(same_drive.into()))
    );
}

/// Rollback never moves a link from the (user-writable) backup folder into the install: one
/// swapped in for a backed-up entry is refused and reported.
#[test]
fn rollback_refuses_a_linked_backup_entry() {
    let td = tempfile::tempdir().unwrap();
    let (fake, plan) = fake_world(td.path());
    let backup = plan.backup_dir.join("scripts");
    let evil = td.path().join("evil");
    fake.on_failure_make_link(&backup, &evil);
    fake.fail_at(2);
    let report = execute(&plan, &fake);
    assert!(!report.ok);
    assert!(!report.rolled_back);
    assert!(
        report
            .rollback_errors
            .iter()
            .any(|e| e.contains("scripts") && e.contains("link")),
        "{report:?}"
    );
    assert!(report.summary().contains("rollback incomplete"));
    // The link stayed in the backup; the install's scripts was not replaced by it.
    assert_eq!(
        fake.state(&backup),
        EntryState::Link {
            target: evil,
            dir: true
        }
    );
    assert_eq!(
        fake.state(&plan.install_dir.join("scripts")),
        EntryState::Missing
    );
    // The other undos still ran.
    assert_eq!(
        fake.state(&plan.install_dir.join("imports")),
        EntryState::Link {
            target: td.path().join("old").join("imports"),
            dir: true
        }
    );
}

/// On disk, `RealLinks::move_to` never moves a link and never replaces anything.
#[cfg(windows)]
#[test]
fn real_move_refuses_links_and_occupied_targets() {
    let td = tempfile::tempdir().unwrap();
    let target = td.path().join("target");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("f"), "f").unwrap();
    let j = td.path().join("j");
    assert!(common::make_junction(&target, &j));
    assert!(RealLinks.move_to(&j, &td.path().join("moved")).is_err());
    assert!(matches!(entry_state(&j), EntryState::Link { .. }));
    std::fs::remove_dir(&j).unwrap();

    std::fs::write(td.path().join("a"), "a").unwrap();
    std::fs::write(td.path().join("b"), "b").unwrap();
    assert!(
        RealLinks
            .move_to(&td.path().join("a"), &td.path().join("b"))
            .is_err()
    );
    assert_eq!(std::fs::read(td.path().join("b")).unwrap(), b"b");
    assert_eq!(std::fs::read(td.path().join("a")).unwrap(), b"a");
}

// Moving real entries back ----------------------------------------------------------------

fn put_back(backup: &str, dir: bool) -> Action {
    Action::PutBack {
        backup: backup.into(),
        dir,
    }
}

const EARLIER: &str = "20261201-080000";

/// An install relinked by an earlier run, whose real entries are in that run's backup, and the
/// plan that puts everything back: `imports` missing now, the others links.
fn put_back_world(b: &Path) -> (FakeLinks, RelinkPlan) {
    let fake = FakeLinks::new();
    let (inst, old, new) = (b.join("inst"), b.join("old"), b.join("new"));
    let earlier = b.join("data").join("backups").join(EARLIER);
    fake.dir(&earlier);
    fake.dir(&earlier.join("imports"));
    fake.file(&earlier.join("imports").join("a.nss"), b"real a");
    fake.file(&earlier.join("shell.nss"), b"real shell");
    fake.link(&inst.join("shell.nss"), &new.join("shell.nss"), false);
    fake.link(&inst.join("themes"), &new.join("themes"), true);
    let plan = fake_plan(
        b,
        vec![
            step("imports", Expect::Missing, put_back(EARLIER, true)),
            step(
                "shell.nss",
                Expect::Link(new.join("shell.nss")),
                put_back(EARLIER, false),
            ),
            step(
                "themes",
                Expect::Link(new.join("themes")),
                link_to(&old.join("themes"), true),
            ),
        ],
    );
    (fake, plan)
}

#[test]
fn put_back_moves_the_backup_into_the_install() {
    let td = tempfile::tempdir().unwrap();
    let (fake, plan) = put_back_world(td.path());
    let report = execute(&plan, &fake);
    assert!(report.ok, "{report:?}");
    let inst = &plan.install_dir;
    assert_eq!(fake.read(&inst.join("shell.nss")).unwrap(), b"real shell");
    assert_eq!(
        fake.read(&inst.join("imports").join("a.nss")).unwrap(),
        b"real a"
    );
    let earlier = plan.backup_dir.parent().unwrap().join(EARLIER);
    assert_eq!(fake.state(&earlier.join("shell.nss")), EntryState::Missing);
}

/// Every change of a plan that puts entries back, failing, leaves the install and the backup as
/// they were.
#[test]
fn failed_put_back_rolls_back() {
    let td = tempfile::tempdir().unwrap();
    for (step, ops) in [(0, 1), (1, 2), (2, 2)] {
        for op in 0..ops {
            let (fake, plan) = put_back_world(td.path());
            let before = fake.snapshot_under(td.path());
            fake.fail_at_op(step, op);
            let report = execute(&plan, &fake);
            assert_eq!(report.failed.as_ref().unwrap().0, plan.steps[step].name);
            assert!(report.rolled_back, "step {step} op {op}: {report:?}");
            assert_eq!(
                fake.snapshot_under(td.path()),
                before,
                "step {step} op {op}"
            );
        }
    }
}

/// A backup that isn't what the plan says refuses the whole plan before the first change; a link
/// in the (user-writable) backup is never moved or followed.
#[test]
fn put_back_refuses_a_changed_backup() {
    let td = tempfile::tempdir().unwrap();
    let evil = td.path().join("evil");
    let shell = |p: &RelinkPlan| p.put_back_from(&p.steps[1]).unwrap();
    type Change<'a> = &'a dyn Fn(&FakeLinks, &RelinkPlan);
    let changes: [(&str, Change); 4] = [
        ("shell.nss", &|f, p| f.remove(&shell(p))),
        ("shell.nss", &|f, p| f.link(&shell(p), &evil, false)),
        ("shell.nss", &|f, p| f.dir(&shell(p))),
        ("imports", &|f, p| {
            f.link(shell(p).parent().unwrap(), &evil, true)
        }),
    ];
    for (i, (failed, change)) in changes.iter().enumerate() {
        let (fake, plan) = put_back_world(td.path());
        change(&fake, &plan);
        let report = execute(&plan, &fake);
        assert_eq!(report.failed.as_ref().unwrap().0, *failed, "{i}");
        assert!(report.done.is_empty());
        assert!(fake.log().is_empty(), "{i}: {:?}", fake.log());
    }
}

/// The helper trusts nothing about what to move back either.
#[test]
fn helper_rejects_bad_put_backs() {
    let td = tempfile::tempdir().unwrap();
    let install = make_install(td.path());
    let project = make_project(td.path(), "proj");
    let data = td.path().join("data");
    let earlier = data.join("backups").join(EARLIER);
    std::fs::create_dir_all(earlier.join("my")).unwrap();
    std::fs::write(earlier.join("x.nss"), "x").unwrap();
    std::fs::write(earlier.join("x.exe"), "x").unwrap();
    std::fs::write(earlier.join("x.config"), "x").unwrap();
    let good = build_plan(&install, &project, &BTreeSet::new(), now(), &data).unwrap();
    let check = |name: &str, expect: Expect, action: Action| {
        let mut p = good.clone();
        p.steps.push(step(name, expect, action));
        validate(&p)
    };
    let link = Expect::Link("old".into());
    assert_eq!(
        check("x.nss", Expect::Missing, put_back(EARLIER, false)),
        Ok(())
    );
    assert_eq!(
        check("my", Expect::Missing, put_back(EARLIER, true)),
        Ok(())
    );
    assert!(matches!(
        check("x.exe", Expect::Missing, put_back(EARLIER, false)),
        Err(PlanError::Protected(_))
    ));
    for (name, expect, action) in [
        // Names Apply never makes a link.
        ("x.config", Expect::Missing, put_back(EARLIER, false)),
        // A folder name that leads elsewhere.
        ("x.nss", Expect::Missing, put_back("..", false)),
        ("x.nss", Expect::Missing, put_back(r"a\b", false)),
        ("x.nss", Expect::Missing, put_back(r"C:\x", false)),
        ("x.nss", Expect::Missing, put_back("", false)),
        // Never over a real entry.
        ("x.nss", Expect::RealFile, put_back(EARLIER, false)),
        // Not there, or of another kind.
        ("y.nss", link, put_back(EARLIER, false)),
        ("x.nss", Expect::Missing, put_back(EARLIER, true)),
        ("x.nss", Expect::Missing, put_back("20260101-000000", false)),
    ] {
        let result = check(name, expect, action.clone());
        assert!(
            matches!(result, Err(PlanError::PutBack(..))),
            "{name} {action:?}: {result:?}"
        );
    }
}

/// A history file of an earlier version (no `real`) still loads, and restores the real entry
/// its own run moved.
#[test]
fn old_history_loads_and_restores() {
    let td = tempfile::tempdir().unwrap();
    let install = make_install(td.path());
    let data = td.path().join("data");
    let backup = data.join("backups").join(EARLIER);
    std::fs::create_dir_all(&backup).unwrap();
    std::fs::write(backup.join("shell.nss"), "real").unwrap();
    let json = serde_json::json!([{
        "time": EARLIER,
        "install_dir": install.dir,
        "links": {"shell.nss": null, "themes": null},
    }]);
    std::fs::write(data.join("link-history.json"), json.to_string()).unwrap();
    let sets = history::load(&data).unwrap();
    assert_eq!(sets[0].real, None);
    let plan = build_restore_plan(&install, &sets[0], now(), &data).unwrap();
    let actions: Vec<_> = plan
        .steps
        .iter()
        .map(|s| (s.name.as_str(), s.action.clone()))
        .collect();
    assert_eq!(
        actions,
        [
            ("shell.nss", put_back(EARLIER, false)),
            ("themes", Action::Keep)
        ]
    );
}

/// The set recorded before a run says which entries were real and where the run moves them.
#[test]
fn history_records_where_real_entries_go() {
    let td = tempfile::tempdir().unwrap();
    let (_, plan) = fake_world(td.path());
    let mut plan = plan;
    plan.steps
        .push(step("x.nss", Expect::RealFile, Action::Keep));
    let recorded = LinkSet::before(&plan, now());
    let there = Some("20261209-143005".to_string());
    assert_eq!(
        recorded.real,
        Some(BTreeMap::from([
            ("scripts".to_string(), there.clone()),
            ("shell.nss".to_string(), there),
            ("x.nss".to_string(), None),
        ]))
    );
    assert_eq!(recorded.links["shell.nss"], None);
    let json = serde_json::to_string(&recorded).unwrap();
    assert_eq!(serde_json::from_str::<LinkSet>(&json).unwrap(), recorded);
}

/// A run that was cancelled moved nothing: a retry replaces its set instead of pushing older
/// ones out. A set whose run did move something is kept.
#[test]
fn a_retry_replaces_the_set_of_a_cancelled_run() {
    let td = tempfile::tempdir().unwrap();
    let data = td.path().join("data");
    let real_set = |time: &str| LinkSet {
        time: time.into(),
        install_dir: "inst".into(),
        links: BTreeMap::from([("shell.nss".to_string(), None)]),
        folders: None,
        real: Some(BTreeMap::from([(
            "shell.nss".to_string(),
            Some(time.to_string()),
        )])),
    };
    let times = || -> Vec<String> {
        history::load(&data)
            .unwrap()
            .into_iter()
            .map(|s| s.time)
            .collect()
    };
    history::record(&data, set(1), None).unwrap();
    history::record(&data, real_set("20261201-000000"), None).unwrap();
    history::record(&data, real_set("20261202-000000"), None).unwrap();
    assert_eq!(times(), ["t1", "20261202-000000"]);
    let backup = data.join("backups").join("20261202-000000");
    std::fs::create_dir_all(&backup).unwrap();
    std::fs::write(backup.join("shell.nss"), "x").unwrap();
    history::record(&data, real_set("20261203-000000"), None).unwrap();
    assert_eq!(times(), ["t1", "20261202-000000", "20261203-000000"]);
}

/// A relative link target is relative to the install folder: one that leads out of it can be
/// restored, one that leads back in is still refused.
#[test]
fn relative_targets_restore() {
    let td = tempfile::tempdir().unwrap();
    let install = make_install(td.path());
    let old = make_project(td.path(), "old");
    std::fs::create_dir(install.dir.join("real")).unwrap();
    let data = td.path().join("data");
    let restore = |target: &str| {
        let set = LinkSet {
            time: "t".into(),
            install_dir: install.dir.clone(),
            links: BTreeMap::from([("imports".to_string(), Some(PathBuf::from(target)))]),
            folders: None,
            real: None,
        };
        build_restore_plan(&install, &set, now(), &data)
    };
    let plan = restore(r"..\old\imports").unwrap();
    assert_eq!(plan.steps[0].action, link_to(&old.join("imports"), true));
    let err = restore(r"..\inst\real").unwrap_err();
    assert!(matches!(err, PlanError::Target(..)), "{err:?}");
}

/// A link that already points into the project is kept, not remade; a stale one is not.
#[cfg(windows)]
#[test]
fn correct_links_are_kept() {
    let td = tempfile::tempdir().unwrap();
    let install = make_install(td.path());
    let project = make_project(td.path(), "proj");
    let other = make_project(td.path(), "other");
    std::fs::create_dir(project.join("themes")).unwrap();
    let imports = install.dir.join("imports");
    assert!(common::make_junction(&project.join("imports"), &imports));
    assert!(common::make_junction(
        &other.join("imports"),
        &install.dir.join("themes")
    ));
    let plan = build_plan(
        &install,
        &project,
        &BTreeSet::new(),
        now(),
        &td.path().join("data"),
    )
    .unwrap();
    let action = |name: &str| {
        let step = plan.steps.iter().find(|s| s.name == name).unwrap();
        step.action.clone()
    };
    assert_eq!(action("imports"), Action::Keep);
    assert_eq!(action("themes"), link_to(&project.join("themes"), true));
    assert_eq!(
        action("shell.nss"),
        link_to(&project.join("shell.nss"), false)
    );
}

/// A refusal names both states as the user reads them.
#[test]
fn a_changed_entry_is_described_in_words() {
    let td = tempfile::tempdir().unwrap();
    let (fake, plan) = fake_world(td.path());
    let imports = plan.install_dir.join("imports");
    fake.remove(&imports);
    fake.file(&imports, b"x");
    let (_, why) = execute(&plan, &fake).failed.unwrap();
    let old = td.path().join("old").join("imports");
    assert_eq!(
        why,
        format!(
            "it changed since the plan was made: expected \"→ {}\", found \"real file\"",
            old.display()
        )
    );
}
