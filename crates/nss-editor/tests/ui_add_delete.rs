//! Add and delete entries: the App commands, the Del key and the menus.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{Selection, Tab};
use nss_model::locate::entry_at;
use nss_model::templates::NewEntry;
use rowan::TextSize;

const TWO_ITEMS: &[u8] = b"item(title='a')\nitem(title='b')\n";
const MENU_ITEM: &[u8] = b"menu(title='m') {\n    item(title='a')\n}\n";

fn shell(td: &tempfile::TempDir) -> PathBuf {
    td.path().join("shell.nss")
}

fn text(harness: &H, file: &Path) -> String {
    harness
        .state()
        .workspace()
        .unwrap()
        .doc(file)
        .unwrap()
        .text()
        .to_string()
}

fn select_at(harness: &mut H, file: &Path, needle: &str) {
    let app = harness.state_mut();
    let doc = app.workspace_mut().unwrap().doc_mut(file).unwrap();
    let at = doc.text().find(needle).expect(needle);
    let offset = TextSize::new(u32::try_from(at).unwrap());
    let range = entry_at(&doc.parsed().root, offset)
        .unwrap()
        .syntax()
        .text_range();
    app.select(Selection {
        file: file.to_path_buf(),
        range,
    });
    harness.run();
}

/// The text of the selected entry.
fn selected_text(harness: &mut H) -> Option<String> {
    let (_, entry) = harness.state_mut().current_entry()?;
    Some(entry.syntax().text().to_string())
}

fn undo(harness: &mut H) {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
}

fn add(harness: &mut H, kind: NewEntry) {
    harness.state_mut().add_entry(kind);
    harness.run();
}

fn delete(harness: &mut H) {
    harness.state_mut().delete_selected();
    harness.run();
}

#[test]
fn add_item_after_selection() {
    let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
    let f = shell(&td);
    select_at(&mut harness, &f, "item(title='a')");
    add(&mut harness, NewEntry::Item);
    assert_eq!(
        text(&harness, &f),
        "item(title='a')\nitem(title='New entry')\nitem(title='b')\n"
    );
    assert_eq!(
        selected_text(&mut harness).as_deref(),
        Some("item(title='New entry')")
    );
    undo(&mut harness);
    assert_eq!(text(&harness, &f), String::from_utf8_lossy(TWO_ITEMS));
}

#[test]
fn add_into_menu() {
    let (td, mut harness) = project(&[("shell.nss", MENU_ITEM)]);
    let f = shell(&td);
    select_at(&mut harness, &f, "menu(");
    add(&mut harness, NewEntry::Item);
    assert_eq!(
        text(&harness, &f),
        "menu(title='m') {\n    item(title='a')\n    item(title='New entry')\n}\n"
    );
    assert_eq!(
        selected_text(&mut harness).as_deref(),
        Some("item(title='New entry')")
    );
}

#[test]
fn add_image_goes_to_root() {
    let (td, mut harness) = project(&[("shell.nss", MENU_ITEM)]);
    let f = shell(&td);
    select_at(&mut harness, &f, "item(");
    add(&mut harness, NewEntry::Image);
    assert_eq!(
        text(&harness, &f),
        "menu(title='m') {\n    item(title='a')\n}\n@new_image = \\uE115\n"
    );
    assert_eq!(
        selected_text(&mut harness).as_deref(),
        Some("@new_image = \\uE115")
    );
}

#[test]
fn add_without_selection_appends_to_root_file() {
    let (td, mut harness) = project(&[
        ("shell.nss", TWO_ITEMS),
        ("imports/x.nss", b"item(title='x')\n"),
    ]);
    let f = shell(&td);
    assert!(harness.state().selection().is_none());
    add(&mut harness, NewEntry::Separator);
    assert_eq!(
        text(&harness, &f),
        "item(title='a')\nitem(title='b')\nseparator\n"
    );
    assert_eq!(selected_text(&mut harness).as_deref(), Some("separator"));
}

