//! Duplicate, copy, cut, paste and move of the selected entry: the keys, the menus, and when a
//! key belongs to a text field instead.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Event, Key, Modifiers, OutputCommand, ViewportCommand};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::Tab;

const SRC: &str = "// Größe\r\nitem(title='a')  // ä\r\n\r\nseparator\r\nmenu(title='m') {\r\n\titem(title='b')\r\n}\r\nmenu(title='e') {}\r\n";

fn shell(td: &tempfile::TempDir) -> PathBuf {
    td.path().join("shell.nss")
}

fn open(src: &str) -> (tempfile::TempDir, H, PathBuf) {
    let (td, harness) = project(&[("shell.nss", src.as_bytes())]);
    let f = shell(&td);
    (td, harness, f)
}

fn text(harness: &H, file: &Path) -> String {
    let ws = harness.state().workspace().unwrap();
    ws.doc(file).unwrap().text().to_string()
}

fn click_row(harness: &mut H, label: &str) {
    menu_row(harness, label).click();
    harness.run();
}

fn selected(harness: &mut H) -> String {
    let (_, entry) = harness.state_mut().current_entry().expect("a selection");
    entry.syntax().text().to_string()
}

fn press(harness: &mut H, modifiers: Modifiers, key: Key) {
    harness.key_press_modifiers(modifiers, key);
    harness.run();
}

fn undo(harness: &mut H) {
    press(harness, Modifiers::COMMAND, Key::Z);
}

/// Sends `event` as the window does for Ctrl+C, X and V; what was put on the clipboard.
fn clipboard(harness: &mut H, event: Event) -> Option<String> {
    harness.event(event);
    harness.step();
    let commands = &harness.output().platform_output.commands;
    let copied = commands.iter().find_map(|c| match c {
        OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    });
    harness.run();
    copied
}

fn focus_code(harness: &mut H) {
    open_tab(harness, Tab::Text);
    harness.get_by_role(Role::MultilineTextInput).focus();
    harness.run();
}

#[test]
fn ctrl_d_duplicates_in_one_undo_step() {
    let (_td, mut harness, f) = open(SRC);
    click_row(&mut harness, "a");
    press(&mut harness, Modifiers::COMMAND, Key::D);
    let copied = "// Größe\r\nitem(title='a')  // ä\r\n";
    let new = SRC.replacen(copied, &copied.repeat(2), 1);
    assert_eq!(text(&harness, &f), new);
    // The copy is selected, not the first one.
    let at = usize::from(harness.state().selection().unwrap().range.start());
    assert_eq!(at, new.rfind("item(title='a')").unwrap());
    assert_eq!(harness.state().caret_byte(), Some(at));
    undo(&mut harness);
    assert_eq!(text(&harness, &f), SRC);
}

#[test]
fn copy_and_paste() {
    let (_td, mut harness, f) = open(SRC);
    click_row(&mut harness, "a");
    let clip = clipboard(&mut harness, Event::Copy).unwrap();
    assert_eq!(clip, "// Größe\r\nitem(title='a')  // ä");
    assert_eq!(text(&harness, &f), SRC);
    assert!(status_text(&harness).contains("Copied the item"));
    // Into an empty menu; the window turns the line ends into plain ones.
    let clip = clip.replace("\r\n", "\n");
    click_row(&mut harness, "e, not shown here");
    clipboard(&mut harness, Event::Paste(clip));
    let want = SRC.replace(
        "menu(title='e') {}",
        "menu(title='e') {\r\n\t// Größe\r\n\titem(title='a')  // ä\r\n}",
    );
    assert_eq!(text(&harness, &f), want);
    assert_eq!(selected(&mut harness), "item(title='a')");
    undo(&mut harness);
    assert_eq!(text(&harness, &f), SRC);
}

#[test]
fn cut_selects_the_next_entry_and_pastes_back() {
    let (_td, mut harness, f) = open(SRC);
    click_row(&mut harness, "a");
    let clip = clipboard(&mut harness, Event::Cut).unwrap();
    let rest = SRC.replacen("// Größe\r\nitem(title='a')  // ä\r\n", "", 1);
    assert_eq!(text(&harness, &f), rest);
    assert_eq!(selected(&mut harness), "separator");
    clipboard(&mut harness, Event::Paste(clip));
    assert_eq!(selected(&mut harness), "item(title='a')");
    undo(&mut harness);
    assert_eq!(text(&harness, &f), rest);
    undo(&mut harness);
    assert_eq!(text(&harness, &f), SRC);
}

