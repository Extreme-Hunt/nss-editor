mod common;

use std::path::{Path, PathBuf};

use common::*;
use eframe::egui::{self, Key, Modifiers, ViewportCommand};
use egui_kittest::kittest::Queryable;

#[test]
fn file_tree_opens_tab() {
    let (td, mut harness) = fixture();
    assert!(!has_tab(&harness, "develop.nss"));
    open_develop(&mut harness);
    let active = harness.state().active().unwrap().to_path_buf();
    assert!(active.ends_with("develop.nss"), "{active:?}");
    assert_eq!(active, develop(&td));
    assert!(has_tab(&harness, "develop.nss"));
}

#[test]
fn tree_lists_every_project_file() {
    let (td, harness) = fixture();
    let ws = harness.state().workspace().unwrap();
    let files: Vec<PathBuf> = ws.files().map(Path::to_path_buf).collect();
    assert_eq!(files.len(), 12);
    let tree = harness.get_by_label("Files");
    for f in &files {
        let name = f.file_name().unwrap().to_str().unwrap();
        assert!(tree.query_by_label(name).is_some(), "{name} missing");
    }
    // The themes are only imported from comments, so they are drawn greyed.
    let theme = td.path().join("themes").join("catppuccin-mocha-blue.nss");
    assert!(!ws.is_reachable(&theme));
    assert!(ws.is_reachable(&develop(&td)));
}

#[test]
fn typing_marks_dirty_and_ctrl_s_saves() {
    let (td, mut harness) = fixture();
    let original = disk(&td);
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    assert!(has_tab(&harness, "develop.nss ●"));
    assert!(!has_tab(&harness, "develop.nss"));
    let edited = active_text(&harness);
    assert_ne!(edited, original);

    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
    assert_eq!(disk(&td), edited);
    assert!(has_tab(&harness, "develop.nss"));
    assert!(!has_tab(&harness, "develop.nss ●"));
}

#[test]
fn ctrl_z_uses_document_history() {
    let (td, mut harness) = fixture();
    let original = disk(&td);
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    assert_ne!(active_text(&harness), original);

    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    assert_eq!(active_text(&harness), original);
    assert!(has_tab(&harness, "develop.nss"));

    // Only `Document::undo` leaves a redo step; an egui-internal undo would
    // have reached the document as a new edit, which clears redo.
    let path = develop(&td);
    let doc = harness
        .state_mut()
        .workspace_mut()
        .unwrap()
        .doc_mut(&path)
        .unwrap();
    assert!(doc.redo());
    assert_ne!(doc.text(), original);
}

#[test]
fn ctrl_y_redoes() {
    let (td, mut harness) = fixture();
    let original = disk(&td);
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    let edited = active_text(&harness);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    assert_eq!(active_text(&harness), original);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    harness.run();
    assert_eq!(active_text(&harness), edited);
}

#[test]
fn close_with_dirty_asks() {
    let (td, mut harness) = fixture();
    let original = disk(&td);
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");

    request_close(&mut harness);
    assert!(sent_commands(&harness).contains(&ViewportCommand::CancelClose));
    harness.run();
    harness.get_by_label("Save all");
    harness.get_by_label("Discard");
    harness.get_by_label("Cancel").click();
    harness.step();
    assert!(!sent_commands(&harness).contains(&ViewportCommand::Close));
    harness.run();
    assert!(harness.query_by_label("Discard").is_none());
    assert!(has_tab(&harness, "develop.nss ●"));
    assert_eq!(disk(&td), original);
}

#[test]
fn close_discard_closes_without_saving() {
    let (td, mut harness) = fixture();
    let original = disk(&td);
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    request_close(&mut harness);
    harness.run();
    harness.get_by_label("Discard").click();
    harness.step();
    assert!(sent_commands(&harness).contains(&ViewportCommand::Close));
    // The close that follows is let through.
    request_close(&mut harness);
    assert!(!sent_commands(&harness).contains(&ViewportCommand::CancelClose));
    assert_eq!(disk(&td), original);
}

#[test]
fn close_save_all_saves_and_closes() {
    let (td, mut harness) = fixture();
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    let edited = active_text(&harness);
    request_close(&mut harness);
    harness.run();
    harness.get_by_label("Save all").click();
    harness.step();
    assert!(sent_commands(&harness).contains(&ViewportCommand::Close));
    assert_eq!(disk(&td), edited);
}

