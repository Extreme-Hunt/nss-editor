//! New, copy and export projects, and the window title.

mod common;

use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use common::{can_symlink, copy_dir, harness, type_in_editor};
use eframe::egui::ViewportCommand;
use nss_editor::install::{FoundBy, Install};
use nss_editor::projects::{copy_project, export_zip, new_project};
use nss_editor::workspace::Workspace;

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user")
}

/// A copy of the user fixture in a new tempdir.
fn source() -> tempfile::TempDir {
    let td = tempfile::tempdir().unwrap();
    copy_dir(&fixture_dir(), td.path());
    td
}

/// Every file under `root` (links followed), relative with `/`, minus `.nss-editor` and `.git`.
fn files_of(root: &Path) -> BTreeSet<String> {
    fn go(root: &Path, rel: &str, out: &mut BTreeSet<String>) {
        for e in std::fs::read_dir(root.join(rel)).unwrap() {
            let name = e.unwrap().file_name().to_string_lossy().into_owned();
            if name == ".nss-editor" || name == ".git" {
                continue;
            }
            let rel = if rel.is_empty() {
                name
            } else {
                format!("{rel}/{name}")
            };
            if root.join(&rel).is_dir() {
                go(root, &rel, out);
            } else {
                out.insert(rel);
            }
        }
    }
    let mut out = BTreeSet::new();
    go(root, "", &mut out);
    out
}

#[cfg(windows)]
#[test]
fn copy_of_linked_project_is_real() {
    let src = source();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("extra.nss"), "// extra\n").unwrap();
    // A junctioned subfolder, and a junction that loops back to the project root.
    assert!(common::make_junction(
        outside.path(),
        &src.path().join("linked")
    ));
    assert!(common::make_junction(
        src.path(),
        &src.path().join("imports").join("loop")
    ));
    let dest = tempfile::tempdir().unwrap();
    let dest = dest.path().join("copy");

    let report = copy_project(src.path(), &dest).unwrap();

    assert_eq!(
        std::fs::read_to_string(dest.join("linked").join("extra.nss")).unwrap(),
        "// extra\n"
    );
    assert!(
        report
            .files
            .contains(&PathBuf::from("linked").join("extra.nss"))
    );
    assert_eq!(report.skipped, vec![PathBuf::from("imports").join("loop")]);
    assert!(!dest.join("imports").join("loop").exists());
    // Nothing in the copy leads back out: every folder resolves inside the copy.
    let dest_real = dest.canonicalize().unwrap();
    for rel in ["linked", "imports", "themes"] {
        assert!(
            dest.join(rel)
                .canonicalize()
                .unwrap()
                .starts_with(&dest_real),
            "{rel} resolves outside the copy"
        );
    }
    // Writing into the copy leaves the linked target alone.
    std::fs::write(dest.join("linked").join("extra.nss"), "changed").unwrap();
    assert_eq!(
        std::fs::read_to_string(outside.path().join("extra.nss")).unwrap(),
        "// extra\n"
    );
}

#[test]
fn copy_of_file_symlink_is_a_real_file() {
    let src = source();
    if !can_symlink(src.path()) {
        eprintln!("skipped: no symlink privilege");
        return;
    }
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("real.nss"), "// real\n").unwrap();
    common::make_link(
        &outside.path().join("real.nss"),
        &src.path().join("link.nss"),
        false,
    );
    let dest = tempfile::tempdir().unwrap();
    let dest = dest.path().join("copy");
    copy_project(src.path(), &dest).unwrap();
    let meta = std::fs::symlink_metadata(dest.join("link.nss")).unwrap();
    assert!(meta.file_type().is_file(), "a link was copied as a link");
    assert_eq!(
        std::fs::read_to_string(dest.join("link.nss")).unwrap(),
        "// real\n"
    );
}

