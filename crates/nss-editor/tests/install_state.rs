mod common;

use common::{can_symlink, make_link};
use nss_editor::config::Settings;
use nss_editor::install::{
    EntryState, FakeReg, FoundBy, Install, RegRoot, active_project, detect, entry_state,
    managed_names,
};
use std::path::{Path, PathBuf};

const CLSID_KEY: &str = r"CLSID\{BAE3934B-8A6A-4BFB-81BD-3FC599A1BAF1}\InprocServer32";

fn install_dir(root: &Path, name: &str, with_dll: bool) -> PathBuf {
    let dir = root.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    if with_dll {
        std::fs::write(dir.join("shell.dll"), b"x").unwrap();
    }
    dir
}

fn registry_pointing_at(dir: &Path) -> FakeReg {
    let mut reg = FakeReg::default();
    reg.set(
        RegRoot::Hkcr,
        CLSID_KEY,
        "",
        &dir.join("shell.dll").display().to_string(),
    );
    reg
}

#[test]
fn detect_order() {
    let td = tempfile::tempdir().unwrap();
    let manual = install_dir(td.path(), "manual", true);
    let registry = install_dir(td.path(), "registry", true);
    let reg = registry_pointing_at(&registry);
    let settings = Settings {
        install_dir: Some(manual.clone()),
    };

    let found = detect(&settings, &reg).unwrap();
    assert_eq!((found.dir, found.found_by), (manual, FoundBy::Manual));

    let found = detect(&Settings::default(), &reg).unwrap();
    assert_eq!(
        (found.dir, found.found_by),
        (registry.clone(), FoundBy::Registry)
    );

    // A manual folder without shell.dll is skipped in favor of the registry one.
    let no_dll = install_dir(td.path(), "no-dll", false);
    let settings = Settings {
        install_dir: Some(no_dll.clone()),
    };
    let found = detect(&settings, &reg).unwrap();
    assert_eq!((found.dir, found.found_by), (registry, FoundBy::Registry));

    // A registry folder without shell.dll is skipped too; only the default location is left,
    // and that one is the machine's own.
    let found = detect(&settings, &registry_pointing_at(&no_dll));
    assert!(found.is_none_or(|i| i.found_by == FoundBy::Default));
}

#[test]
fn override_read() {
    let td = tempfile::tempdir().unwrap();
    let dir = install_dir(td.path(), "inst", true);
    let mut reg = registry_pointing_at(&dir);
    reg.set(
        RegRoot::Hklm,
        r"SOFTWARE\Nilesoft\Shell",
        "config",
        r"D:\x\shell.nss",
    );
    let found = detect(&Settings::default(), &reg).unwrap();
    assert_eq!(
        found.config_override,
        Some(PathBuf::from(r"D:\x\shell.nss"))
    );
    assert_eq!(active_project(&found), Some(PathBuf::from(r"D:\x")));

    // HKCU wins over HKLM; an empty value counts as absent.
    reg.set(
        RegRoot::Hkcu,
        r"Software\Nilesoft\Shell",
        "config",
        r"E:\y\shell.nss",
    );
    let found = detect(&Settings::default(), &reg).unwrap();
    assert_eq!(
        found.config_override,
        Some(PathBuf::from(r"E:\y\shell.nss"))
    );
    reg.set(RegRoot::Hkcu, r"Software\Nilesoft\Shell", "config", "");
    let found = detect(&Settings::default(), &reg).unwrap();
    assert_eq!(
        found.config_override,
        Some(PathBuf::from(r"D:\x\shell.nss"))
    );
}

#[test]
fn entry_states() {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("f.nss"), "x").unwrap();
    std::fs::create_dir(td.path().join("d")).unwrap();
    assert_eq!(entry_state(&td.path().join("f.nss")), EntryState::RealFile);
    assert_eq!(entry_state(&td.path().join("d")), EntryState::RealDir);
    assert_eq!(entry_state(&td.path().join("nope")), EntryState::Missing);

    if !can_symlink(td.path()) {
        println!("skipped: no symlink privilege");
        return;
    }
    let target = td.path().join("d");
    make_link(&target, &td.path().join("dl"), true);
    make_link(&td.path().join("f.nss"), &td.path().join("fl"), false);
    assert_eq!(
        entry_state(&td.path().join("dl")),
        EntryState::Link {
            target: target.clone(),
            dir: true
        }
    );
    assert_eq!(
        entry_state(&td.path().join("fl")),
        EntryState::Link {
            target: td.path().join("f.nss"),
            dir: false
        }
    );
    // Reading a link never follows it: a dangling one is still a link.
    make_link(&td.path().join("gone"), &td.path().join("dangling"), false);
    assert!(matches!(
        entry_state(&td.path().join("dangling")),
        EntryState::Link { .. }
    ));
}

#[test]
fn managed_names_union() {
    let td = tempfile::tempdir().unwrap();
    let project = td.path().join("project");
    let inst = install_dir(td.path(), "inst", true);
    std::fs::create_dir_all(project.join(".nss-editor")).unwrap();
    std::fs::create_dir_all(project.join(".git")).unwrap();
    std::fs::write(project.join("extra.nss"), "x").unwrap();
    std::fs::write(project.join("shell.dll"), "x").unwrap();
    std::fs::write(project.join("tool.exe"), "x").unwrap();
    std::fs::write(project.join("LICENSE"), "x").unwrap();
    std::fs::write(inst.join("shell.exe"), "x").unwrap();

    let names = managed_names(&project, &inst);
    assert_eq!(
        names,
        ["extra.nss", "imports", "scripts", "shell.nss", "themes"]
    );

    if !can_symlink(td.path()) {
        println!("skipped: no symlink privilege");
        return;
    }
    make_link(&td.path().join("gone"), &inst.join("old"), false);
    let names = managed_names(&project, &inst);
    assert_eq!(
        names,
        [
            "extra.nss",
            "imports",
            "old",
            "scripts",
            "shell.nss",
            "themes"
        ]
    );
}

#[test]
fn active_project_follows_shell_nss_link() {
    let td = tempfile::tempdir().unwrap();
    let inst = install_dir(td.path(), "inst", true);
    let make = |config_override| Install {
        dir: inst.clone(),
        found_by: FoundBy::Manual,
        config_override,
    };
    assert_eq!(active_project(&make(None)), None);
    if !can_symlink(td.path()) {
        println!("skipped: no symlink privilege");
        return;
    }
    let project = td.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("shell.nss"), "x").unwrap();
    make_link(&project.join("shell.nss"), &inst.join("shell.nss"), false);
    assert_eq!(active_project(&make(None)), Some(project));
}

/// Read only: looks at this machine's registry and folder.
#[cfg(windows)]
#[test]
#[ignore]
fn real_install_detected() {
    let found = detect(&Settings::default(), &nss_editor::install::RealReg).unwrap();
    assert_eq!(found.dir, PathBuf::from(r"C:\Program Files\Nilesoft Shell"));
    assert_eq!(found.found_by, FoundBy::Registry);
}
