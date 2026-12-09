//! The text editor's gutter: line numbers, the current line and problem markers.
//!
//! Accessibility contract (what these tests query): the gutter is a group labelled
//! "Line numbers" holding one label per visible logical line ("1", "2", ...). The current
//! line's label is toggled on (`WidgetInfo::selected`), every other one off. A line with an
//! error or warning also has a button "Error on line N" / "Warning on line N".

mod common;

use std::path::PathBuf;

use common::*;
use eframe::egui::Key;
use eframe::egui::accesskit::Toggled;
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::workspace::FsChange;

const THREE_LINES: &[u8] = b"item(title='a')\nitem(title='b')\nitem(title='c')";

fn open_shell(files: &[(&str, &[u8])]) -> (tempfile::TempDir, H, PathBuf) {
    let (td, mut harness) = project(files);
    open_in_tree(&mut harness, "shell.nss");
    let file = td.path().join("shell.nss");
    (td, harness, file)
}

fn has_line(harness: &H, n: &str) -> bool {
    harness
        .get_by_label("Line numbers")
        .query_by_label(n)
        .is_some()
}

fn is_current(harness: &H, n: &str) -> bool {
    harness
        .get_by_label("Line numbers")
        .get_by_label(n)
        .accesskit_node()
        .toggled()
        == Some(Toggled::True)
}

#[test]
fn gutter_numbers_each_line() {
    let (_td, harness, _) = open_shell(&[("shell.nss", THREE_LINES)]);
    for n in ["1", "2", "3"] {
        assert!(has_line(&harness, n), "no line number {n}");
    }
    assert!(!has_line(&harness, "4"));
}

#[test]
fn cursor_line_is_current() {
    let (_td, mut harness, _) = open_shell(&[("shell.nss", THREE_LINES)]);
    let line2 = THREE_LINES.iter().position(|&b| b == b'\n').unwrap() + 1;
    harness.state_mut().set_cursor_byte(line2 + 3);
    harness.run();
    assert!(is_current(&harness, "2"));
    assert!(!is_current(&harness, "1"));
    assert!(!is_current(&harness, "3"));

    // The keyboard moves it too.
    harness.key_press(Key::ArrowDown);
    harness.run();
    assert!(is_current(&harness, "3"));
    assert!(!is_current(&harness, "2"));
}

#[test]
fn error_line_has_a_marker() {
    let src: &[u8] = b"item(title='a')\nitem(title=)\nitem(title='c')\n";
    let (_td, mut harness, file) = open_shell(&[("shell.nss", src)]);
    settle(&mut harness);
    let diag = harness
        .state()
        .workspace()
        .unwrap()
        .diagnostics()
        .iter()
        .find(|d| d.file == file)
        .cloned()
        .expect("the file has an error");
    let gutter = harness.get_by_label("Line numbers");
    assert!(gutter.query_by_label("Error on line 2").is_some());
    assert!(gutter.query_by_label("Error on line 1").is_none());
    assert!(gutter.query_by_label("Error on line 3").is_none());

    // Hovering shows the message (the problems list shows it too).
    let shown = |harness: &H| harness.query_all_by_label_contains(&diag.message).count();
    let before = shown(&harness);
    harness
        .get_by_label("Line numbers")
        .get_by_label("Error on line 2")
        .hover();
    harness.run();
    assert_eq!(
        shown(&harness),
        before + 1,
        "no tooltip with {:?}",
        diag.message
    );

    // Clicking selects the diagnostic's range: the caret lands at its start.
    harness
        .get_by_label("Line numbers")
        .get_by_label("Error on line 2")
        .click();
    harness.run();
    assert_eq!(
        harness.state().caret_byte(),
        Some(usize::from(diag.range.start()))
    );
}

#[test]
fn a_recreated_file_gets_fresh_line_starts() {
    let (_td, mut harness, file) = open_shell(&[("shell.nss", THREE_LINES)]);
    assert!(has_line(&harness, "3"));
    // Deleted and created again between two frames (e.g. by a branch checkout): the watcher
    // builds a new document for the same path, and the editor still shows that path. Its
    // error on line 6 is at a byte offset that was on line 2 of the old text.
    let ws = harness.state_mut().workspace_mut().unwrap();
    std::fs::remove_file(&file).unwrap();
    ws.handle_fs_change(FsChange::Removed(file.clone()));
    std::fs::write(&file, "\n\n\n\n\nitem(title=)\n").unwrap();
    ws.handle_fs_change(FsChange::Created(file.clone()));
    assert_eq!(harness.state().active(), Some(file.as_path()));
    settle(&mut harness);
    assert!(has_line(&harness, "7"));
    let gutter = harness.get_by_label("Line numbers");
    assert!(gutter.query_by_label("Error on line 6").is_some());
    assert!(gutter.query_by_label("Error on line 2").is_none());
}