#[test]
fn paste_of_other_text_is_refused_with_a_reason() {
    let (_td, mut harness, f) = open(SRC);
    let b = u32::try_from(SRC.find("item(title='b'").unwrap()).unwrap();
    harness.state_mut().select_after_edit(&f, b.into());
    harness.run();
    for (clip, why) in [
        ("just words", "does not hold whole entries"),
        ("item(title='x'", "does not hold whole entries"),
        ("@img = \\uE115", "an image cannot go in a menu"),
    ] {
        clipboard(&mut harness, Event::Paste(clip.into()));
        assert_eq!(text(&harness, &f), SRC, "{clip}");
        let status = status_text(&harness);
        assert!(status.contains(why), "{status}");
        assert_eq!(selected(&mut harness), "item(title='b')");
    }
    assert!(
        !harness
            .state()
            .workspace()
            .unwrap()
            .doc(&f)
            .unwrap()
            .can_undo()
    );
}

#[test]
fn paste_without_a_selection_goes_to_the_end() {
    let (_td, mut harness, f) = open("separator\n");
    clipboard(
        &mut harness,
        Event::Paste("item(title='x')\nitem(title='y')".into()),
    );
    assert_eq!(
        text(&harness, &f),
        "separator\nitem(title='x')\nitem(title='y')\n"
    );
    assert_eq!(selected(&mut harness), "item(title='y')");
}

#[test]
fn alt_arrows_move_and_stop_at_the_ends() {
    let (_td, mut harness, f) = open(SRC);
    click_row(&mut harness, "a");
    press(&mut harness, Modifiers::ALT, Key::ArrowUp);
    assert_eq!(text(&harness, &f), SRC);
    assert!(status_text(&harness).contains("It is already the first entry here"));
    press(&mut harness, Modifiers::ALT, Key::ArrowDown);
    let moved = SRC.replacen(
        "// Größe\r\nitem(title='a')  // ä\r\n\r\nseparator\r\n",
        "separator\r\n\r\n// Größe\r\nitem(title='a')  // ä\r\n",
        1,
    );
    assert_eq!(text(&harness, &f), moved);
    assert_eq!(selected(&mut harness), "item(title='a')");
    settle(&mut harness);
    let row = menu_row(&mut harness, "a").accesskit_node().is_selected();
    assert_eq!(row, Some(true));
    undo(&mut harness);
    assert_eq!(text(&harness, &f), SRC);
    settle(&mut harness);
    click_row(&mut harness, "e, not shown here");
    press(&mut harness, Modifiers::ALT, Key::ArrowDown);
    assert!(status_text(&harness).contains("It is already the last entry here"));
}

#[test]
fn in_the_code_editor_the_clipboard_is_for_text() {
    let (_td, mut harness, f) = open(SRC);
    click_row(&mut harness, "a");
    focus_code(&mut harness);
    // Four characters selected at the caret (the entry's start).
    for _ in 0..4 {
        press(&mut harness, Modifiers::SHIFT, Key::ArrowRight);
    }
    assert_eq!(
        clipboard(&mut harness, Event::Copy).as_deref(),
        Some("item")
    );
    assert_eq!(text(&harness, &f), SRC);
    clipboard(&mut harness, Event::Paste("sep".into()));
    assert_eq!(text(&harness, &f), SRC.replacen("item", "sep", 1));
}

#[test]
fn in_the_code_editor_ctrl_d_and_alt_arrows_act_on_the_caret_s_entry() {
    let (_td, mut harness, f) = open("item(title='a')\nitem(title='b')\nseparator\n");
    click_row(&mut harness, "a");
    focus_code(&mut harness);
    // Typed and moved on at once: no refresh yet, and the caret is in `b`.
    harness.key_press(Key::ArrowDown);
    harness.step();
    harness.key_press_modifiers(Modifiers::ALT, Key::ArrowDown);
    harness.step();
    harness.run();
    assert_eq!(
        text(&harness, &f),
        "item(title='a')\nseparator\nitem(title='b')\n"
    );
    // The caret stays with it, and the keyboard focus with the text.
    let at = text(&harness, &f).find("item(title='b')");
    assert_eq!(harness.state().cursor_byte(), at);
    press(&mut harness, Modifiers::COMMAND, Key::D);
    assert_eq!(
        text(&harness, &f),
        "item(title='a')\nseparator\nitem(title='b')\nitem(title='b')\n"
    );
    undo(&mut harness);
    undo(&mut harness);
    assert_eq!(
        text(&harness, &f),
        "item(title='a')\nitem(title='b')\nseparator\n"
    );
}