#[test]
fn add_goes_to_the_active_tab_without_selection() {
    let (td, mut harness) = project(&[
        ("shell.nss", TWO_ITEMS),
        ("imports/x.nss", b"item(title='x')\n"),
    ]);
    open_in_tree(&mut harness, "x.nss");
    add(&mut harness, NewEntry::Item);
    let x = td.path().join("imports/x.nss");
    assert_eq!(
        text(&harness, &x),
        "item(title='x')\nitem(title='New entry')\n"
    );
    assert_eq!(
        text(&harness, &shell(&td)),
        String::from_utf8_lossy(TWO_ITEMS)
    );
}

#[test]
fn delete_and_undo_exact() {
    let src: &[u8] = b"item(title='a')\nitem(title='b')\nitem(title='c')\n";
    let (td, mut harness) = project(&[("shell.nss", src)]);
    let f = shell(&td);
    let original = String::from_utf8_lossy(src).to_string();

    // The middle one: the next sibling is selected.
    select_at(&mut harness, &f, "item(title='b')");
    delete(&mut harness);
    assert_eq!(text(&harness, &f), "item(title='a')\nitem(title='c')\n");
    assert_eq!(
        selected_text(&mut harness).as_deref(),
        Some("item(title='c')")
    );
    undo(&mut harness);
    assert_eq!(text(&harness, &f), original);

    // The last one: the previous sibling.
    select_at(&mut harness, &f, "item(title='c')");
    delete(&mut harness);
    assert_eq!(text(&harness, &f), "item(title='a')\nitem(title='b')\n");
    assert_eq!(
        selected_text(&mut harness).as_deref(),
        Some("item(title='b')")
    );
    undo(&mut harness);
    assert_eq!(text(&harness, &f), original);
}

#[test]
fn delete_only_child_selects_the_parent_then_nothing() {
    let (td, mut harness) = project(&[("shell.nss", MENU_ITEM)]);
    let f = shell(&td);
    select_at(&mut harness, &f, "item(");
    delete(&mut harness);
    assert!(selected_text(&mut harness).unwrap().starts_with("menu("));
    delete(&mut harness);
    assert_eq!(text(&harness, &f), "");
    assert!(harness.state().selection().is_none());
}

#[test]
fn delete_key_after_a_row_click_deletes_the_entry() {
    let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
    let f = shell(&td);
    // A row click moves the editor's caret; the text doesn't get the keyboard focus.
    region(&mut harness, "Columns").get_by_label("a").click();
    harness.run();
    assert!(!harness.ctx.text_edit_focused());
    harness.key_press(Key::Delete);
    harness.run();
    assert_eq!(text(&harness, &f), "item(title='b')\n");

    // The same from the preview, once it shows the new menu: that moves the row.
    settle(&mut harness);
    region(&mut harness, "Menu preview")
        .get_by_label("b")
        .scroll_to_me();
    harness.run();
    region(&mut harness, "Menu preview")
        .get_by_label("b")
        .click();
    harness.run();
    harness.key_press(Key::Delete);
    harness.run();
    assert_eq!(text(&harness, &f), "");
}

#[test]
fn a_click_never_selects_the_row_that_comes_under_the_pointer() {
    for late in [false, true] {
        let text = b"item(title='a')\nitem(title='b')\nitem(title='c')\nitem(title='d')\n";
        let (td, mut harness) = project(&[("shell.nss", text)]);
        select_at(&mut harness, &shell(&td), "item(title='a')");
        harness.state_mut().set_tab(Tab::Preview);
        region(&mut harness, "Menu preview")
            .get_by_label("c")
            .scroll_to_me();
        harness.run();
        hold_refresh(&mut harness);
        delete(&mut harness);
        let c = region(&mut harness, "Menu preview").get_by_label("c");
        let at = c.rect().center();
        click_as_refresh_comes(&mut harness, at, late);
        // The rows moved up. The click is refused, and says so; the next one is not.
        assert_eq!(selected_text(&mut harness).unwrap(), "item(title='b')");
        assert!(status_text(&harness).contains("The file changed; try again"));
        region(&mut harness, "Menu preview")
            .get_by_label("c")
            .click();
        harness.run();
        assert_eq!(selected_text(&mut harness).unwrap(), "item(title='c')");
    }
}

