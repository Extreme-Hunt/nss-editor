mod common;

use common::{make_link, require_symlinks};
use nss_editor::config::Settings;
use nss_editor::install::{
    EntryState, FakeReg, FoundBy, Install, Live, RegRoot, active_project, detect,
    detect_for_helper_in, detect_in, entry_state, live, live_with, managed_names,
    unlinkable_entries,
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

fn settings_with(dir: &Path) -> Settings {
    Settings {
        install_dir: Some(dir.to_path_buf()),
        ..Settings::default()
    }
}

/// Every case uses tempdirs, including the "default" location.
#[test]
fn detect_order() {
    let td = tempfile::tempdir().unwrap();
    let manual = install_dir(td.path(), "manual", true);
    let registry = install_dir(td.path(), "registry", true);
    let default = install_dir(td.path(), "default", true);
    let no_dll = install_dir(td.path(), "no-dll", false);
    let found =
        |s: &Settings, r: &FakeReg, d: &Path| detect_in(s, r, d).map(|i| (i.dir, i.found_by));

    let reg = registry_pointing_at(&registry);
    assert_eq!(
        found(&settings_with(&manual), &reg, &default),
        Some((manual.clone(), FoundBy::Manual))
    );
    assert_eq!(
        found(&Settings::default(), &reg, &default),
        Some((registry.clone(), FoundBy::Registry))
    );
    assert_eq!(
        found(&Settings::default(), &FakeReg::default(), &default),
        Some((default.clone(), FoundBy::Default))
    );
    // A manual folder without shell.dll is skipped in favor of the registry one.
    assert_eq!(
        found(&settings_with(&no_dll), &reg, &default),
        Some((registry, FoundBy::Registry))
    );
    // A registry folder without shell.dll is skipped in favor of the default.
    assert_eq!(
        found(
            &Settings::default(),
            &registry_pointing_at(&no_dll),
            &default
        ),
        Some((default, FoundBy::Default))
    );
    // Nothing valid anywhere.
    assert_eq!(
        found(
            &settings_with(&no_dll),
            &registry_pointing_at(&no_dll),
            &no_dll
        ),
        None
    );
}

/// The elevated helper trusts only HKLM: a CLSID value under HKCR (which merges the user's
/// HKCU\Software\Classes over HKLM) or HKCU never steers it, and the manual setting is not read.
#[test]
fn helper_detection_reads_hklm_only() {
    let td = tempfile::tempdir().unwrap();
    let planted = install_dir(td.path(), "planted", true);
    let machine = install_dir(td.path(), "machine", true);
    let default = install_dir(td.path(), "default", true);
    let dll = |dir: &Path| dir.join("shell.dll").display().to_string();

    let mut reg = registry_pointing_at(&planted);
    reg.set(
        RegRoot::Hkcu,
        &format!(r"Software\Classes\{CLSID_KEY}"),
        "",
        &dll(&planted),
    );
    let found = detect_for_helper_in(&reg, &default).unwrap();
    assert_eq!(
        (found.dir, found.found_by),
        (default.clone(), FoundBy::Default)
    );

    reg.set(
        RegRoot::Hklm,
        &format!(r"SOFTWARE\Classes\{CLSID_KEY}"),
        "",
        &dll(&machine),
    );
    let found = detect_for_helper_in(&reg, &default).unwrap();
    assert_eq!((found.dir, found.found_by), (machine, FoundBy::Registry));
    // The normal instance keeps reading HKCR.
    let found = detect_in(&Settings::default(), &reg, &default).unwrap();
    assert_eq!(found.dir, planted);
}

#[test]
fn relative_candidates_and_override_are_ignored() {
    let td = tempfile::tempdir().unwrap();
    let default = install_dir(td.path(), "default", true);
    // A relative registry value has a relative parent; a relative manual folder too.
    let mut reg = FakeReg::default();
    reg.set(RegRoot::Hkcr, CLSID_KEY, "", "shell.dll");
    let relative = Settings {
        install_dir: Some(PathBuf::from("rel")),
        ..Settings::default()
    };
    let found = detect_in(&relative, &reg, &default).unwrap();
    assert_eq!(found.found_by, FoundBy::Default);

    reg.set(
        RegRoot::Hklm,
        r"SOFTWARE\Nilesoft\Shell",
        "config",
        r"rel\shell.nss",
    );
    assert_eq!(
        detect_in(&relative, &reg, &default)
            .unwrap()
            .config_override,
        None
    );
    reg.set(RegRoot::Hklm, r"SOFTWARE\Nilesoft\Shell", "config", "");
    assert_eq!(
        detect_in(&relative, &reg, &default)
            .unwrap()
            .config_override,
        None
    );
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
}

#[test]
#[ignore = "needs the symlink privilege (Developer Mode)"]
fn entry_states_of_symlinks() {
    let td = tempfile::tempdir().unwrap();
    require_symlinks(td.path());
    std::fs::write(td.path().join("f.nss"), "x").unwrap();
    std::fs::create_dir(td.path().join("d")).unwrap();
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
    // Not linkable: files that are no `.nss`, and a `.local` folder.
    std::fs::write(project.join("README.md"), "x").unwrap();
    std::fs::write(project.join(".gitignore"), "x").unwrap();
    std::fs::write(project.join("shell.exe.manifest"), "x").unwrap();
    std::fs::create_dir_all(project.join("shell.exe.local")).unwrap();
    // Nor dot-names: a project's tooling folders and hidden files.
    std::fs::create_dir_all(project.join(".vscode")).unwrap();
    std::fs::create_dir_all(project.join(".github")).unwrap();
    std::fs::write(project.join(".hidden.nss"), "x").unwrap();

    let names = managed_names(&project, &inst);
    assert_eq!(
        names,
        ["extra.nss", "imports", "scripts", "shell.nss", "themes"]
    );
    // What Apply leaves out, without the dot-names.
    assert_eq!(
        unlinkable_entries(&project),
        [
            "LICENSE",
            "README.md",
            "shell.dll",
            "shell.exe.local",
            "shell.exe.manifest",
            "tool.exe"
        ]
    );
}

#[test]
#[ignore = "needs the symlink privilege (Developer Mode)"]
fn managed_names_lists_install_symlinks() {
    let td = tempfile::tempdir().unwrap();
    require_symlinks(td.path());
    let project = td.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("extra.nss"), "x").unwrap();
    let inst = install_dir(td.path(), "inst", true);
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

/// `live` with what the install's entries are given, so no symlink is needed.
fn live_among(entries: &[(&str, &Path)], inst: &Path, project: &Path) -> Live {
    let install = Install {
        dir: inst.to_path_buf(),
        found_by: FoundBy::Manual,
        config_override: None,
    };
    live_with(Some(&install), Some(project), &|path| {
        let name = path.file_name().unwrap().to_str().unwrap();
        match entries.iter().find(|(n, _)| *n == name) {
            Some((_, target)) => EntryState::Link {
                target: target.to_path_buf(),
                dir: !name.ends_with(".nss"),
            },
            None if path.starts_with(inst) => EntryState::Missing,
            None => entry_state(path),
        }
    })
}

#[test]
fn live_says_what_is_not_linked() {
    let td = tempfile::tempdir().unwrap();
    let inst = install_dir(td.path(), "inst", true);
    let project = td.path().join("project");
    std::fs::create_dir_all(project.join("imports")).unwrap();
    std::fs::create_dir_all(project.join("scripts")).unwrap();
    std::fs::write(project.join("shell.nss"), "x").unwrap();
    let [shell, imports, scripts] = ["shell.nss", "imports", "scripts"].map(|n| project.join(n));

    let all = [
        ("shell.nss", shell.as_path()),
        ("imports", imports.as_path()),
        ("scripts", scripts.as_path()),
    ];
    let yes = |unlinked: &[&str]| Live::Yes {
        unlinked: unlinked.iter().map(|s| s.to_string()).collect(),
    };
    assert_eq!(live_among(&all, &inst, &project), yes(&[]));
    // `themes` is in neither: there is nothing to link.
    assert_eq!(live_among(&all[..2], &inst, &project), yes(&["scripts"]));
    let elsewhere = td.path().join("other");
    let mixed = [all[0], ("imports", elsewhere.as_path()), all[2]];
    assert_eq!(live_among(&mixed, &inst, &project), yes(&["imports"]));
    // Shell loads another project, or its own files.
    let other = elsewhere.join("shell.nss");
    assert_eq!(
        live_among(&[("shell.nss", other.as_path())], &inst, &project),
        Live::No
    );
    assert_eq!(live_among(&[], &inst, &project), Live::No);
}

#[test]
fn live_follows_the_config_override() {
    let td = tempfile::tempdir().unwrap();
    let project = td.path().join("project");
    std::fs::create_dir_all(project.join("imports")).unwrap();
    std::fs::write(project.join("shell.nss"), "x").unwrap();
    let mut install = Install {
        dir: install_dir(td.path(), "inst", true),
        found_by: FoundBy::Manual,
        config_override: Some(project.join("shell.nss")),
    };
    // Shell reads the project itself, so no link matters.
    let yes = Live::Yes { unlinked: vec![] };
    assert_eq!(live(Some(&install), Some(&project)), yes);
    install.config_override = Some(td.path().join("other").join("shell.nss"));
    assert_eq!(live(Some(&install), Some(&project)), Live::No);
    assert_eq!(live(None, Some(&project)), Live::Unknown);
    assert_eq!(live(Some(&install), None), Live::Unknown);
}

#[test]
fn no_active_project_without_a_shell_nss_link() {
    let td = tempfile::tempdir().unwrap();
    let inst = install_dir(td.path(), "inst", true);
    let install = Install {
        dir: inst,
        found_by: FoundBy::Manual,
        config_override: None,
    };
    assert_eq!(active_project(&install), None);
}

#[test]
#[ignore = "needs the symlink privilege (Developer Mode)"]
fn active_project_follows_a_shell_nss_symlink() {
    let td = tempfile::tempdir().unwrap();
    require_symlinks(td.path());
    let inst = install_dir(td.path(), "inst", true);
    let install = Install {
        dir: inst.clone(),
        found_by: FoundBy::Manual,
        config_override: None,
    };
    let project = td.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("shell.nss"), "x").unwrap();
    make_link(&project.join("shell.nss"), &inst.join("shell.nss"), false);
    assert_eq!(active_project(&install), Some(project));
}