#[test]
fn close_when_clean_is_not_cancelled() {
    let (_td, mut harness) = fixture();
    request_close(&mut harness);
    assert!(!sent_commands(&harness).contains(&ViewportCommand::CancelClose));
}

#[test]
fn unknown_folder_shows_error() {
    let (_td, mut harness) = fixture();
    let empty = tempfile::tempdir().unwrap();
    let err = harness.state_mut().open_project(empty.path()).unwrap_err();
    harness.run();
    harness
        .get_by_label("Status bar")
        .get_by_label_contains(&err.to_string());
}

/// A second project to switch to.
fn other_project() -> tempfile::TempDir {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), "item(title='other')\n").unwrap();
    td
}

fn root(harness: &H) -> PathBuf {
    harness.state().workspace().unwrap().root().to_path_buf()
}

#[test]
fn open_project_while_dirty_asks_and_cancel_stays() {
    let (td, mut harness) = fixture();
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    let other = other_project();
    harness.state_mut().open_project(other.path()).unwrap();
    harness.run();
    harness.get_by_label("Save all");
    harness.get_by_label("Discard");
    harness.get_by_label("Cancel").click();
    harness.run();
    assert!(harness.query_by_label("Discard").is_none());
    assert_eq!(root(&harness), td.path());
    assert!(has_tab(&harness, "develop.nss ●"));
}

#[test]
fn open_project_while_dirty_discard_opens() {
    let (td, mut harness) = fixture();
    let original = disk(&td);
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    let other = other_project();
    harness.state_mut().open_project(other.path()).unwrap();
    harness.run();
    harness.get_by_label("Discard").click();
    harness.run();
    assert_eq!(root(&harness), other.path());
    assert!(harness.query_by_label("Discard").is_none());
    assert_eq!(disk(&td), original);
}

#[test]
fn open_project_while_dirty_save_all_saves_then_opens() {
    let (td, mut harness) = fixture();
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    let edited = active_text(&harness);
    let other = other_project();
    harness.state_mut().open_project(other.path()).unwrap();
    harness.run();
    harness.get_by_label("Save all").click();
    harness.run();
    assert_eq!(disk(&td), edited);
    assert_eq!(root(&harness), other.path());
}

#[test]
fn open_project_save_all_failure_stays_and_reports() {
    let (td, mut harness) = fixture();
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    // An unresolved external change makes the save refuse (R12).
    change_on_disk(&mut harness, &develop(&td), "changed elsewhere\n");
    let other = other_project();
    harness.state_mut().open_project(other.path()).unwrap();
    harness.run();
    harness.get_by_label("Save all").click();
    harness.run();
    assert_eq!(root(&harness), td.path());
    assert!(harness.query_by_label("Discard").is_none());
    let status = status_text(&harness);
    assert!(status.contains("unresolved external change"), "{status}");
}

#[test]
fn successful_save_clears_save_error() {
    let (td, mut harness) = fixture();
    open_develop(&mut harness);
    type_in_editor(&mut harness, "x");
    let mine = active_text(&harness);
    change_on_disk(&mut harness, &develop(&td), "changed elsewhere\n");
    // Ctrl+S is ignored behind the conflict prompt; Save all from the
    // unsaved-changes prompt is refused (R12) and reports it.
    let other = other_project();
    harness.state_mut().open_project(other.path()).unwrap();
    harness.run();
    harness.get_by_label("Save all").click();
    harness.run();
    let status = status_text(&harness);
    assert!(status.contains("Could not save"), "{status}");

    harness.get_by_label("Keep mine").click();
    harness.run();
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
    let status = status_text(&harness);
    assert!(!status.contains("Could not save"), "{status}");
    // In the encoding the other program gave it (no BOM).
    assert_eq!(std::fs::read_to_string(develop(&td)).unwrap(), mine);
}

/// No `"\n"` without a `"\r"` before it, and no `"\r"` without a `"\n"` after it.
fn all_crlf(text: &str) -> bool {
    let b = text.as_bytes();
    b.iter().enumerate().all(|(i, &c)| match c {
        b'\n' => i > 0 && b[i - 1] == b'\r',
        b'\r' => b.get(i + 1) == Some(&b'\n'),
        _ => true,
    })
}