#[test]
fn delete_key_in_text_editor_is_text_delete() {
    let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
    let f = shell(&td);
    region(&mut harness, "Columns").get_by_label("a").click();
    harness.run();
    open_tab(&mut harness, Tab::Text);
    // Focused by hand (as a click in the text would): Del is the editor's.
    harness.get_by_role(Role::MultilineTextInput).focus();
    harness.run();
    assert!(harness.ctx.egui_wants_keyboard_input());
    harness.key_press(Key::Delete);
    harness.run();
    let t = text(&harness, &f);
    assert!(t.starts_with("tem(title='a')\n"), "{t:?}");
    assert!(t.contains("item(title='b')"));
}

#[test]
fn edit_menu_delete_entry_follows_the_selection() {
    let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
    let f = shell(&td);
    open_more(&mut harness, &["Edit"]);
    assert!(
        harness
            .get_by_label("Delete entry Del")
            .accesskit_node()
            .is_disabled()
    );
    close_menus(&mut harness);
    region(&mut harness, "Columns").get_by_label("a").click();
    harness.run();
    open_more(&mut harness, &["Edit"]);
    harness.get_by_label("Delete entry Del").click();
    harness.run();
    assert_eq!(text(&harness, &f), "item(title='b')\n");
}

#[test]
fn the_details_add_below() {
    let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
    let f = shell(&td);
    select_at(&mut harness, &f, "item(title='a')");
    click_in_form(&mut harness, "Add below");
    harness
        .get_by_role_and_label(Role::Button, "Submenu")
        .click();
    harness.run();
    assert_eq!(
        text(&harness, &f),
        "item(title='a')\nmenu(title='New menu') {}\nitem(title='b')\n"
    );
}

#[test]
fn the_form_of_a_rule_adds_below_it() {
    let (td, mut harness) = project(&[("shell.nss", b"modify(find='a')\nitem(title='b')\n")]);
    let f = shell(&td);
    // Any kind, beside the text.
    open_tab(&mut harness, Tab::Text);
    select_at(&mut harness, &f, "modify(");
    harness
        .get_by_label("Details panel")
        .get_by_label("Add below")
        .click();
    harness.run();
    harness
        .get_by_role_and_label(Role::Button, "Submenu")
        .click();
    harness.run();
    assert_eq!(
        text(&harness, &f),
        "modify(find='a')\nmenu(title='New menu') {}\nitem(title='b')\n"
    );
}

#[test]
fn column_context_menu_adds_after_and_deletes() {
    let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
    let f = shell(&td);
    region(&mut harness, "Columns")
        .get_by_label("a")
        .click_secondary();
    harness.run();
    harness.get_by_label("Add after").click();
    harness.run();
    harness.get_by_label("Separator").click();
    harness.run();
    assert_eq!(
        text(&harness, &f),
        "item(title='a')\nseparator\nitem(title='b')\n"
    );
    settle(&mut harness);
    region(&mut harness, "Columns")
        .get_by_label("b")
        .click_secondary();
    harness.run();
    harness
        .get_by_role_and_label(Role::Button, "Delete Del")
        .click();
    harness.run();
    assert_eq!(text(&harness, &f), "item(title='a')\nseparator\n");
}

#[test]
fn preview_context_menu_acts_on_its_own_row() {
    let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
    let f = shell(&td);
    region(&mut harness, "Menu preview")
        .get_by_label("b")
        .scroll_to_me();
    harness.run();
    region(&mut harness, "Menu preview")
        .get_by_label("b")
        .click_secondary();
    harness.run();
    // The row became the selection and a menu for an entry (not a system row) is up.
    assert_eq!(
        selected_text(&mut harness).as_deref(),
        Some("item(title='b')")
    );
    harness
        .get_by_role_and_label(Role::Button, "Delete Del")
        .click();
    harness.run();
    assert_eq!(
        text(&harness, &f),
        "item(title='a')
"
    );
}