/// Directory junctions need no privilege, so these run everywhere on Windows.
#[cfg(windows)]
mod junctions {
    use super::*;
    use common::make_junction;

    #[test]
    fn entry_state_of_junctions() {
        let td = tempfile::tempdir().unwrap();
        let target = td.path().join("target");
        std::fs::create_dir(&target).unwrap();
        let live = td.path().join("live");
        assert!(make_junction(&target, &live));
        match entry_state(&live) {
            EntryState::Link { target: t, dir } => {
                assert!(dir);
                assert!(t.ends_with("target"), "{t:?}");
            }
            other => panic!("{other:?}"),
        }
        // Reading never follows or touches the target.
        assert!(target.is_dir());

        // Dangling: the target is gone, the junction is still a link.
        let gone = td.path().join("gone");
        std::fs::create_dir(&gone).unwrap();
        let dangling = td.path().join("dangling");
        assert!(make_junction(&gone, &dangling));
        std::fs::remove_dir(&gone).unwrap();
        assert!(matches!(
            entry_state(&dangling),
            EntryState::Link { dir: true, .. }
        ));
    }

    #[test]
    fn managed_names_lists_install_junctions() {
        let td = tempfile::tempdir().unwrap();
        let project = td.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let inst = install_dir(td.path(), "inst", true);
        let gone = td.path().join("gone");
        std::fs::create_dir(&gone).unwrap();
        assert!(make_junction(&gone, &inst.join("old")));
        std::fs::remove_dir(&gone).unwrap();
        // A real folder in the install is not a link, so the project does not own it.
        std::fs::create_dir(inst.join("real")).unwrap();
        assert_eq!(
            managed_names(&project, &inst),
            ["imports", "old", "scripts", "shell.nss", "themes"]
        );
    }

