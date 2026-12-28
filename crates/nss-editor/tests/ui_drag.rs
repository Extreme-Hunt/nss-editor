//! Drag and drop in the columns and the preview, driven by kittest pointer events only.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape, Stroke, vec2};
use egui_kittest::kittest::Queryable;
use nss_editor::app::Selection;
use nss_editor::config::Look;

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

fn column_rect(harness: &mut H, label: &str) -> Rect {
    menu_row(harness, label).rect()
}

fn preview_row(harness: &mut H, label: &str) -> Rect {
    region(harness, "Menu preview")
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
fn column_drag_reorders() {
    let (td, mut harness) = project(&[("shell.nss", THREE_ITEMS)]);
    let f = shell(&td);
    let a = column_rect(&mut harness, "a");
    let c = column_rect(&mut harness, "c");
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
fn column_drag_into_menu() {
    let (td, mut harness) = project(&[("shell.nss", ITEM_AND_MENU)]);
    let f = shell(&td);
    let a = column_rect(&mut harness, "a");
    let m = column_rect(&mut harness, "m");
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
fn first_child_row(harness: &mut H, menu: Rect) -> Rect {
    region(harness, "Menu preview")
        .get_all_by_role(Role::MenuItem)
        .map(|n| n.rect())
        .filter(|r| r.left() > menu.center().x)
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .expect("the submenu is open")
}

/// Drags the preview row `label` (in the root menu) onto the top slot of the submenu `menu`.
fn drag_to_top_of(harness: &mut H, menu: &str, label: &str) {
    region(harness, "Menu preview")
        .get_by_role_and_label(Role::MenuItem, menu)
        .scroll_to_me();
    harness.run();
    let smo = preview_row(harness, menu);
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
fn preview_drag_into_a_windows_submenu_sets_menu_pos() {
    let (td, mut harness) = fixture_file();
    let terminal = td.path().join("imports").join("terminal.nss");
    let before = text(&harness, &terminal);
    drag_to_top_of(&mut harness, "Open with", "Terminal");
    let after = text(&harness, &terminal);
    assert_eq!(
        after,
        before.replacen(
            "image=icon.run_with_powershell)",
            "image=icon.run_with_powershell menu='Open with' pos=top)",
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
    drag_to_top_of(&mut harness, "More options", "Cut");
    let after = text(&harness, &modify);
    let rule = "modify(where=this.id==id.cut menu=\"More options\" pos=0)";
    assert!(after.starts_with(&before), "only appended: {after:?}");
    assert!(after.ends_with(&format!("{rule}\n")), "{after:?}");
    assert_eq!(selected_text(&mut harness).as_deref(), Some(rule));
}

/// Nothing was edited: the text is `original`, no file is dirty, there is nothing to undo
/// and the selection is `selection`.
fn unchanged(harness: &H, f: &Path, original: &[u8], selection: Option<&Selection>) {
    assert_eq!(text(harness, f), String::from_utf8_lossy(original));
    let ws = harness.state().workspace().unwrap();
    assert!(ws.dirty_files().is_empty());
    assert!(!ws.doc(f).unwrap().can_undo());
    assert_eq!(harness.state().selection(), selection);
}

#[test]
fn refused_drops_change_nothing() {
    // On its own slot.
    let (td, mut harness) = project(&[("shell.nss", THREE_ITEMS)]);
    let f = shell(&td);
    let a = column_rect(&mut harness, "a");
    let b = column_rect(&mut harness, "b");
    start_drag(&mut harness, a.center());
    pointer_to(&mut harness, upper(b));
    assert!(hint(
        &harness,
        "Can't drop here: that is where it already is"
    ));
    release(&mut harness, upper(b));
    unchanged(&harness, &f, THREE_ITEMS, None);

    // A menu into itself.
    let (td, mut harness) = project(&[("shell.nss", ITEM_AND_MENU)]);
    let f = shell(&td);
    let m = column_rect(&mut harness, "m");
    start_drag(&mut harness, m.center());
    pointer_to(&mut harness, lower(m));
    assert!(hint(
        &harness,
        "Can't drop here: a menu can't go inside itself"
    ));
    release(&mut harness, lower(m));
    unchanged(&harness, &f, ITEM_AND_MENU, None);
}

#[test]
fn escape_cancels() {
    let (td, mut harness) = project(&[("shell.nss", THREE_ITEMS)]);
    let f = shell(&td);
    let a = column_rect(&mut harness, "a");
    let c = column_rect(&mut harness, "c");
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
fn column_drag_between_files() {
    let (td, mut harness) = project(&[
        ("shell.nss", b"item(title='a')\nimport 'b.nss'\n"),
        ("b.nss", b"item(title='b')\n"),
    ]);
    let (f, g) = (shell(&td), td.path().join("b.nss"));
    let a = column_rect(&mut harness, "a");
    let b = column_rect(&mut harness, "b");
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

fn type_at_start(harness: &mut H, f: &Path, insert: &str, delete: u32) {
    harness
        .state_mut()
        .edit_file(f, nss_editor::document::EditKind::Typing, |_| {
            vec![nss_model::edit::TextEdit {
                range: rowan::TextRange::new(0.into(), delete.into()),
                insert: insert.into(),
            }]
        })
        .unwrap();
}

#[test]
fn a_row_out_of_date_is_not_picked_up() {
    let (td, mut harness) = project(&[("shell.nss", THREE_ITEMS)]);
    let f = shell(&td);
    let a = column_rect(&mut harness, "a");
    let c = column_rect(&mut harness, "c");
    // `item(title='a')` deleted, not refreshed yet: row `a` still shows, at offset 0, where
    // `item(title='b')` is after the refresh.
    hold_refresh(&mut harness);
    type_at_start(&mut harness, &f, "", 16);
    let edited = text(&harness, &f);
    start_drag(&mut harness, a.center());
    assert!(harness.state().workspace().unwrap().refresh_pending());
    assert!(status_text(&harness).contains("The file changed; try again"));
    // The refresh lands mid-drag.
    resume_refresh(&mut harness);
    settle(&mut harness);
    assert!(!harness.state().workspace().unwrap().refresh_pending());
    pointer_to(&mut harness, lower(c));
    assert!(!hint(&harness, "Move"));
    release(&mut harness, lower(c));
    assert_eq!(text(&harness, &f), edited);
}

#[test]
fn a_refresh_during_the_drag_refuses_the_drop() {
    let (td, mut harness) = project(&[("shell.nss", THREE_ITEMS)]);
    let f = shell(&td);
    let a = column_rect(&mut harness, "a");
    start_drag(&mut harness, a.center());
    // Picked up from current text; then `item(title='a')` goes and the refresh lands: the
    // file is current again, but offset 0 is now `item(title='b')`.
    type_at_start(&mut harness, &f, "", 16);
    let edited = text(&harness, &f);
    settle(&mut harness);
    // Without the stamp this would move `item(title='b')` after `c`.
    let c = column_rect(&mut harness, "c");
    pointer_to(&mut harness, lower(c));
    assert!(hint(&harness, "The file changed; try again"));
    release(&mut harness, lower(c));
    assert_eq!(text(&harness, &f), edited);
}

/// The lines drawn along the bottom of `row`, widest first.
fn drop_lines(harness: &H, row: Rect) -> Vec<Stroke> {
    let mut lines: Vec<_> = harness
        .output()
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            Shape::LineSegment { points, stroke }
                if points[0].y == points[1].y
                    && (points[0].y - row.bottom()).abs() <= 3.0
                    && stroke.width >= 2.0 =>
            {
                Some(*stroke)
            }
            _ => None,
        })
        .collect();
    lines.sort_by(|a, b| b.width.total_cmp(&a.width));
    lines
}

/// The preview's menu has colours of its own, so the mark is a line on an edge that contrasts
/// with it, in both looks.
#[test]
fn the_drop_mark_shows_on_any_menu() {
    for look in [Look::Light, Look::Dark] {
        let (_td, mut harness) = project(&[("shell.nss", THREE_ITEMS)]);
        harness.state_mut().set_look(look);
        harness.run();
        let v = harness.ctx.global_style().visuals.clone();
        let (a, c) = (
            preview_row(&mut harness, "a"),
            preview_row(&mut harness, "c"),
        );
        start_drag(&mut harness, a.center());
        for (row, color) in [(c, v.selection.stroke.color), (a, v.error_fg_color)] {
            pointer_to(&mut harness, lower(row));
            let refused = hint(&harness, "Can't drop here");
            assert_eq!(refused, color == v.error_fg_color);
            assert_eq!(
                drop_lines(&harness, row),
                [Stroke::new(4.0, v.panel_fill), Stroke::new(2.0, color)],
                "{look:?}, refused: {refused}"
            );
        }
    }
}

/// The mark for a drop into a menu, on the same edge.
#[test]
fn a_menu_dropped_into_has_an_edged_ring() {
    let (_td, mut harness) = project(&[("shell.nss", ITEM_AND_MENU)]);
    let v = harness.ctx.global_style().visuals.clone();
    let (a, m) = (
        column_rect(&mut harness, "a"),
        column_rect(&mut harness, "m"),
    );
    start_drag(&mut harness, a.center());
    pointer_to(&mut harness, m.center());
    let edge = Stroke::new(4.0, v.panel_fill);
    let line = Stroke::new(2.0, v.selection.stroke.color);
    let drawn = outlines(&harness, m);
    assert!(drawn.ends_with(&[edge, line]), "{drawn:?}");
}
