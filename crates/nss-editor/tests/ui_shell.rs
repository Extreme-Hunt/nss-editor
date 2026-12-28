mod common;

use std::path::{Path, PathBuf};

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers, ViewportCommand, ViewportEvent};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Tab};
use nss_editor::install::history::{self, LinkSet};
use nss_editor::install::{FoundBy, Install};
use nss_editor::workspace::FsChange;

#[test]
fn a_file_in_the_list_opens_its_tab() {
    let (td, mut harness) = fixture();
    assert!(!has_tab(&harness, "develop.nss"));
    open_develop(&mut harness);
    let active = harness.state().active().unwrap().to_path_buf();
    assert!(active.ends_with("develop.nss"), "{active:?}");
    assert_eq!(active, develop(&td));
    assert!(has_tab(&harness, "develop.nss"));
}

#[test]
fn the_text_lists_every_project_file() {
    let (td, harness) = fixture();
    let ws = harness.state().workspace().unwrap();
    let files: Vec<PathBuf> = ws.files().map(Path::to_path_buf).collect();
    assert_eq!(files.len(), 12);
    for f in &files {
        let path = f.strip_prefix(ws.root()).unwrap();
        file_row(&harness, &path.to_str().unwrap().replace('\\', "/"));
    }
    // The themes are only imported from comments.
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
    harness.get_by_label("Discard changes");
    harness.get_by_label("Cancel").click();
    harness.step();
    assert!(!sent_commands(&harness).contains(&ViewportCommand::Close));
    harness.run();
    assert!(harness.query_by_label("Discard changes").is_none());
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
    harness.get_by_label("Discard changes").click();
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

/// eframe runs no more than `App::logic` for a minimised window: closed from the taskbar, it must
/// ask all the same, and be seen to ask.
#[test]
fn closing_the_minimised_window_asks_once() {
    let (_td, mut h) = fixture();
    open_develop(&mut h);
    type_in_editor(&mut h, "x");
    close_minimised(&mut h);
    h.run();
    h.get_by_label("Save before closing?");
    h.get_by_label("Cancel").click();
    h.run();
    h.run();
    assert!(h.query_by_label("Save before closing?").is_none());
    // Without changes it closes.
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run();
    let sent = tick_minimised(&mut h, vec![ViewportEvent::Close]);
    assert!(!sent.contains(&ViewportCommand::CancelClose), "{sent:?}");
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
    harness.get_by_label("Discard changes");
    harness.get_by_label("Cancel").click();
    harness.run();
    assert!(harness.query_by_label("Discard changes").is_none());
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
    harness.get_by_label("Discard changes").click();
    harness.run();
    assert_eq!(root(&harness), other.path());
    assert!(harness.query_by_label("Discard changes").is_none());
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
    assert!(harness.query_by_label("Discard changes").is_none());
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

/// Whether the ring that marks the keyboard focus is drawn around `rect`.
fn has_focus_ring(harness: &H, rect: egui::Rect) -> bool {
    let color = harness.ctx.global_style().visuals.selection.stroke.color;
    harness.output().shapes.iter().any(|s| {
        matches!(&s.shape, egui::Shape::Rect(r)
            if r.rect == rect && r.stroke.width >= 2.0 && r.stroke.color == color)
    })
}

#[test]
fn widgets_that_draw_themselves_show_the_focus() {
    let (_td, mut harness) = project(&[(
        "shell.nss",
        b"theme { background { gradient.stop = [[0, #ff0000], [1, #0000ff]] } }\n@pic = icon.copy\nmenu(title='m') { item(title='a') }\n",
    )]);
    let check = |harness: &mut H, part: &str, label: &str| {
        let rect = |h: &H| h.get_by_label(part).get_by_label(label).rect();
        assert!(!has_focus_ring(harness, rect(harness)), "{label}");
        harness.get_by_label(part).get_by_label(label).focus();
        harness.run();
        assert!(has_focus_ring(harness, rect(harness)), "{label}");
    };
    open_tab(&mut harness, Tab::Preview);
    check(&mut harness, "Menu preview", "m");
    open_tab(&mut harness, Tab::Menu);
    check(&mut harness, "Columns", "m");
    open_kind(&mut harness, "Images");
    let rect = |h: &H| list_row(h, "@pic").rect();
    assert!(!has_focus_ring(&harness, rect(&harness)));
    list_row(&harness, "@pic").focus();
    harness.run();
    assert!(has_focus_ring(&harness, rect(&harness)));
}

#[test]
fn rows_and_tabs_tell_their_state_and_name() {
    let (_td, mut harness) = project(&[(
        "shell.nss",
        b"menu(title='m') { item(title='a') }\nitem(title='b')\n",
    )]);
    let row = |h: &H, name: &str| {
        let node = h.get_by_label("Menu preview").get_by_label(name);
        let node = node.accesskit_node();
        (node.toggled(), node.data().is_expanded())
    };
    use egui::accesskit::Toggled::{False, True};
    open_tab(&mut harness, Tab::Preview);
    assert_eq!(row(&harness, "m"), (Some(False), Some(false)));
    assert_eq!(row(&harness, "b"), (Some(False), None));
    region(&mut harness, "Menu preview")
        .get_by_label("m")
        .click();
    harness.run();
    assert_eq!(row(&harness, "m"), (Some(True), Some(true)));
    // The row in the columns, where the menu is not open yet.
    let row = |h: &mut H| {
        let row = menu_row(h, "m").accesskit_node();
        (row.is_selected(), row.data().is_expanded())
    };
    menu_row(&mut harness, "b").click();
    harness.run();
    assert_eq!(row(&mut harness), (Some(false), Some(false)));
    menu_row(&mut harness, "m").click();
    harness.run();
    assert_eq!(row(&mut harness), (Some(true), Some(true)));
    open_tab(&mut harness, Tab::Text);
    // Each tab's close button says which file, and is as high as the tab.
    let tabs = harness.get_by_label("Tabs");
    let close = tabs.get_by_label("Close shell.nss").rect();
    let tab = tabs.get_by_label("shell.nss").rect();
    assert!(close.height() >= tab.height(), "{close:?} {tab:?}");
    harness.get_by_label("Close shell.nss").click();
    harness.run();
    assert!(!has_tab(&harness, "shell.nss"));
}

/// A project in a folder with a long path, with `names` changed and read-only.
fn unsavable(names: &[&str]) -> (tempfile::TempDir, H) {
    let td = tempfile::tempdir().unwrap();
    let root = td
        .path()
        .join("a-really-long-folder-name-for-the-context-menu-configuration")
        .join("another-long-level-of-nesting-in-the-dotfiles-repository");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("shell.nss"), "item(title='a')\n").unwrap();
    for name in names {
        let import = format!("import '{name}'\n");
        let mut text = std::fs::read_to_string(root.join("shell.nss")).unwrap();
        text.push_str(&import);
        std::fs::write(root.join("shell.nss"), text).unwrap();
        std::fs::write(root.join(name), "item(title='x')\n").unwrap();
    }
    let mut harness = harness(&root);
    for name in names {
        open_in_tree(&mut harness, name);
        // An edit formatting keeps: a file it leaves unchanged has nothing to save.
        type_in_editor(&mut harness, "//");
        read_only(&root.join(name), true);
    }
    (td, harness)
}

fn read_only(path: &Path, on: bool) {
    let mut p = std::fs::metadata(path).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    p.set_readonly(on);
    std::fs::set_permissions(path, p).unwrap();
}

/// The label in the status bar that contains `text`, fully inside the window and not shortened.
fn assert_readable(harness: &H, text: &str) {
    let bar = harness.get_by_label("Status bar");
    let label = bar.get_by_label_contains(text);
    let window = harness.ctx.content_rect();
    assert!(window.contains_rect(label.rect()), "{:?}", label.rect());
    // Wrapped, not cut off: its text drawn on one line would need its area.
    let one_line = 7.0 * text.len() as f32;
    let area = label.rect().width() * label.rect().height();
    assert!(area >= one_line * 10.0, "{:?}", label.rect());
}

#[test]
fn a_failed_save_is_always_readable() {
    let (_td, mut harness) = unsavable(&["one.nss"]);
    let root = root(&harness);
    for width in [1280.0, 760.0] {
        harness.set_size(egui::vec2(width, 560.0));
        // A long note does not push it out.
        harness.key_press_modifiers(Modifiers::SHIFT.plus(Modifiers::ALT), Key::F);
        harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
        harness.run();
        assert_readable(&harness, "Could not save one.nss: ");
    }
    read_only(&root.join("one.nss"), false);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
    assert!(!status_text(&harness).contains("Could not save"));
}

#[test]
fn saving_one_file_keeps_the_error_of_another() {
    let (_td, mut harness) = unsavable(&["one.nss", "two.nss"]);
    let root = root(&harness);
    harness.key_press_modifiers(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
    harness.run();
    let status = status_text(&harness);
    assert!(
        status.contains("one.nss") && status.contains("two.nss"),
        "{status}"
    );
    read_only(&root.join("two.nss"), false);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
    let status = status_text(&harness);
    assert!(
        status.contains("one.nss") && !status.contains("two.nss"),
        "{status}"
    );
    // Undoing the edit leaves nothing to save.
    open_in_tree(&mut harness, "one.nss ●");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    let status = status_text(&harness);
    assert!(!status.contains("Could not save"), "{status}");
    read_only(&root.join("one.nss"), false);
}

#[test]
fn messages_clear_when_something_succeeds() {
    let (td, mut harness) = project(&[("shell.nss", b"item(title='a')\nitem(title='b')\n")]);
    let missing = td.path().join("missing");
    let fail = |h: &mut H| {
        let _ = h.state_mut().open_project(&missing);
        h.run();
        if h.query_by_label("Discard changes").is_some() {
            h.get_by_label("Discard changes").click();
            h.run();
        }
        assert!(status_text(h).contains("Could not open"));
    };
    let gone = |h: &H, after: &str| {
        let status = status_text(h);
        assert!(!status.contains("Could not open"), "{after}: {status}");
    };
    // A form or outline edit.
    fail(&mut harness);
    region(&mut harness, "Columns").get_by_label("a").click();
    harness.run();
    harness.key_press(Key::Delete);
    harness.run();
    gone(&harness, "an edit");
    fail(&mut harness);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    gone(&harness, "undo");
    type_in_editor(&mut harness, " ");
    fail(&mut harness);
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
    gone(&harness, "a save");
    fail(&mut harness);
    harness.get_by_label("Dismiss the error").click();
    harness.run();
    gone(&harness, "dismissing it");
}

#[test]
fn unsaved_prompt_names_the_files_and_stays_when_saving_fails() {
    let (_td, mut harness) = unsavable(&["one.nss", "two.nss"]);
    let root = root(&harness);
    read_only(&root.join("two.nss"), false);
    let named = |h: &H, name: &str| h.query_all_by_label(name).count();
    let before = [named(&harness, "one.nss"), named(&harness, "two.nss")];
    request_close(&mut harness);
    harness.run();
    assert_eq!(named(&harness, "one.nss"), before[0] + 1);
    assert_eq!(named(&harness, "two.nss"), before[1] + 1);
    // Enter saves: the safe button has the focus.
    harness.key_press(Key::Enter);
    harness.step();
    assert!(!sent_commands(&harness).contains(&ViewportCommand::Close));
    harness.run();
    harness.get_by_label("Discard changes");
    // The error is in the prompt (and in the status bar); only what failed is still listed.
    let errors = harness.query_all_by_label_contains("Could not save one.nss");
    assert_eq!(errors.count(), 2);
    harness.get_by_label("1 file has unsaved changes:");
    read_only(&root.join("one.nss"), false);
    harness.get_by_label("Save all").click();
    harness.step();
    assert!(sent_commands(&harness).contains(&ViewportCommand::Close));
}

// The dialogs --------------------------------------------------------------------------------

/// A window with one dialog open, and what it is about.
struct Asked {
    heading: String,
    /// Its buttons, in their order.
    buttons: Vec<&'static str>,
    /// The one Enter presses.
    default: &'static str,
    h: H,
    _td: tempfile::TempDir,
}

/// Each of the app's dialogs, with much to say.
fn every_dialog() -> Vec<Asked> {
    let start = || {
        let td = tempfile::tempdir().unwrap();
        let root = td.path().join("a-project-with-quite-a-long-name");
        let (inst, data) = (td.path().join("inst"), td.path().join("data"));
        for dir in [&root, &inst] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(inst.join("shell.dll"), "dll").unwrap();
        for i in 0..30 {
            std::fs::write(root.join(format!("file{i}.nss")), "// x\n").unwrap();
        }
        std::fs::write(root.join("shell.nss"), "item(title='a')\n").unwrap();
        (td, root, inst, data)
    };
    let open = |root: &Path, inst: &Path, data: &Path| {
        let install = Install {
            dir: inst.to_path_buf(),
            found_by: FoundBy::Registry,
            config_override: None,
        };
        let found = install.clone();
        let app = App::new(Some(root.to_path_buf()), None)
            .with_helper_detector(move || Some(found.clone()))
            .with_install(Some(install))
            .with_data_dir(data.to_path_buf());
        harness_for(app)
    };
    let edit_all = |h: &mut H| {
        let ws = h.state_mut().workspace_mut().unwrap();
        let files: Vec<PathBuf> = ws.files().map(Path::to_path_buf).collect();
        for file in files {
            insert_at_start(h, &file, "// edited\n");
        }
        h.run();
    };
    let mut out = Vec::new();
    let mut add = |heading: &str, buttons: &[&'static str], default, h, td| {
        out.push(Asked {
            heading: heading.into(),
            buttons: buttons.to_vec(),
            default,
            h,
            _td: td,
        });
    };

    let (td, root, inst, data) = start();
    let mut h = open(&root, &inst, &data);
    edit_all(&mut h);
    request_close(&mut h);
    h.run();
    let buttons = ["Save all", "Cancel", "Discard changes"];
    add("Unsaved changes", &buttons, "Save all", h, td);

    let (td, root, inst, data) = start();
    let mut h = open(&root, &inst, &data);
    edit_all(&mut h);
    let file = root.join("shell.nss");
    change_on_disk(&mut h, &file, &"// other\n".repeat(60));
    h.get_by_label("View diff").click();
    h.run();
    let buttons = ["Keep mine", "Reload", "View diff"];
    add("shell.nss changed on disk", &buttons, "View diff", h, td);

    let (td, root, inst, data) = start();
    let mut h = open(&root, &inst, &data);
    edit_all(&mut h);
    let file = root.join("file1.nss");
    std::fs::remove_file(&file).unwrap();
    let ws = h.state_mut().workspace_mut().unwrap();
    ws.handle_fs_change(FsChange::Removed(file));
    h.run();
    let buttons = ["Keep mine", "Reload"];
    add("file1.nss was deleted", &buttons, "Keep mine", h, td);

    let (td, root, inst, data) = start();
    let mut ws = nss_editor::workspace::Workspace::open(&root).unwrap();
    let now = std::time::Instant::now();
    let files: Vec<PathBuf> = ws.files().map(Path::to_path_buf).collect();
    for file in files {
        let doc = ws.doc_mut(&file).unwrap();
        doc.set_text(
            "// mine\n".into(),
            nss_editor::document::EditKind::Other,
            now,
        );
    }
    let mut kept = nss_editor::recovery::Recovery::new(&data);
    kept.write(Some(&ws), now).unwrap();
    drop(kept);
    let h = open(&root, &inst, &data);
    let buttons = ["Restore", "Not now", "Discard"];
    add("Restore unsaved changes?", &buttons, "Restore", h, td);

    for (item, heading, buttons, default) in [
        (
            "Reload Shell…",
            "Reload Shell",
            vec![
                "I'll Ctrl+right-click myself",
                "Restart Explorer",
                "Check shell.log",
            ],
            "I'll Ctrl+right-click myself",
        ),
        (
            "Install folder…",
            "Install folder",
            vec!["Choose folder…", "Reset", "Close"],
            "Close",
        ),
        (
            "Switch back…",
            "Switch back",
            vec!["Restore", "Close"],
            "Close",
        ),
    ] {
        let (td, root, inst, data) = start();
        for i in 0..20 {
            let set = LinkSet {
                time: format!("20261209-1430{i:02}"),
                install_dir: inst.clone(),
                links: [(format!("name{i}.nss"), None)].into(),
                real: None,
            };
            history::record(&data, set).unwrap();
        }
        let mut h = open(&root, &inst, &data);
        open_more(&mut h, &["Shell", item]);
        add(heading, &buttons, default, h, td);
    }
    out
}

/// The other screens are in `ui_keyboard.rs`.
#[test]
fn every_widget_of_the_dialogs_has_a_name() {
    for a in every_dialog() {
        let unnamed = unnamed_widgets(&a.h);
        assert!(unnamed.is_empty(), "{}: {unnamed:#?}", a.heading);
    }
}

#[test]
fn the_dialogs_fit_640x400() {
    for mut a in every_dialog() {
        let what = a.heading.clone();
        for size in [egui::vec2(640.0, 400.0), egui::vec2(507.0, 373.0)] {
            a.h.set_size(size);
            a.h.run();
            let window = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            let dialog = a.h.get_by_role(Role::Dialog);
            assert_eq!(dialog.accesskit_node().label().as_deref(), Some(&*what));
            assert!(window.contains_rect(dialog.rect()), "{what}: {size:?}");
            let place = |name: &str| dialog.get_by_role_and_label(Role::Button, name).rect();
            let mut before: Option<egui::Rect> = None;
            for name in &a.buttons {
                let at = place(name);
                assert!(dialog.rect().contains_rect(at), "{what}: {name} {at:?}");
                assert!(before.is_none_or(|b| b.min.x < at.min.x || b.max.y < at.max.y));
                before = Some(at);
            }
        }
        // Nothing but the dialog's own buttons can get at anything.
        let dialog = a.h.get_by_role(Role::Dialog);
        let button = dialog.get_by_role_and_label(Role::Button, a.default);
        assert!(button.accesskit_node().is_focused(), "{what}");
    }
}

/// Esc changes nothing; a conflict stays until it is settled.
#[test]
fn escape_is_the_harmless_choice() {
    for mut a in every_dialog() {
        let dirty = |h: &H| h.state().workspace().unwrap().dirty_files().len();
        let before = dirty(&a.h);
        a.h.key_press(Key::Escape);
        a.h.run();
        let open = a.h.query_by_role(Role::Dialog).is_some();
        let is_conflict = a.buttons.contains(&"Keep mine");
        assert_eq!(open, is_conflict, "{}", a.heading);
        assert_eq!(dirty(&a.h), before, "{}", a.heading);
        assert!(!sent_commands(&a.h).contains(&ViewportCommand::Close));
    }
}

/// The card, and what is behind it, in both looks.
#[test]
fn a_dialog_is_a_card_on_a_veil() {
    for look in [
        nss_editor::config::Look::Light,
        nss_editor::config::Look::Dark,
    ] {
        let (_td, mut h) = fixture();
        h.state_mut().set_look(look);
        open_develop(&mut h);
        type_in_editor(&mut h, "x");
        request_close(&mut h);
        h.run();
        let v = h.ctx.global_style().visuals.clone();
        let window = h.ctx.content_rect();
        let dialog = h.get_by_role(Role::Dialog).rect();
        let rects: Vec<_> = h
            .output()
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) => Some(r.clone()),
                _ => None,
            })
            .collect();
        let veil = rects.iter().rposition(|r| r.rect == window).unwrap();
        assert!(!rects[veil].fill.is_opaque() && rects[veil].fill.a() > 100);
        let card = &rects[veil + 1];
        assert!(card.rect.contains_rect(dialog));
        // The colour of the details.
        assert_eq!(card.fill, v.faint_bg_color);
        assert_eq!(card.stroke.color, v.window_stroke.color);
    }
}