    #[test]
    fn active_project_resolves_a_link_target_from_the_install() {
        // A junction can only point at a folder, but it still exercises the link branch of
        // active_project end to end: the answer is the parent of the (absolute) target.
        let td = tempfile::tempdir().unwrap();
        let inst = install_dir(td.path(), "inst", true);
        let project = td.path().join("project");
        std::fs::create_dir(&project).unwrap();
        assert!(make_junction(&project, &inst.join("shell.nss")));
        let install = Install {
            dir: inst,
            found_by: FoundBy::Manual,
            config_override: None,
        };
        assert_eq!(
            active_project(&install).map(|p| p.canonicalize().unwrap()),
            Some(td.path().canonicalize().unwrap())
        );
    }
}

/// Read only: looks at this machine's registry and folder.
#[cfg(windows)]
#[test]
#[ignore = "reads the real Shell install"]
fn real_install_detected() {
    let found = detect(&Settings::default(), &nss_editor::install::RealReg).unwrap();
    assert_eq!(found.dir, PathBuf::from(r"C:\Program Files\Nilesoft Shell"));
    assert_eq!(found.found_by, FoundBy::Registry);
}

#[test]
fn the_install_folder_itself_is_live_when_shell_loads_its_own_files() {
    let td = tempfile::tempdir().unwrap();
    let dir = td.path().to_path_buf();
    std::fs::create_dir(dir.join("imports")).unwrap();
    std::fs::write(dir.join("shell.nss"), "").unwrap();
    let mut install = Install {
        dir: dir.clone(),
        found_by: FoundBy::Manual,
        config_override: None,
    };
    let unlinked = Vec::new();
    assert_eq!(live(Some(&install), Some(&dir)), Live::Yes { unlinked });
    // Not when a config elsewhere goes before it.
    let other = tempfile::tempdir().unwrap();
    install.config_override = Some(other.path().join("shell.nss"));
    assert_eq!(live(Some(&install), Some(&dir)), Live::No);
}
