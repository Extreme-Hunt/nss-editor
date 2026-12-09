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

/// Waits out the workspace refresh, so diagnostics match the text.
fn settle(harness: &mut H) {
    std::thread::sleep(std::time::Duration::from_millis(200));
    harness.run();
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