#[test]
fn a_caret_moved_right_after_typing_says_which_entry() {
    let (_td, mut harness, f) = open("item(title='a')\nitem(title='b')\n");
    click_row(&mut harness, "a");
    focus_code(&mut harness);
    hold_refresh(&mut harness);
    harness
        .get_by_role(Role::MultilineTextInput)
        .type_text("$x = 1\n");
    harness.step();
    harness.key_press(Key::ArrowDown);
    harness.step();
    assert!(harness.state().workspace().unwrap().refresh_pending());
    harness.key_press_modifiers(Modifiers::COMMAND, Key::D);
    harness.step();
    harness.step();
    assert_eq!(
        text(&harness, &f),
        "$x = 1\nitem(title='a')\nitem(title='b')\nitem(title='b')\n"
    );
}

#[test]
fn in_a_form_field_every_key_is_the_field_s() {
    let (_td, mut harness, f) = open(SRC);
    click_row(&mut harness, "a");
    let field = harness
        .get_by_label("Details panel")
        .get_by_label("title")
        .get_by_label("title value");
    field.focus();
    harness.run();
    press(&mut harness, Modifiers::COMMAND, Key::D);
    press(&mut harness, Modifiers::ALT, Key::ArrowDown);
    assert_eq!(text(&harness, &f), SRC);
    press(&mut harness, Modifiers::COMMAND, Key::A);
    assert_eq!(clipboard(&mut harness, Event::Copy).as_deref(), Some("a"));
    clipboard(&mut harness, Event::Paste("separator".into()));
    assert_eq!(text(&harness, &f), SRC.replacen("'a'", "'separator'", 1));
}

#[test]
fn behind_a_dialog_nothing_happens() {
    let (_td, mut harness, f) = open(SRC);
    click_row(&mut harness, "a");
    press(&mut harness, Modifiers::COMMAND, Key::D);
    let before = text(&harness, &f);
    request_close(&mut harness);
    harness.run();
    assert!(harness.query_by_label("Unsaved changes").is_some());
    press(&mut harness, Modifiers::COMMAND, Key::D);
    press(&mut harness, Modifiers::ALT, Key::ArrowDown);
    assert_eq!(clipboard(&mut harness, Event::Cut), None);
    clipboard(&mut harness, Event::Paste("separator".into()));
    assert_eq!(text(&harness, &f), before);
}

#[test]
fn a_windows_item_is_refused() {
    let (_td, mut harness, f) = open("item(title='a')\n");
    click_row(&mut harness, "a");
    let row = |h: &mut H| {
        open_tab(h, Tab::Preview);
        h.get_by_role_and_label(Role::MenuItem, "Delete")
            .scroll_to_me();
        h.run();
        h.get_by_role_and_label(Role::MenuItem, "Delete").click();
        h.run();
    };
    row(&mut harness);
    press(&mut harness, Modifiers::COMMAND, Key::D);
    assert!(status_text(&harness).contains("is an item of Windows"));
    assert_eq!(clipboard(&mut harness, Event::Cut), None);
    press(&mut harness, Modifiers::ALT, Key::ArrowUp);
    // Not the entry clicked before it.
    press(&mut harness, Modifiers::NONE, Key::Delete);
    assert_eq!(text(&harness, &f), "item(title='a')\n");
    // An entry selected again: the keys act on it.
    click_row(&mut harness, "a");
    press(&mut harness, Modifiers::COMMAND, Key::D);
    assert_eq!(text(&harness, &f), "item(title='a')\nitem(title='a')\n");
}

#[test]
fn a_duplicated_variable_gets_a_name_no_file_has() {
    let (td, mut harness) = project(&[
        ("shell.nss", b"import 'x.nss'\n$v = 1\nitem(title=$v)\n"),
        ("x.nss", b"$v_2 = 2\n"),
    ]);
    let f = shell(&td);
    harness.state_mut().select_after_edit(&f, 15.into());
    harness.run();
    assert_eq!(selected(&mut harness), "$v = 1");
    press(&mut harness, Modifiers::COMMAND, Key::D);
    assert_eq!(
        text(&harness, &f),
        "import 'x.nss'\n$v = 1\n$v_3 = 1\nitem(title=$v)\n"
    );
    assert!(status_text(&harness).contains("$v exists already: the new one is $v_3"));
}