#[test]
fn enter_and_backspace_keep_crlf_line_endings() {
    let (td, mut harness) = project(&[("shell.nss", b"a\r\nb\r\n")]);
    open_in_tree(&mut harness, "shell.nss");
    harness.state_mut().set_cursor_byte(1);
    harness.run();

    harness.key_press(Key::Enter);
    harness.run();
    assert_eq!(active_text(&harness), "a\r\n\r\nb\r\n");
    assert_eq!(
        harness.state().cursor_byte(),
        Some(3),
        "after the inserted CRLF"
    );

    harness.key_press(Key::Backspace);
    harness.run();
    assert_eq!(active_text(&harness), "a\r\nb\r\n");
    assert_eq!(harness.state().cursor_byte(), Some(1));

    // Backspace at the start of "b" joins the lines.
    harness.state_mut().set_cursor_byte(3);
    harness.run();
    harness.key_press(Key::Backspace);
    harness.run();
    assert_eq!(active_text(&harness), "ab\r\n");
    assert_eq!(harness.state().cursor_byte(), Some(1), "at the join point");

    harness.key_press(Key::Enter);
    harness.run();
    let text = active_text(&harness);
    assert_eq!(text, "a\r\nb\r\n");
    assert!(all_crlf(&text), "{text:?}");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
    let saved = std::fs::read_to_string(td.path().join("shell.nss")).unwrap();
    assert_eq!(saved, "a\r\nb\r\n");
    assert!(all_crlf(&saved), "{saved:?}");
}

#[test]
fn enter_in_lf_file_stays_lf() {
    let (_td, mut harness) = project(&[("shell.nss", b"a\nb\n")]);
    open_in_tree(&mut harness, "shell.nss");
    harness.state_mut().set_cursor_byte(1);
    harness.run();
    harness.key_press(Key::Enter);
    harness.run();
    assert_eq!(active_text(&harness), "a\n\nb\n");
}

/// A CRLF file `text` open, with the cursor at `byte`.
fn crlf_at(text: &'static [u8], byte: usize) -> (tempfile::TempDir, H) {
    let (td, mut harness) = project(&[("shell.nss", text)]);
    open_in_tree(&mut harness, "shell.nss");
    harness.state_mut().set_cursor_byte(byte);
    harness.run();
    (td, harness)
}

fn type_char(harness: &mut H, s: &str) {
    harness.event(egui::Event::Text(s.into()));
    harness.run();
}

#[test]
fn typing_after_end_stays_on_the_line() {
    let (_td, mut harness) = crlf_at(b"a\r\nb\r\n", 0);
    // End puts egui's cursor between the invisible "\r" and the "\n".
    harness.key_press(Key::End);
    harness.run();
    type_char(&mut harness, "x");
    assert_eq!(active_text(&harness), "ax\r\nb\r\n");
}

#[test]
fn backspace_after_end_deletes_the_last_visible_char() {
    let (_td, mut harness) = crlf_at(b"ab\r\nc\r\n", 0);
    harness.key_press(Key::End);
    harness.run();
    harness.key_press(Key::Backspace);
    harness.run();
    assert_eq!(active_text(&harness), "a\r\nc\r\n");
}

#[test]
fn enter_over_selection_to_line_end_loses_no_line() {
    let (_td, mut harness) = crlf_at(b"ab\r\ncd\r\n", 1);
    // Selects "b" up to the line end (egui's selection ends after the "\r").
    harness.key_press_modifiers(Modifiers::SHIFT, Key::End);
    harness.run();
    harness.key_press(Key::Enter);
    harness.run();
    assert_eq!(active_text(&harness), "a\r\n\r\ncd\r\n");
}

#[test]
fn right_arrow_crosses_a_crlf_line_end() {
    let (_td, mut harness) = crlf_at(b"a\r\nb\r\n", 0);
    harness.key_press(Key::End);
    harness.run();
    harness.key_press(Key::ArrowRight);
    harness.run();
    type_char(&mut harness, "y");
    assert_eq!(active_text(&harness), "a\r\nyb\r\n");
}