#[test]
fn copy_refuses_bad_destinations() {
    let src = source();
    // Non-empty.
    let full = tempfile::tempdir().unwrap();
    std::fs::write(full.path().join("keep.txt"), "x").unwrap();
    assert!(copy_project(src.path(), full.path()).is_err());
    assert!(full.path().join("keep.txt").exists());
    // Inside the source.
    let inside = src.path().join("sub").join("copy");
    assert!(copy_project(src.path(), &inside).is_err());
    assert!(!inside.exists());
    // The source itself.
    assert!(copy_project(src.path(), src.path()).is_err());
    // A parent of the source (the source is inside the destination).
    assert!(copy_project(src.path(), src.path().parent().unwrap()).is_err());
}

#[cfg(windows)]
#[test]
fn copy_refuses_destination_through_a_link_into_the_source() {
    let src = source();
    let links = tempfile::tempdir().unwrap();
    let via = links.path().join("via");
    assert!(common::make_junction(src.path(), &via));
    let dest = via.join("imports").join("copy");
    assert!(copy_project(src.path(), &dest).is_err());
    assert!(!src.path().join("imports").join("copy").exists());
}

#[test]
fn export_zip_lists_files() {
    let src = source();
    std::fs::create_dir_all(src.path().join(".nss-editor")).unwrap();
    std::fs::write(src.path().join(".nss-editor").join("state.json"), "{}").unwrap();
    let out = tempfile::tempdir().unwrap();
    let zip_path = out.path().join("project.zip");

    let report = export_zip(src.path(), &zip_path).unwrap();

    let mut archive = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
    let names: BTreeSet<String> = archive
        .file_names()
        .map(|n| n.unwrap().into_owned())
        .collect();
    assert_eq!(names, files_of(src.path()));
    assert_eq!(report.files.len(), names.len());
    assert!(names.iter().all(|n| !n.contains('\\')));
    for name in &names {
        let mut bytes = Vec::new();
        archive
            .by_name(name)
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(
            bytes,
            std::fs::read(src.path().join(name)).unwrap(),
            "{name}"
        );
    }
    // A zip inside the project is refused.
    assert!(export_zip(src.path(), &src.path().join("self.zip")).is_err());
}

#[test]
fn copy_matches_the_source_tree() {
    let src = source();
    std::fs::create_dir_all(src.path().join(".git")).unwrap();
    std::fs::write(src.path().join(".git").join("HEAD"), "x").unwrap();
    let dest = tempfile::tempdir().unwrap();
    // An existing empty folder is fine.
    copy_project(src.path(), dest.path()).unwrap();
    assert_eq!(files_of(dest.path()), files_of(src.path()));
    assert!(!dest.path().join(".git").exists());
}

#[test]
fn new_project_opens() {
    let td = tempfile::tempdir().unwrap();
    let dest = td.path().join("fresh");
    new_project(&dest).unwrap();
    assert!(dest.join("imports").is_dir() && dest.join("themes").is_dir());
    let ws = Workspace::open(&dest).unwrap();
    assert!(ws.diagnostics().is_empty(), "{:?}", ws.diagnostics());
    // Not over an existing project.
    assert!(new_project(&dest).is_err());
}

#[test]
fn title_marks_active_and_dirty() {
    let src = source();
    let install_dir = tempfile::tempdir().unwrap();
    let mut h = harness(src.path());
    let name = src
        .path()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    // Not active until the install says so.
    assert_eq!(h.state().window_title(), format!("NSS Editor — {name}"));

    // The `config` override names the project's shell.nss, so no link is needed.
    h.state_mut().set_install(Some(Install {
        dir: install_dir.path().to_path_buf(),
        found_by: FoundBy::Manual,
        config_override: Some(src.path().join("shell.nss")),
    }));
    h.run();
    assert_eq!(
        h.state().window_title(),
        format!("NSS Editor — {name} (active)")
    );

    common::open_develop(&mut h);
    type_in_editor(&mut h, "x");
    assert_eq!(
        h.state().window_title(),
        format!("NSS Editor — {name} (active) •")
    );
    // Sent only when it changes: a settled frame sends none.
    h.run();
    assert!(
        !common::sent_commands(&h)
            .iter()
            .any(|c| matches!(c, ViewportCommand::Title(_)))
    );
}