#[test]
fn stale_row_never_deletes_another_entry() {
    let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
    let f = shell(&td);
    // Text typed above the entries, with no refresh yet: the rows' ranges are out of date.
    hold_refresh(&mut harness);
    harness
        .state_mut()
        .edit_file(&f, nss_editor::document::EditKind::Typing, |_| {
            vec![nss_model::edit::TextEdit {
                range: rowan::TextRange::empty(TextSize::new(0)),
                insert: "// some comment\n".into(),
            }]
        })
        .unwrap();
    let edited = text(&harness, &f);
    harness.step();
    region(&mut harness, "Columns")
        .get_by_label("b")
        .click_secondary();
    harness.step();
    harness.step();
    assert!(harness.state().workspace().unwrap().refresh_pending());
    harness
        .get_by_role_and_label(Role::Button, "Delete Del")
        .click();
    harness.step();
    harness.step();
    assert_eq!(text(&harness, &f), edited);
    assert!(status_text(&harness).contains("The file changed"));
}

#[test]
fn delete_key_in_a_form_field_is_a_text_delete() {
    let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
    let f = shell(&td);
    region(&mut harness, "Columns").get_by_label("a").click();
    harness.run();
    harness
        .get_by_label("Details panel")
        .get_by_label("title")
        .get_by_label("title value")
        .focus();
    harness.run();
    harness.key_press(Key::Delete);
    harness.run();
    let t = text(&harness, &f);
    assert_eq!(t.matches("item(").count(), 2, "{t:?}");
}

#[test]
fn preview_system_rows_have_no_menu() {
    let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
    let f = shell(&td);
    open_tab(&mut harness, Tab::Preview);
    harness
        .get_by_role_and_label(Role::MenuItem, "Delete")
        .scroll_to_me();
    harness.run();
    harness
        .get_by_role_and_label(Role::MenuItem, "Delete")
        .click_secondary();
    harness.run();
    assert!(harness.query_by_label("Add after").is_none());
    assert_eq!(text(&harness, &f), String::from_utf8_lossy(TWO_ITEMS));
}

#[test]
fn undo_of_an_add_never_leaves_another_entry_selected() {
    let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
    let f = shell(&td);
    select_at(&mut harness, &f, "item(title='a')");
    add(&mut harness, NewEntry::Item);
    undo(&mut harness);
    assert_eq!(text(&harness, &f), String::from_utf8_lossy(TWO_ITEMS));
    // The new entry is gone: the selection is not moved onto `b`, which took its place.
    let selected = selected_text(&mut harness);
    assert!(
        selected.is_none() || selected.as_deref() == Some("item(title='a')"),
        "{selected:?}"
    );
    harness.key_press(Key::Delete);
    harness.run();
    assert!(text(&harness, &f).contains("item(title='b')"));
}

#[test]
fn typing_above_the_selection_then_delete_deletes_it() {
    let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
    let f = shell(&td);
    // The caret goes to `b`'s start; typing there puts the text above `b`.
    region(&mut harness, "Columns").get_by_label("b").click();
    harness.run();
    type_in_editor(&mut harness, "// x\n");
    assert_eq!(
        text(&harness, &f),
        "item(title='a')\n// x\nitem(title='b')\n"
    );
    assert_eq!(
        selected_text(&mut harness).as_deref(),
        Some("item(title='b')")
    );
    open_more(&mut harness, &["Edit"]);
    harness.get_by_label("Delete entry Del").click();
    harness.run();
    assert_eq!(text(&harness, &f), "item(title='a')\n// x\n");
}

