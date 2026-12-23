//! What the app does with its command line: `--version`, a project folder, a `.nss` file.

mod common;

use common::*;
use nss_editor::app::App;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A project in a folder with a space and a non-ASCII letter, as "Open with" may pass it.
fn a_project(td: &tempfile::TempDir) -> PathBuf {
    let root = td.path().join("Mijn menu's é");
    std::fs::create_dir_all(root.join("imports")).unwrap();
    std::fs::write(root.join("shell.nss"), "import 'imports/a b.nss'\n").unwrap();
    std::fs::write(root.join("imports/a b.nss"), "item(title='a')\n").unwrap();
    root
}

fn opened(path: &Path) -> H {
    harness_for(App::new(Some(path.to_path_buf()), None))
}

#[test]
fn version_is_printed_without_a_window() {
    let out = Command::new(env!("CARGO_BIN_EXE_nss-editor"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap().trim(),
        concat!("NSS Editor ", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn a_file_opens_its_project_and_then_itself() {
    let td = tempfile::tempdir().unwrap();
    let root = a_project(&td);
    for file in [root.join("imports/a b.nss"), root.join("shell.nss")] {
        let h = opened(&file);
        assert_eq!(h.state().workspace().unwrap().root(), root);
        assert_eq!(h.state().active(), Some(file.as_path()));
    }
}

#[test]
fn a_folder_opens_without_a_file_even_when_named_like_one() {
    let td = tempfile::tempdir().unwrap();
    let root = td.path().join("menu.nss");
    std::fs::rename(a_project(&td), &root).unwrap();
    let h = opened(&root);
    assert_eq!(h.state().workspace().unwrap().root(), root);
    assert_eq!(h.state().active(), None);
}

#[test]
fn a_file_outside_any_project_says_why_it_does_not_open() {
    let td = tempfile::tempdir().unwrap();
    let stray = td.path().join("stray.nss");
    std::fs::write(&stray, "item(title='a')\n").unwrap();
    let h = opened(&stray);
    assert!(h.state().workspace().is_none());
    let said = status_text(&h);
    assert!(
        said.contains("stray.nss") && said.contains("shell.nss"),
        "{said}"
    );
}

#[test]
fn a_path_that_is_gone_says_so() {
    let td = tempfile::tempdir().unwrap();
    let h = opened(&td.path().join("gone.nss"));
    assert!(h.state().workspace().is_none());
    assert!(
        status_text(&h).contains("Could not open"),
        "{}",
        status_text(&h)
    );
}
