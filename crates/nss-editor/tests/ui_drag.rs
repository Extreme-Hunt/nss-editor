//! Drag and drop in the outline and the preview, driven by kittest pointer events only.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::kittest::Queryable;

const THREE_ITEMS: &[u8] = b"item(title='a')\nitem(title='b')\nitem(title='c')\n";
const ITEM_AND_MENU: &[u8] = b"item(title='a')\nmenu(title='m') {\n    item(title='b')\n}\n";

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

/// The text of the selected entry.
fn selected_text(harness: &mut H) -> Option<String> {
    let (_, entry) = harness.state_mut().current_entry()?;
    Some(entry.syntax().text().to_string())
}

fn outline_row(harness: &H, label: &str) -> Rect {
    harness.get_by_label("Outline").get_by_label(label).rect()
}

fn preview_row(harness: &H, label: &str) -> Rect {
    harness
        .get_by_label("Preview")
        .get_by_role_and_label(Role::MenuItem, label)
        .rect()
}

fn upper(r: Rect) -> Pos2 {
    Pos2::new(r.center().x, r.top() + r.height() * 0.25)
}

fn lower(r: Rect) -> Pos2 {
    Pos2::new(r.center().x, r.bottom() - r.height() * 0.25)
}

fn pointer_to(harness: &mut H, pos: Pos2) {
    harness.event(Event::PointerMoved(pos));
    harness.step();
    harness.step();
}