#[test]
fn stale_row_left_click_changes_nothing() {
    let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
    let f = shell(&td);
    select_at(&mut harness, &f, "item(title='a')");
    let before = harness.state().selection().cloned();
    // Text typed above the entries, with no refresh yet: the rows' ranges are out of date.
    hold_refresh(&mut harness);
    harness
        .state_mut()
        .edit_file(&f, nss_editor::document::EditKind::Typing, |_| {
            vec![nss_model::edit::TextEdit {
                range: rowan::TextRange::empty(TextSize::new(0)),
                insert: "// some comment\n".into(),
            }]
        })
        .unwrap();
    let mapped = harness.state().selection().cloned();
    assert_ne!(mapped, before, "the selection moved with the text");
    harness.step();
    // In the columns the row gets the keyboard, so what was selected is not any more.
    for (part, selected) in [("Menu preview", mapped), ("Columns", None)] {
        region(&mut harness, part).get_by_label("b").click();
        harness.step();
        harness.step();
        assert!(harness.state().workspace().unwrap().refresh_pending());
        assert_eq!(harness.state().selection().cloned(), selected, "{part}");
        assert!(status_text(&harness).contains("The file changed"), "{part}");
    }
}

#[test]
fn reload_from_disk_keeps_the_selection_on_its_entry() {
    let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
    let f = shell(&td);
    region(&mut harness, "Columns").get_by_label("b").click();
    harness.run();
    // Another program adds an entry above both; the clean file reloads. `b`'s old offset is
    // now `a`'s.
    change_on_disk(
        &mut harness,
        &f,
        "item(title='z')\nitem(title='a')\nitem(title='b')\n",
    );
    assert!(text(&harness, &f).starts_with("item(title='z')"));
    harness.key_press(Key::Delete);
    harness.run();
    let t = text(&harness, &f);
    assert!(
        t == "item(title='z')\nitem(title='a')\n"
            || t == "item(title='z')\nitem(title='a')\nitem(title='b')\n",
        "{t:?}"
    );
}

/// A row selected with the keyboard keeps the focus; Del still deletes its entry.
#[test]
fn delete_key_after_selecting_with_the_keyboard() {
    let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
    let f = shell(&td);
    region(&mut harness, "Columns").get_by_label("b").focus();
    harness.run();
    harness.key_press(Key::ArrowUp);
    harness.run();
    assert_eq!(
        selected_text(&mut harness).as_deref(),
        Some("item(title='a')")
    );
    harness.key_press(Key::Delete);
    harness.run();
    assert_eq!(text(&harness, &f), "item(title='b')\n");
}

#[test]
fn row_menu_opens_and_works_with_the_keyboard() {
    for (part, modifiers, key) in [
        ("Columns", Modifiers::SHIFT, Key::F10),
        ("Columns", Modifiers::NONE, Key::Menu),
        ("Menu preview", Modifiers::SHIFT, Key::F10),
    ] {
        let (td, mut harness) = project(&[("shell.nss", TWO_ITEMS)]);
        let f = shell(&td);
        let focused = |h: &H| h.ctx.memory(|m| m.focused());
        region(&mut harness, part).get_by_label("a").focus();
        harness.run();
        let row = focused(&harness);
        harness.key_press_modifiers(modifiers, key);
        harness.run();
        assert_eq!(
            selected_text(&mut harness).as_deref(),
            Some("item(title='a')"),
            "{part} {key:?}"
        );
        assert!(harness.query_by_label("Add after").is_some(), "{part}");
        // Escape goes back to the row.
        harness.key_press(Key::Escape);
        harness.run();
        assert!(harness.query_by_label("Add after").is_none(), "{part}");
        assert_eq!(focused(&harness), row, "{part}");
        // Into "Add after" (Enter), to its third kind and Enter: a separator after `a`.
        harness.key_press_modifiers(modifiers, key);
        harness.run();
        for key in [Key::Enter, Key::ArrowDown, Key::ArrowDown, Key::Enter] {
            harness.key_press(key);
            harness.run();
        }
        assert_eq!(
            text(&harness, &f),
            "item(title='a')\nseparator\nitem(title='b')\n",
            "{part} {key:?}"
        );
    }
}