#[test]
fn row_menus_have_the_actions() {
    for part in ["Columns", "Menu preview"] {
        let (_td, mut harness, f) = open("item(title='a')\nitem(title='b')\n");
        let menu = |h: &mut H, row: &str| {
            region(h, part).get_by_label(row).scroll_to_me();
            h.run();
            region(h, part).get_by_label(row).click_secondary();
            h.run();
        };
        menu(&mut harness, "a");
        let disabled = |h: &H, label: &str| h.get_by_label(label).accesskit_node().is_disabled();
        assert!(disabled(&harness, "Move up Alt+Up"), "{part}");
        assert!(!disabled(&harness, "Move down Alt+Down"), "{part}");
        harness.get_by_label("Move up Alt+Up").hover();
        harness.run();
        assert!(
            harness
                .query_by_label("It is already the first entry here")
                .is_some()
        );
        harness.get_by_label("Move down Alt+Down").click();
        harness.run();
        assert_eq!(text(&harness, &f), "item(title='b')\nitem(title='a')\n");
        assert_eq!(selected(&mut harness), "item(title='a')");
        settle(&mut harness);
        menu(&mut harness, "b");
        harness.get_by_label("Duplicate Ctrl+D").click();
        harness.run();
        assert_eq!(text(&harness, &f).matches("'b'").count(), 2, "{part}");
    }
}

#[test]
fn the_edit_menu_pastes_through_the_window() {
    let (_td, mut harness, f) = open("item(title='a')\nitem(title='b')\n");
    let edit = |h: &mut H| open_more(h, &["Edit"]);
    edit(&mut harness);
    let copy = harness.get_by_label("Copy entry Ctrl+C");
    assert!(copy.accesskit_node().is_disabled());
    copy.hover();
    harness.run();
    assert!(harness.query_by_label("Select an entry first").is_some());
    close_menus(&mut harness);
    click_row(&mut harness, "a");
    // Even with the focus in the text before: the menu is about the entry.
    focus_code(&mut harness);
    edit(&mut harness);
    harness.get_by_label("Paste entry Ctrl+V").click();
    let mut asked = false;
    for _ in 0..4 {
        harness.step();
        asked |= sent_commands(&harness).contains(&ViewportCommand::RequestPaste);
    }
    assert!(asked);
    clipboard(&mut harness, Event::Paste("separator".into()));
    assert_eq!(
        text(&harness, &f),
        "item(title='a')\nseparator\nitem(title='b')\n"
    );
}

/// egui closes a menu on a mouse click only; Enter and assistive technology must do it too, or
/// the next Enter does it all again.
#[test]
fn menus_close_when_used_without_the_mouse() {
    let (_td, mut harness, f) = open("item(title='a')\n");
    click_row(&mut harness, "a");
    let is_open = |h: &H| eframe::egui::Popup::is_any_open(&h.ctx);
    let choose = |h: &mut H, label: &str| {
        h.get_by_label(label).focus();
        h.run();
        press(h, Modifiers::NONE, Key::Enter);
    };
    for (menu, entry) in [
        ("Edit", "Duplicate entry Ctrl+D"),
        ("Edit", "Undo Ctrl+Z"),
        ("Edit", "Redo Ctrl+Y"),
        ("Edit", "Undo Ctrl+Z"),
        ("File", "Save all Ctrl+Shift+S"),
    ] {
        choose(&mut harness, "More");
        assert!(is_open(&harness), "{menu}");
        // The submenu's button; its bar and the outline have none of that role and name but "File".
        let submenu = harness.get_all_by_role_and_label(Role::Button, menu).next();
        submenu.unwrap().focus();
        harness.run();
        press(&mut harness, Modifiers::NONE, Key::Enter);
        choose(&mut harness, entry);
        assert!(!is_open(&harness), "{entry}");
    }
    assert_eq!(text(&harness, &f), "item(title='a')\n");
    settle(&mut harness);
    // A row's menu.
    let row_menu = |h: &mut H| {
        h.get_by_label("Columns").get_by_label("a").focus();
        h.run();
        press(h, Modifiers::SHIFT, Key::F10);
        assert!(is_open(h));
    };
    row_menu(&mut harness);
    choose(&mut harness, "Delete Del");
    assert!(!is_open(&harness));
    assert_eq!(text(&harness, &f), "");
}