/// Presses on `from` and moves far enough for egui to call it a drag.
fn start_drag(harness: &mut H, from: Pos2) {
    pointer_to(harness, from);
    harness.event(Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    harness.step();
    pointer_to(harness, from + vec2(12.0, 0.0));
}

/// Releases the button where the pointer is.
fn release(harness: &mut H, at: Pos2) {
    harness.event(Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    harness.step();
    harness.step();
}

fn drag(harness: &mut H, from: Pos2, to: Pos2) {
    start_drag(harness, from);
    pointer_to(harness, to);
    release(harness, to);
}

/// The drop tooltip's text, while one is shown.
fn hint(harness: &H, needle: &str) -> bool {
    harness.query_by_label_contains(needle).is_some()
}

fn undo(harness: &mut H) {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
}

#[test]
fn outline_drag_reorders() {
    let (td, mut harness) = project(&[("shell.nss", THREE_ITEMS)]);
    let f = shell(&td);
    let a = outline_row(&harness, "a");
    let c = outline_row(&harness, "c");
    start_drag(&mut harness, a.center());
    pointer_to(&mut harness, lower(c));
    assert!(
        hint(&harness, "Move 'a' after 'c' in shell.nss"),
        "no tooltip"
    );
    release(&mut harness, lower(c));
    assert_eq!(
        text(&harness, &f),
        "item(title='b')\nitem(title='c')\nitem(title='a')\n"
    );
    assert_eq!(
        selected_text(&mut harness).as_deref(),
        Some("item(title='a')")
    );
    // One undo step.
    undo(&mut harness);
    assert_eq!(text(&harness, &f), String::from_utf8_lossy(THREE_ITEMS));
}

#[test]
fn outline_drag_into_menu() {
    let (td, mut harness) = project(&[("shell.nss", ITEM_AND_MENU)]);
    let f = shell(&td);
    let a = outline_row(&harness, "a");
    let m = outline_row(&harness, "m");
    drag(&mut harness, a.center(), lower(m));
    assert_eq!(
        text(&harness, &f),
        "menu(title='m') {\n    item(title='b')\n    item(title='a')\n}\n"
    );
    assert_eq!(
        selected_text(&mut harness).as_deref(),
        Some("item(title='a')")
    );
}

/// The fixture, File scenario, submenus open at once.
fn fixture_file() -> (tempfile::TempDir, H) {
    let (td, mut harness) = fixture();
    harness.state_mut().set_show_delay(Duration::ZERO);
    harness.state_mut().set_scenario("File");
    harness.run();
    (td, harness)
}

/// The topmost row of the submenu that `menu`'s row opened: rows right of the root panel's
/// middle.
fn first_child_row(harness: &H, menu: Rect) -> Rect {
    harness
        .get_by_label("Preview")
        .get_all_by_role(Role::MenuItem)
        .map(|n| n.rect())
        .filter(|r| r.left() > menu.center().x)
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .expect("the submenu is open")
}

/// Drags the preview row `label` (in the root menu or the "Show more options" submenu) onto
/// the top slot of the "Show more options" submenu.
fn drag_to_top_of_show_more(harness: &mut H, label: &str) {
    harness
        .get_by_label("Preview")
        .get_by_role_and_label(Role::MenuItem, "Show more options")
        .scroll_to_me();
    harness.run();
    let smo = preview_row(harness, "Show more options");
    // Open the submenu, so its rows can be picked up too.
    pointer_to(harness, smo.center());
    let from = preview_row(harness, label);
    start_drag(harness, from.center());
    // Hovering the menu row opens it (after the show delay, zero here).
    pointer_to(harness, smo.center());
    let top = first_child_row(harness, smo);
    pointer_to(harness, upper(top));
    release(harness, upper(top));
}

#[test]
fn preview_drag_into_show_more_options_sets_menu_pos() {
    let (td, mut harness) = fixture_file();
    let terminal = td.path().join("imports").join("terminal.nss");
    let before = text(&harness, &terminal);
    drag_to_top_of_show_more(&mut harness, "Terminal");
    let after = text(&harness, &terminal);
    assert_eq!(
        after,
        before.replacen(
            "image=icon.run_with_powershell)",
            "image=icon.run_with_powershell menu='Show more options' pos=top)",
            1
        )
    );
    assert!(
        selected_text(&mut harness)
            .unwrap()
            .starts_with("menu(type='*'")
    );
}

#[test]
fn preview_drag_system_item_adds_modify_rule() {
    let (td, mut harness) = fixture_file();
    let modify = td.path().join("imports").join("modify.nss");
    let before = text(&harness, &modify);
    drag_to_top_of_show_more(&mut harness, "Send to");
    let after = text(&harness, &modify);
    let rule = "modify(find='\"send to\"' menu=\"Show more options\" pos=\"top\")";
    assert!(after.starts_with(&before), "only appended: {after:?}");
    assert!(after.ends_with(&format!("{rule}\n")), "{after:?}");
    assert_eq!(selected_text(&mut harness).as_deref(), Some(rule));
}

#[test]
fn refused_drops_change_nothing() {
    // On its own slot.
    let (td, mut harness) = project(&[("shell.nss", THREE_ITEMS)]);
    let f = shell(&td);
    let a = outline_row(&harness, "a");
    let b = outline_row(&harness, "b");
    start_drag(&mut harness, a.center());
    pointer_to(&mut harness, upper(b));
    assert!(hint(
        &harness,
        "Can't drop here: that is where it already is"
    ));
    release(&mut harness, upper(b));
    assert_eq!(text(&harness, &f), String::from_utf8_lossy(THREE_ITEMS));

    // A menu into itself.
    let (td, mut harness) = project(&[("shell.nss", ITEM_AND_MENU)]);
    let f = shell(&td);
    let m = outline_row(&harness, "m");
    start_drag(&mut harness, m.center());
    pointer_to(&mut harness, lower(m));
    assert!(hint(
        &harness,
        "Can't drop here: a menu can't go inside itself"
    ));
    release(&mut harness, lower(m));
    assert_eq!(text(&harness, &f), String::from_utf8_lossy(ITEM_AND_MENU));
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
fn escape_cancels() {
    let (td, mut harness) = project(&[("shell.nss", THREE_ITEMS)]);
    let f = shell(&td);
    let a = outline_row(&harness, "a");
    let c = outline_row(&harness, "c");
    start_drag(&mut harness, a.center());
    pointer_to(&mut harness, lower(c));
    assert!(hint(&harness, "Move 'a'"));
    harness.key_press(Key::Escape);
    harness.step();
    assert!(
        !hint(&harness, "Move 'a'"),
        "the tooltip goes with the drag"
    );
    release(&mut harness, lower(c));
    assert_eq!(text(&harness, &f), String::from_utf8_lossy(THREE_ITEMS));
}

#[test]
fn outline_drag_between_files() {
    let (td, mut harness) = project(&[
        ("shell.nss", b"item(title='a')\nimport 'b.nss'\n"),
        ("b.nss", b"item(title='b')\n"),
    ]);
    let (f, g) = (shell(&td), td.path().join("b.nss"));
    let a = outline_row(&harness, "a");
    let b = outline_row(&harness, "b");
    start_drag(&mut harness, b.center());
    pointer_to(&mut harness, upper(a));
    assert!(hint(
        &harness,
        "Move 'b' from b.nss to before 'a' in shell.nss"
    ));
    release(&mut harness, upper(a));
    assert_eq!(
        text(&harness, &f),
        "item(title='b')\nitem(title='a')\nimport 'b.nss'\n"
    );
    assert_eq!(text(&harness, &g), "");
    assert!(
        harness
            .state()
            .selection()
            .unwrap()
            .file
            .ends_with("shell.nss")
    );
    assert_eq!(
        selected_text(&mut harness).as_deref(),
        Some("item(title='b')")
    );
    assert!(status_text(&harness).contains("moved between files"));
}

#[test]
fn drop_on_a_changed_file_does_nothing() {
    let (td, mut harness) = project(&[("shell.nss", THREE_ITEMS)]);
    let f = shell(&td);
    let a = outline_row(&harness, "a");
    let c = outline_row(&harness, "c");
    // Typed above the entries, not refreshed yet: the outline's ranges are out of date.
    harness
        .state_mut()
        .edit_file(&f, nss_editor::document::EditKind::Typing, |_| {
            vec![nss_model::edit::TextEdit {
                range: rowan::TextRange::empty(rowan::TextSize::new(0)),
                insert: "// note\n".into(),
            }]
        })
        .unwrap();
    let edited = text(&harness, &f);
    start_drag(&mut harness, a.center());
    pointer_to(&mut harness, lower(c));
    assert!(harness.state().workspace().unwrap().refresh_pending());
    assert!(hint(&harness, "The file changed; try again"));
    release(&mut harness, lower(c));
    assert_eq!(text(&harness, &f), edited);
}
