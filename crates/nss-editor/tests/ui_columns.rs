//! The Menu tab: the right-click menu and each opened submenu as columns side by side.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape, Stroke, vec2};
use egui_kittest::Node;
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Selection, Tab};
use nss_editor::config::Look;
use nss_model::locate::entry_at;
use nss_preview::columns::RowKey;
use rowan::TextSize;

const NESTED: &str = "menu(title='m') {\n\tmenu(title='n') {\n\t\titem(title='x')\n\t\titem(title='y')\n\t}\n\titem(title='b')\n}\nitem(title='a')\n";

fn start(text: &str) -> (tempfile::TempDir, H) {
    start_with(&[("shell.nss", text)])
}

/// In the Menu tab, for the taskbar's menu when the text says so: Windows has no entries in it.
fn start_with(files: &[(&str, &str)]) -> (tempfile::TempDir, H) {
    let td = tempfile::tempdir().unwrap();
    for (name, text) in files {
        std::fs::write(td.path().join(name), text).unwrap();
    }
    let app = App::new(Some(td.path().to_path_buf()), None);
    let mut h = harness_as_started(app);
    h.set_size(vec2(1280.0, 800.0));
    h.run();
    (td, h)
}

fn shell(td: &tempfile::TempDir) -> PathBuf {
    td.path().join("shell.nss")
}

fn text(h: &H) -> String {
    let ws = h.state().workspace().unwrap();
    ws.doc(&ws.root().join("shell.nss"))
        .unwrap()
        .text()
        .to_string()
}

/// The names of the columns, from the left.
fn columns(h: &H) -> Vec<String> {
    let lists = h.get_by_label("Columns").query_all_by_role(Role::ListBox);
    lists.map(|n| n.accesskit_node().label().unwrap()).collect()
}

/// The names of the rows in the column `name` that are in sight, separators left out.
fn rows(h: &H, name: &str) -> Vec<String> {
    let list = h.get_by_role_and_label(Role::ListBox, name);
    list.query_all_by_role(Role::ListBoxOption)
        .map(|n| n.accesskit_node().label().unwrap())
        .filter(|l| !l.starts_with("separator"))
        .collect()
}

/// The user's own rows in the right-click menu's column.
fn own_rows(h: &H) -> Vec<String> {
    let mut rows = rows(h, ROOT);
    rows.retain(|r| !r.contains("Windows"));
    rows
}

const ROOT: &str = "Entries of Right-click menu";

fn click(h: &mut H, label: &str) {
    column_row(h, label).click();
    h.run();
}

fn press(h: &mut H, key: Key) {
    h.key_press(key);
    h.run();
}

fn is_selected(h: &H, label: &str) -> bool {
    column_row(h, label).accesskit_node().is_selected() == Some(true)
}

/// Where the details begin: up to there are the columns.
fn details_left(h: &H) -> f32 {
    h.get_by_label("title value").rect().left() - 17.0
}

fn has_focus(node: &Node) -> bool {
    node.accesskit_node().is_focused()
}

/// The text of the selected entry.
fn selected(h: &mut H) -> Option<String> {
    let (_, entry) = h.state_mut().current_entry()?;
    Some(entry.syntax().text().to_string())
}

/// Selects the entry at `needle` as another part of the window does.
fn select_at(h: &mut H, file: &Path, needle: &str) {
    let app = h.state_mut();
    let doc = app.workspace_mut().unwrap().doc_mut(file).unwrap();
    let at = TextSize::new(u32::try_from(doc.text().find(needle).unwrap()).unwrap());
    let entry = entry_at(&doc.parsed().root, at).unwrap();
    let range = entry.syntax().text_range();
    app.select(Selection {
        file: file.to_path_buf(),
        range,
    });
    h.run();
}

/// Adds through the button in the heading of the column `name`.
fn add(h: &mut H, name: &str, kind: &str) {
    h.get_by_label(&format!("Add to {name}")).click();
    h.run();
    h.get_by_role_and_label(Role::Button, kind).click();
    h.run();
}

#[test]
fn selecting_a_submenu_opens_its_column() {
    let (_td, mut h) = start(NESTED);
    assert_eq!(columns(&h), [ROOT]);
    assert_eq!(own_rows(&h), ["m", "a"]);
    click(&mut h, "m");
    assert_eq!(columns(&h), [ROOT, "Entries of m"]);
    assert_eq!(rows(&h, "Entries of m"), ["n", "b"]);
    assert!(is_selected(&h, "m"));
    click(&mut h, "n");
    assert_eq!(columns(&h), [ROOT, "Entries of m", "Entries of n"]);
    assert_eq!(h.state().column_path.len(), 2);
    // An entry has none: those right of its column close.
    click(&mut h, "b");
    assert_eq!(columns(&h), [ROOT, "Entries of m"]);
    click(&mut h, "a");
    assert_eq!(columns(&h), [ROOT]);
    let expanded = |h: &H, l: &str| column_row(h, l).accesskit_node().data().is_expanded();
    assert_eq!(expanded(&h, "m"), Some(false));
    assert_eq!(expanded(&h, "a"), None);
    click(&mut h, "m");
    assert_eq!(expanded(&h, "m"), Some(true));
}

/// A submenu of Windows' own is one, too.
#[test]
fn a_windows_submenu_opens() {
    let (_td, mut h) = start("item(title='a')\n");
    click(&mut h, "Open with, Windows");
    assert_eq!(columns(&h), [ROOT, "Entries of Open with"]);
    assert!(is_selected(&h, "Open with, Windows"));
    assert!(h.state().selection().is_none());
}

#[test]
fn selecting_in_the_text_or_preview_opens_the_path() {
    let (td, mut h) = start(NESTED);
    let x = text(&h).find("'x'").unwrap();
    open_tab(&mut h, Tab::Text);
    h.state_mut().set_cursor_byte(x);
    h.run();
    open_tab(&mut h, Tab::Menu);
    assert_eq!(columns(&h), [ROOT, "Entries of m", "Entries of n"]);
    assert!(is_selected(&h, "x"));
    // The caret in something else than an entry: what was open stays.
    select_at(&mut h, &shell(&td), "item(title='a')");
    assert_eq!(columns(&h), [ROOT]);

    open_tab(&mut h, Tab::Preview);
    region(&mut h, "Menu preview").get_by_label("m").click();
    h.run();
    region(&mut h, "Menu preview").get_by_label("b").click();
    h.run();
    open_tab(&mut h, Tab::Menu);
    assert_eq!(columns(&h), [ROOT, "Entries of m"]);
    assert!(is_selected(&h, "b"));

    // One of Windows' own, too.
    open_tab(&mut h, Tab::Preview);
    h.get_by_role_and_label(Role::MenuItem, "Cut").click();
    h.run();
    open_tab(&mut h, Tab::Menu);
    assert!(is_selected(&h, "Cut, Windows"));
    assert_eq!(selected(&mut h), None);
}

#[test]
fn a_hidden_entry_is_listed_with_its_reason() {
    let (_td, mut h) = start(
        "item(title='a')\nitem(title='gone' type='taskbar')\nitem(title='c')\nmodify(find='Cut' vis=remove)\n",
    );
    assert_eq!(own_rows(&h), ["a", "gone, not shown here", "c"]);
    let count = |h: &H, what: &str| h.query_all_by_label_contains(what).count();
    assert_eq!(count(&h, "Not shown here: "), 0);
    column_row(&h, "gone, not shown here").hover();
    h.run();
    assert_eq!(count(&h, "Not shown here: "), 1);
    assert!(count(&h, "it only shows on the taskbar") > 0, "the reason");
    // It is an entry like the others.
    click(&mut h, "gone, not shown here");
    assert!(selected(&mut h).unwrap().contains("'gone'"));
    column_row(&h, "Cut, Windows, not shown here");
}

#[test]
fn a_condition_has_a_mark_and_a_name() {
    let (_td, mut h) = start("item(title='always')\nitem(title='rare' where=sel.count>0)\n");
    column_row(&h, "always");
    let row = column_row(&h, "rare, only sometimes").rect();
    // The half that is filled: half a circle at the right end.
    let marks = |h: &H, row: Rect| {
        let shapes = &h.output().shapes;
        let circles = shapes.iter().filter(
            |s| matches!(&s.shape, eframe::egui::Shape::Circle(c) if row.contains(c.center)),
        );
        circles.count()
    };
    assert_eq!(marks(&h, row), 1);
    let plain = column_row(&h, "always").rect();
    assert_eq!(marks(&h, plain), 0);
    click(&mut h, "rare, only sometimes");
    let row = column_row(&h, "rare, only sometimes").rect();
    assert_eq!(marks(&h, row), 1, "on the accent colour too");
}

#[test]
fn a_title_that_is_too_long_is_cut_off_and_said_in_full() {
    let long = "A title that goes on for much longer than a column could ever be wide enough for";
    let (_td, mut h) = start(&format!("item(title='{long}')\nitem(title='short')\n"));
    let count = |h: &H| h.query_all_by_label(long).count();
    assert_eq!(count(&h), 1, "the row's name is the whole title");
    column_row(&h, long).hover();
    h.run();
    assert_eq!(count(&h), 2);
}

#[test]
fn an_entry_without_a_title_shows_its_command() {
    let (_td, h) = start("item(cmd='calc.exe')\n");
    assert_eq!(own_rows(&h), ["calc.exe, not shown here"]);
}

#[test]
fn add_goes_below_the_selected_entry_of_that_column() {
    let (_td, mut h) = start(NESTED);
    click(&mut h, "m");
    click(&mut h, "n");
    // In the first column `m` is on the open path: it is the one below which it goes.
    add(&mut h, "Right-click menu", "Entry");
    let added = "\titem(title='b')\n}\nitem(title='New entry')\nitem(title='a')\n";
    assert!(text(&h).ends_with(added), "{}", text(&h));
    settle(&mut h);
    assert!(is_selected(&h, "New entry"));
    assert_eq!(own_rows(&h), ["m", "New entry", "a"]);

    click(&mut h, "m");
    click(&mut h, "n");
    add(&mut h, "m", "Separator");
    assert!(text(&h).contains("\t}\n\tseparator\n\titem(title='b')\n"));
    settle(&mut h);
    click(&mut h, "n");
    click(&mut h, "x");
    add(&mut h, "n", "Submenu");
    settle(&mut h);
    let added = "\t\titem(title='x')\n\t\tmenu(title='New menu') {}\n\t\titem(title='y')\n";
    assert!(text(&h).contains(added), "{}", text(&h));
    // Nothing of a column is selected: at its end.
    click(&mut h, "n");
    add(&mut h, "n", "Entry");
    assert!(text(&h).contains("\t\titem(title='y')\n\t\titem(title='New entry')\n\t}\n"));
}

/// Its neighbour is where it is through `pos=`; the new one would be somewhere else without.
#[test]
fn add_goes_below_an_entry_that_was_moved() {
    let (_td, mut h) = start("item(title='a')\nitem(title='top' pos=top)\nitem(title='b')\n");
    assert_eq!(rows(&h, ROOT)[0], "top");
    click(&mut h, "top");
    add(&mut h, "Right-click menu", "Entry");
    settle(&mut h);
    assert_eq!(rows(&h, ROOT)[..2], ["top", "New entry"], "{}", text(&h));
    // One step to undo.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(!text(&h).contains("New entry"));
}

/// Shell leaves an empty submenu out.
#[test]
fn add_works_in_an_empty_menu() {
    let (_td, mut h) = start("menu(title='m') {}\n");
    click(&mut h, "m, not shown here");
    assert!(rows(&h, "Entries of m").is_empty());
    assert!(h.query_by_label_contains("This submenu is empty").is_some());
    add(&mut h, "m", "Entry");
    assert!(
        text(&h).contains("item(title='New entry')\n}"),
        "{}",
        text(&h)
    );
    settle(&mut h);
    assert_eq!(rows(&h, "Entries of m"), ["New entry"]);
    assert!(h.query_by_label_contains("This submenu is empty").is_none());
}

#[test]
fn an_empty_project_explains_add() {
    let (_td, mut h) = start("");
    assert!(
        h.query_by_label_contains("Nothing of yours is here")
            .is_some()
    );
    h.get_by_label("Choose an entry to see and change it.");
    add(&mut h, "Right-click menu", "Entry");
    settle(&mut h);
    assert_eq!(text(&h).trim(), "item(title='New entry')");
    assert_eq!(own_rows(&h), ["New entry"]);
    assert!(
        h.query_by_label_contains("Nothing of yours is here")
            .is_none()
    );
}

#[test]
fn arrows_enter_and_escape_move_through_the_columns() {
    let (_td, mut h) = start(NESTED);
    column_row(&h, "m").click();
    h.run();
    assert!(has_focus(&column_row(&h, "m")));
    press(&mut h, Key::ArrowRight);
    assert!(is_selected(&h, "n") && has_focus(&column_row(&h, "n")));
    press(&mut h, Key::ArrowDown);
    assert!(is_selected(&h, "b"));
    // The last one: it stays.
    press(&mut h, Key::ArrowDown);
    assert!(is_selected(&h, "b") && has_focus(&column_row(&h, "b")));
    // An entry has no column.
    press(&mut h, Key::ArrowRight);
    assert!(is_selected(&h, "b"));
    press(&mut h, Key::ArrowUp);
    press(&mut h, Key::ArrowRight);
    assert!(is_selected(&h, "x"));
    assert_eq!(columns(&h).len(), 3);
    press(&mut h, Key::End);
    assert!(is_selected(&h, "y"));
    press(&mut h, Key::Home);
    assert!(is_selected(&h, "x"));
    press(&mut h, Key::ArrowLeft);
    assert!(is_selected(&h, "n") && has_focus(&column_row(&h, "n")));

    press(&mut h, Key::Enter);
    assert!(has_focus(&h.get_by_label("title value")));
    press(&mut h, Key::Escape);
    assert!(has_focus(&column_row(&h, "n")));
    // Alt+arrows are for the text, as before.
    h.key_press_modifiers(Modifiers::ALT, Key::ArrowDown);
    h.run();
    settle(&mut h);
    assert_eq!(rows(&h, "Entries of m"), ["b", "n"]);
    assert!(is_selected(&h, "n") && has_focus(&column_row(&h, "n")));
}

/// One stop per column, then the details.
#[test]
fn tab_goes_from_column_to_column_to_the_details() {
    let (_td, mut h) = start(NESTED);
    click(&mut h, "m");
    click(&mut h, "b");
    column_row(&h, "m").focus();
    h.run();
    let mut stops = Vec::new();
    for _ in 0..8 {
        press(&mut h, Key::Tab);
        let focused = h.ctx.memory(|m| m.focused()).unwrap();
        let place = h.ctx.read_response(focused).unwrap().rect;
        let details = details_left(&h);
        let what = match () {
            () if has_focus(&h.get_by_label("Add to m")) => "add",
            () if has_focus(&column_row(&h, "b")) => "b",
            () if place.left() >= details => "details",
            () => "other",
        };
        stops.push(what);
        if what == "details" {
            break;
        }
    }
    assert_eq!(stops, ["add", "b", "details"]);
}

#[test]
fn the_newest_column_is_in_view() {
    let mut deep = String::from("item(title='leaf')");
    for i in (1..=6).rev() {
        deep = format!("menu(title='m{i}') {{ {deep} }}");
    }
    let (_td, mut h) = start(&deep);
    let inside = |h: &H, label: &str| {
        let row = column_row(h, label).rect();
        row.left() >= 0.0 && row.right() <= details_left(h)
    };
    for i in 1..=6 {
        click(&mut h, &format!("m{i}"));
    }
    click(&mut h, "leaf");
    assert!(inside(&h, "leaf"));
    assert!(!inside(&h, "m1"), "seven columns don't fit");
    // Back to the first with the keyboard.
    for _ in 0..6 {
        press(&mut h, Key::ArrowLeft);
    }
    assert!(is_selected(&h, "m1") && inside(&h, "m1"));
}

#[test]
fn a_row_far_down_is_brought_into_view() {
    let many: String = (0..200).map(|i| format!("item(title='i{i}')\n")).collect();
    let (td, mut h) = start(&many);
    // Only what is in sight is drawn.
    assert!(rows(&h, ROOT).len() < 40);
    select_at(&mut h, &shell(&td), "item(title='i150')");
    assert!(is_selected(&h, "i150"));
    let row = column_row(&h, "i150").rect();
    let heading = h.get_by_label("Add to Right-click menu").rect();
    let status = h.get_by_label("Status bar").get_by_role(Role::Label).rect();
    assert!(row.top() > heading.bottom() && row.bottom() < status.top());
    column_row(&h, "i150").focus();
    h.run();
    press(&mut h, Key::ArrowDown);
    assert!(is_selected(&h, "i151"));
}

#[test]
fn add_below_a_windows_entry_lands_there() {
    let (_td, mut h) = start("item(title='a')\n");
    click(&mut h, "Cut, Windows");
    h.get_by_label("Details panel")
        .get_by_label_contains("Windows puts this here");
    add(&mut h, "Right-click menu", "Entry");
    settle(&mut h);
    let all = rows(&h, ROOT);
    let cut = all.iter().position(|r| r == "Cut, Windows").unwrap();
    assert_eq!(all[cut + 1], "New entry", "{all:?}\n{}", text(&h));
    assert!(text(&h).contains("pos="), "{}", text(&h));
    assert!(is_selected(&h, "New entry"));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(text(&h), "item(title='a')\n", "one step");

    // In a submenu of Windows'.
    settle(&mut h);
    click(&mut h, "Open with, Windows");
    add(&mut h, "Open with", "Entry");
    settle(&mut h);
    assert!(
        rows(&h, "Entries of Open with").contains(&"New entry".to_string()),
        "{}",
        text(&h)
    );
}

/// What can't be there is not added, and the status line says why.
#[test]
fn an_add_that_cannot_land_says_why() {
    let (_td, mut h) = start("item(title='a')\n");
    // A second line beside one of Windows' would not show.
    let line = "separator, Windows";
    let first = h.query_all_by_label(line).next().unwrap();
    first.click();
    h.run();
    add(&mut h, "Right-click menu", "Separator");
    assert_eq!(text(&h), "item(title='a')\n");
    assert!(status_text(&h).contains("Can't add here: "), "{}", {
        status_text(&h)
    });
}

fn pointer_to(h: &mut H, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    h.step();
    h.step();
}

fn button(h: &mut H, pos: Pos2, pressed: bool) {
    h.event(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
    h.step();
}

/// Drags `from` to the point `part` (0: top, 1: bottom) of the row `to`; what the tooltip said.
fn drag(h: &mut H, from: &str, to: &str, part: f32) -> String {
    let (from, to) = (column_row(h, from).rect(), column_row(h, to).rect());
    pointer_to(h, from.center());
    button(h, from.center(), true);
    pointer_to(h, from.center() + vec2(12.0, 0.0));
    let at = Pos2::new(to.center().x, to.top() + part * to.height());
    pointer_to(h, at);
    let said = |h: &H| {
        let hints = ["Move '", "Can't drop here", "Set ", "Add ", "Change "];
        let mut found = hints.iter().filter_map(|p| {
            let mut all = h.query_all_by_label_contains(p);
            all.find_map(|n| n.accesskit_node().value())
        });
        found.next().unwrap_or_default()
    };
    let hint = said(h);
    button(h, at, false);
    h.run();
    settle(h);
    hint
}

#[test]
fn dragging_moves_before_after_and_into() {
    let src = "item(title='a')\nmenu(title='m') {\n\titem(title='x')\n}\nitem(title='c')\n";
    let (_td, mut h) = start(src);
    drag(&mut h, "c", "a", 0.2);
    assert_eq!(own_rows(&h), ["c", "a", "m"]);
    drag(&mut h, "c", "a", 0.8);
    assert_eq!(own_rows(&h), ["a", "c", "m"]);
    // After a submenu, and into it.
    drag(&mut h, "a", "m", 0.95);
    assert_eq!(own_rows(&h), ["c", "m", "a"]);
    drag(&mut h, "a", "m", 0.5);
    assert_eq!(own_rows(&h), ["c", "m"]);
    assert!(text(&h).contains("\titem(title='x')\n\titem(title='a')\n}"));
    // Out of a column into the one beside it.
    assert!(is_selected(&h, "a"));
    let said = drag(&mut h, "a", "c", 0.2);
    assert_eq!(own_rows(&h), ["a", "c", "m"], "{said} {}", text(&h));
    // Onto itself: refused, with the reason.
    let before = text(&h);
    let said = drag(&mut h, "m", "m", 0.5);
    assert!(said.contains("Can't drop here"), "{said}");
    assert_eq!(text(&h), before);
}

/// An empty menu's column takes a drop, too.
#[test]
fn dragging_into_an_empty_column() {
    let (_td, mut h) = start("item(title='a')\nmenu(title='m') {}\n");
    click(&mut h, "m, not shown here");
    let from = column_row(&h, "a").rect().center();
    let add = h.get_by_label("Add to m").rect();
    let to = add.center() + vec2(0.0, 300.0);
    pointer_to(&mut h, from);
    button(&mut h, from, true);
    pointer_to(&mut h, from + vec2(12.0, 0.0));
    pointer_to(&mut h, to);
    button(&mut h, to, false);
    settle(&mut h);
    assert_eq!(rows(&h, "Entries of m"), ["a"], "{}", text(&h));
}

#[test]
fn a_shown_row_drags_as_in_the_preview_and_a_hidden_one_as_in_the_text() {
    let src = "item(title='a')\nitem(title='b')\nitem(title='gone' type='taskbar')\n";
    let (_td, mut h) = start(src);
    // As in the preview: beside one of Windows' it gets a place.
    drag(&mut h, "b", "Cut, Windows", 0.8);
    let all = rows(&h, ROOT);
    let cut = all.iter().position(|r| r == "Cut, Windows").unwrap();
    assert_eq!(all[cut + 1], "b", "{}", text(&h));
    assert!(text(&h).contains("item(title='b' pos="), "{}", text(&h));
    // As in the text: it only changes places there.
    drag(&mut h, "gone, not shown here", "a", 0.2);
    assert!(
        text(&h).starts_with("item(title='gone' type='taskbar')\nitem(title='a')\n"),
        "{}",
        text(&h)
    );
    // Windows' entries are not in the text.
    let before = text(&h);
    let said = drag(&mut h, "gone, not shown here", "Cut, Windows", 0.8);
    assert!(said.contains("Can't drop here"), "{said}");
    assert_eq!(text(&h), before);
    // One of Windows' moves with a rule.
    drag(&mut h, "Copy, Windows", "a", 0.2);
    let ws = h.state().workspace().unwrap();
    let texts: Vec<_> = ws.files().map(|f| ws.doc(f).unwrap().text()).collect();
    assert!(texts.iter().any(|t| t.contains("modify(")), "{texts:?}");
}

/// An entry of an `expanded` menu with its own `pos=` is among the rows of the menu around it.
#[test]
fn dragging_beside_an_entry_that_is_drawn_elsewhere() {
    let src = "item(title='a' pos=top)\nmenu(title='m' expanded=true) {\n\titem(title='x' pos=bottom)\n\titem(title='y')\n}\n";
    let (_td, mut h) = start(src);
    click(&mut h, "m");
    let was = rows(&h, "Entries of m");
    assert!(was.contains(&"x".to_string()));
    let said = drag(&mut h, "a", "x", 0.8);
    assert!(!said.is_empty());
    // It is after `x` where that shows, wherever that is.
    let list = h.state().preview().tree.as_ref().unwrap();
    let titles: Vec<_> = list.root.iter().map(|n| n.title.as_str()).collect();
    let x = titles.iter().position(|t| *t == "x").expect("x shows");
    assert_eq!(titles.get(x + 1), Some(&"a"), "{titles:?} {}", text(&h));
}

#[test]
fn the_row_menu_has_every_action() {
    let (_td, mut h) = start(NESTED);
    column_row(&h, "m").click_secondary();
    h.run();
    assert!(is_selected(&h, "m"));
    for name in [
        "Cut Ctrl+X",
        "Copy Ctrl+C",
        "Paste Ctrl+V",
        "Duplicate Ctrl+D",
        "Move up Alt+Up",
        "Move down Alt+Down",
        "Delete Del",
    ] {
        assert!(h.query_by_label(name).is_some(), "{name}");
    }
    let has = |h: &H, what: &str| h.query_by_label_contains(what).is_some();
    assert!(has(&h, "Add after") && has(&h, "Add inside"));
    h.get_by_label("Duplicate Ctrl+D").click();
    h.run();
    settle(&mut h);
    assert_eq!(own_rows(&h), ["m", "m", "a"]);
    column_row(&h, "a").click_secondary();
    h.run();
    assert!(has(&h, "Add after") && !has(&h, "Add inside"));
    h.get_by_label("Delete Del").click();
    h.run();
    settle(&mut h);
    assert_eq!(own_rows(&h), ["m", "m"]);
}

#[test]
fn a_rebuild_keeps_the_path_or_closes_it_at_the_missing_entry() {
    let (td, mut h) = start(NESTED);
    for label in ["m", "n", "y"] {
        click(&mut h, label);
    }
    // Text above moves every place.
    let f = shell(&td);
    change_on_disk(&mut h, &f, &format!("// above\nitem(title='z')\n{NESTED}"));
    settle(&mut h);
    assert_eq!(columns(&h), [ROOT, "Entries of m", "Entries of n"]);
    assert!(is_selected(&h, "y"));

    // Another situation changes no place.
    let (_td, mut h2) = start("menu(title='m' type='*') { item(title='x') }\n");
    click(&mut h2, "m");
    click(&mut h2, "x");
    h2.state_mut().set_scenario("Folder");
    h2.run();
    assert_eq!(columns(&h2), [ROOT, "Entries of m"]);
    assert!(is_selected(&h2, "x"));

    // `n` goes, and `y` with it.
    let without =
        "// above\nitem(title='z')\nmenu(title='m') {\n\titem(title='b')\n}\nitem(title='a')\n";
    change_on_disk(&mut h, &f, without);
    settle(&mut h);
    let open = columns(&h);
    assert_eq!(open[..2], [ROOT, "Entries of m"]);
    assert_eq!(open.len(), 2);
    assert_eq!(selected(&mut h), None);
    let on = h.query_all_by_role(Role::ListBoxOption);
    let on = on.filter(|n| n.accesskit_node().is_selected() == Some(true));
    assert_eq!(on.count(), 0, "no other entry took its place");
}

/// With nothing of the columns selected the path follows the edits by itself.
#[test]
fn a_path_without_a_selected_row_follows_the_text() {
    let (td, mut h) = start("menu(title='m') {\n\titem(title='x')\n\timport 'q.nss'\n}\n");
    let f = shell(&td);
    click(&mut h, "m");
    select_at(&mut h, &f, "import");
    assert_eq!(h.state().tab(), Tab::Menu);
    let start = |h: &H| match &h.state().column_path[..] {
        [RowKey::Own { source, .. }] => u32::from(source.range.start()),
        path => panic!("{path:?}"),
    };
    assert_eq!(start(&h), 0);
    let above = "item(title='z')\n";
    let grown = format!("{above}{}", text(&h));
    change_on_disk(&mut h, &f, &grown);
    settle(&mut h);
    assert_eq!(columns(&h), [ROOT, "Entries of m"]);
    assert_eq!(start(&h), above.len() as u32);
}

/// Windows' entry is not in the other menu: nothing else is selected for it.
#[test]
fn a_windows_entry_that_is_gone_is_not_selected() {
    let (_td, mut h) = start("item(title='a' type='*')\n");
    click(&mut h, "Cut, Windows");
    h.state_mut().set_scenario("Taskbar");
    h.run();
    h.get_by_label("'Cut' isn't in this menu");
    assert!(!is_selected(&h, "a"));
}

#[test]
fn a_narrow_window_shows_one_column_with_back() {
    let (_td, mut h) = start(NESTED);
    h.set_size(vec2(640.0, 400.0));
    h.run();
    assert_eq!(columns(&h), [ROOT]);
    assert!(h.query_by_label("Details panel").is_none());
    click(&mut h, "m");
    assert_eq!(columns(&h), ["Entries of m"]);
    click(&mut h, "n");
    assert_eq!(columns(&h), ["Entries of n"]);
    // Its details take the place of the list.
    click(&mut h, "x");
    assert!(h.query_by_label("Columns").is_none());
    assert_eq!(h.get_by_label("title value").value().as_deref(), Some("x"));
    h.get_by_label("Back to n").click();
    h.run();
    assert_eq!(columns(&h), ["Entries of n"]);
    assert!(is_selected(&h, "x") && has_focus(&column_row(&h, "x")));
    // The submenu's own details.
    h.get_by_label("Details of n").click();
    h.run();
    assert_eq!(h.get_by_label("title value").value().as_deref(), Some("n"));
    press(&mut h, Key::Escape);
    assert_eq!(columns(&h), ["Entries of n"]);
    // Where they were opened from: `n`'s own row is in the column before.
    assert!(has_focus(&h.get_by_label("Details of n")));
    press(&mut h, Key::Enter);
    assert!(h.query_by_label("Columns").is_none());
    press(&mut h, Key::Escape);
    h.get_by_label("Back to m").click();
    h.run();
    assert_eq!(columns(&h), ["Entries of m"]);
    assert!(is_selected(&h, "n"));
    h.get_by_label("Back to Right-click menu").click();
    h.run();
    assert_eq!(columns(&h), [ROOT]);
    assert!(h.query_by_label_contains("Back to").is_none());

    // With the keyboard: the arrows only pass over a submenu.
    press(&mut h, Key::ArrowDown);
    press(&mut h, Key::ArrowUp);
    assert_eq!(columns(&h), [ROOT]);
    assert!(is_selected(&h, "m"));
    press(&mut h, Key::ArrowRight);
    assert_eq!(columns(&h), ["Entries of m"]);
    press(&mut h, Key::ArrowLeft);
    assert_eq!(columns(&h), [ROOT]);
    press(&mut h, Key::Enter);
    assert_eq!(h.get_by_label("title value").value().as_deref(), Some("m"));

    // Wide again: the column of what is selected is beside it.
    h.set_size(vec2(1280.0, 800.0));
    h.run();
    assert_eq!(columns(&h), [ROOT, "Entries of m"]);
}

/// Its row is in the column before, but what is pasted goes into the one that shows.
#[test]
fn a_paste_goes_into_the_opened_empty_submenu() {
    for width in [1280.0, 640.0] {
        let (_td, mut h) = start("menu(title='m') {\n}\nitem(title='a')\n");
        h.set_size(vec2(width, 400.0));
        h.run();
        click(&mut h, "m, not shown here");
        assert_eq!(columns(&h).last().unwrap(), "Entries of m");
        send(&mut h, Event::Paste("item(title='p')".into()));
        settle(&mut h);
        assert_eq!(rows(&h, "Entries of m"), ["p"], "{width}");
        let menu = text(&h);
        assert!(menu.find("title='p'") < menu.find('}'), "{menu}");
    }
    // The rest acts on the row itself, which is not there.
    let (_td, mut h) = start("menu(title='m') {\n}\nitem(title='a')\n");
    h.set_size(vec2(640.0, 400.0));
    h.run();
    click(&mut h, "m, not shown here");
    let before = text(&h);
    for (name, event) in entry_keys() {
        if name == "Ctrl+V" || name == "Ctrl+C" {
            continue;
        }
        send(&mut h, event);
        assert_eq!(text(&h), before, "{name}");
        assert!(status_text(&h).contains("not in sight"), "{name}");
    }
}

/// 200 % zoom of the size the window opens in.
#[test]
fn everything_fits_in_a_small_window() {
    let (_td, mut h) = start(NESTED);
    h.set_size(vec2(640.0, 400.0));
    h.run();
    click(&mut h, "m");
    let window = h.ctx.content_rect();
    for label in ["Back to Right-click menu", "Details of m", "Add to m"] {
        let at = h.get_by_label(label).rect();
        assert!(window.contains_rect(at), "{label}: {at:?}");
    }
    assert!(window.contains_rect(column_row(&h, "b").rect()));
}

/// The same file twice gives its entries twice: the one that was clicked is the selected one.
#[test]
fn a_file_imported_twice_has_two_rows() {
    let (_td, mut h) = start_with(&[
        ("shell.nss", "import 'x.nss'\nimport 'x.nss'\n"),
        ("x.nss", "item(title='x')\n"),
    ]);
    let on = |h: &H| -> Vec<bool> {
        let rows = h.get_by_label("Columns").query_all_by_label("x");
        rows.map(|r| r.accesskit_node().is_selected() == Some(true))
            .collect()
    };
    h.get_by_label("Columns")
        .query_all_by_label("x")
        .next_back()
        .unwrap()
        .click();
    h.run();
    assert_eq!(on(&h), [false, true]);
    h.state_mut().set_scenario("Folder");
    h.run();
    assert_eq!(on(&h), [false, true]);
}

/// A file with errors is listed as it last was; its rows can't be told apart in the text now.
#[test]
fn a_file_with_errors_says_so() {
    let (td, mut h) = start("item(title='a')\nitem(title='b')\n");
    change_on_disk(&mut h, &shell(&td), "item(title='q'\nitem(title='b')\n");
    settle(&mut h);
    assert_eq!(own_rows(&h), ["a", "b"]);
    column_row(&h, "a").click();
    h.run();
    assert!(status_text(&h).contains("has errors"));
    assert!(h.state().selection().is_none());
}

const HAS_ERRORS: &str = "shell.nss has errors; the menu shows its last good version";

/// The rows are of the last good text: where they were, another entry may be now.
#[test]
fn rows_of_a_file_with_errors_act_on_nothing() {
    for part in ["Columns", "Menu preview"] {
        for row in ["a", "b"] {
            for action in [
                "Delete Del",
                "Cut Ctrl+X",
                "Duplicate Ctrl+D",
                "Move down Alt+Down",
            ] {
                let what = format!("{action} of {row} in {part}");
                let (td, mut h) = start("item(title='a')\nitem(title='b')\n");
                // Two entries at the places of the old ones, and the error after them.
                let broken = "item(title='x')\nitem(title='y')\nitem(title='q'\n";
                change_on_disk(&mut h, &shell(&td), broken);
                settle(&mut h);
                region(&mut h, part).get_by_label(row).scroll_to_me();
                h.run();
                region(&mut h, part).get_by_label(row).click_secondary();
                h.run();
                assert!(h.state().selection().is_none(), "{what}");
                h.get_by_label(action).click();
                h.run();
                assert_eq!(text(&h), broken, "{what}");
                assert!(h.state().selection().is_none(), "{what}");
                assert!(
                    status_text(&h).contains(HAS_ERRORS),
                    "{what}: {}",
                    status_text(&h)
                );
            }
        }
    }
}

/// A row that doesn't show is dragged as in the text, but its place is of the last good one, too.
#[test]
fn a_hidden_row_of_a_file_with_errors_is_not_dragged() {
    let good = "item(title='gone' type='taskbar')\nitem(title='away' type='taskbar')\n";
    let broken =
        "item(title='kept' type='desktop')\nitem(title='last' type='desktop')\nitem(title='q'\n";
    let (td, mut h) = start(good);
    change_on_disk(&mut h, &shell(&td), broken);
    settle(&mut h);
    let said = drag(&mut h, "gone, not shown here", "away, not shown here", 0.8);
    assert_eq!((text(&h).as_str(), said.as_str()), (broken, ""));
    assert!(status_text(&h).contains(HAS_ERRORS), "{}", status_text(&h));

    // Nor is another one dropped beside it.
    let other = "item(title='other' type='taskbar')\n";
    let shown = format!("import 'x.nss'\n{good}");
    let (td, mut h) = start_with(&[("shell.nss", &shown), ("x.nss", other)]);
    let broken = format!("import 'x.nss'\n{broken}");
    change_on_disk(&mut h, &shell(&td), &broken);
    settle(&mut h);
    drag(&mut h, "other, not shown here", "away, not shown here", 0.8);
    assert_eq!(text(&h), broken);
    assert!(status_text(&h).contains(HAS_ERRORS), "{}", status_text(&h));
}

/// Its entries can't be selected, but looking into its submenus and out again works.
#[test]
fn the_submenus_of_a_file_with_errors_open_and_close() {
    let (td, mut h) = start(NESTED);
    let broken = format!("{NESTED}item(title='q'\n");
    change_on_disk(&mut h, &shell(&td), &broken);
    settle(&mut h);
    click(&mut h, "m");
    assert_eq!(columns(&h), [ROOT, "Entries of m"]);
    click(&mut h, "n");
    assert_eq!(columns(&h), [ROOT, "Entries of m", "Entries of n"]);
    assert!(h.state().selection().is_none());

    h.set_size(vec2(640.0, 400.0));
    h.run();
    assert_eq!(columns(&h), ["Entries of n"]);
    // There are no details to show.
    h.get_by_label("Details of n").click();
    h.run();
    assert_eq!(columns(&h), ["Entries of n"]);
    assert!(status_text(&h).contains("has errors"));
    h.get_by_label("Back to m").click();
    h.run();
    assert_eq!(columns(&h), ["Entries of m"]);
    press(&mut h, Key::ArrowLeft);
    assert_eq!(columns(&h), [ROOT]);
    press(&mut h, Key::ArrowRight);
    assert_eq!(columns(&h), ["Entries of m"]);
    click(&mut h, "n");
    assert_eq!(columns(&h), ["Entries of n"]);
    click(&mut h, "x");
    assert_eq!(columns(&h), ["Entries of n"]);
    assert!(h.state().selection().is_none());
}

/// Nothing is selected meanwhile, and the open submenu stays so.
#[test]
fn a_submenu_that_cannot_be_selected_stays_open() {
    let x = "menu(title='m' type='*') { item(title='i') }\n";
    let files = [
        ("shell.nss", "item(title='a' type='*')\nimport 'x.nss'\n"),
        ("x.nss", x),
    ];
    let (td, mut h) = start_with(&files);
    click(&mut h, "a");
    change_on_disk(
        &mut h,
        &td.path().join("x.nss"),
        &format!("{x}item(title='q'\n"),
    );
    settle(&mut h);
    click(&mut h, "m");
    for scenario in ["Folder", "File"] {
        h.state_mut().set_scenario(scenario);
        h.run();
        assert_eq!(columns(&h), [ROOT, "Entries of m"], "{scenario}");
        assert!(h.state().selection().is_none());
        assert!(!is_selected(&h, "a") && !is_selected(&h, "m"));
    }
}

#[test]
fn enter_and_escape_work_on_a_separator() {
    // To its condition, and back.
    let (_td, mut h) = start("item(title='a')\nseparator\nitem(title='b')\n");
    click(&mut h, "separator");
    press(&mut h, Key::Enter);
    assert!(h.ctx.text_edit_focused());
    press(&mut h, Key::Escape);
    assert!(has_focus(&column_row(&h, "separator")));
    press(&mut h, Key::ArrowDown);
    assert!(is_selected(&h, "b"));

    let (_td, mut h) = start("item(title='a')\nseparator(where=sel.count>0)\nitem(title='b')\n");
    let row = "separator, only sometimes";
    click(&mut h, row);
    press(&mut h, Key::Enter);
    assert!(h.ctx.text_edit_focused());
    press(&mut h, Key::Escape);
    assert!(has_focus(&column_row(&h, row)));
}

/// The lines drawn in the row `label`.
fn lines(h: &H, label: &str) -> Vec<Stroke> {
    let at = column_row(h, label).rect();
    let shapes = h.output().shapes.iter();
    let lines = shapes.filter_map(|s| match &s.shape {
        Shape::LineSegment { points, stroke } if points.iter().all(|p| at.contains(*p)) => {
            Some(*stroke)
        }
        _ => None,
    });
    lines.collect()
}

/// The user's own can be told from those of Windows, and one that doesn't show from both.
#[test]
fn separators_show_whose_they_are() {
    for look in [Look::Light, Look::Dark] {
        let src = "item(title='a')\nseparator\nitem(title='b')\nseparator(type='taskbar')\nitem(title='c')\n";
        let (_td, mut h) = start(src);
        h.state_mut().set_look(look);
        h.run();
        // It has 3:1 (see the tests of `style`).
        let clear = h.ctx.global_style().visuals.widgets.inactive.bg_stroke;
        assert_eq!(lines(&h, "separator"), [clear]);
        let hidden = lines(&h, "separator, not shown here");
        assert!(hidden.len() > 5, "dashes: {hidden:?}");
        assert!(hidden.iter().all(|s| *s == clear));
        let first = h.query_all_by_label("separator, Windows").next().unwrap();
        let at = first.rect();
        assert!(!h.output().shapes.iter().any(|s| matches!(&s.shape,
            Shape::LineSegment { points, stroke } if at.contains(points[0]) && *stroke == clear)));
    }
}

/// The texts drawn in the row `label`, from the left.
fn texts(h: &H, label: &str) -> Vec<String> {
    let at = column_row(h, label).rect();
    let shapes = h.output().shapes.iter();
    let mut texts: Vec<_> = shapes
        .filter_map(|s| match &s.shape {
            Shape::Text(t) if at.contains(t.pos) => Some((t.pos.x, t.galley.text().to_string())),
            _ => None,
        })
        .collect();
    texts.sort_by(|a, b| a.0.total_cmp(&b.0));
    texts.into_iter().map(|(_, t)| t).collect()
}

/// The muted colour alone would not tell it from Windows' entries.
#[test]
fn a_row_that_does_not_show_says_so() {
    let (_td, h) = start("item(title='a' type='taskbar')\nremove(find='cut')\n");
    assert_eq!(texts(&h, "a, not shown here"), ["a", "Not shown"]);
    assert_eq!(
        texts(&h, "Cut, Windows, not shown here"),
        ["Cut", "Not shown"]
    );
    assert_eq!(texts(&h, "Copy, Windows"), ["Copy", "Windows"]);
}

/// The keys for the selected entry, as the window gets them.
fn entry_keys() -> Vec<(&'static str, Event)> {
    let key = |modifiers, key| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    vec![
        ("Del", key(Modifiers::NONE, Key::Delete)),
        ("Ctrl+X", Event::Cut),
        ("Ctrl+C", Event::Copy),
        ("Ctrl+V", Event::Paste("item(title='p')".into())),
        ("Ctrl+D", key(Modifiers::COMMAND, Key::D)),
        ("Alt+Down", key(Modifiers::ALT, Key::ArrowDown)),
    ]
}

fn send(h: &mut H, event: Event) {
    let modifiers = match &event {
        Event::Key { modifiers, .. } => *modifiers,
        _ => Modifiers::NONE,
    };
    h.event_modifiers(event, modifiers);
    h.step();
    h.step();
}

/// The keyboard is on a row that can't be selected: what was selected before is not meant.
#[test]
fn keys_on_a_row_that_cannot_be_selected_do_nothing() {
    let x = "menu(title='m') { item(title='i') }\n";
    let good = "item(title='a')\nimport 'x.nss'\nitem(title='z')\n";
    for size in [vec2(1280.0, 800.0), vec2(640.0, 400.0)] {
        for (name, event) in entry_keys() {
            let (td, mut h) = start_with(&[("shell.nss", good), ("x.nss", x)]);
            h.set_size(size);
            h.run();
            let file = td.path().join("x.nss");
            let broken = format!("{x}item(title='q'\n");
            change_on_disk(&mut h, &file, &broken);
            settle(&mut h);
            column_row(&h, "m").focus();
            h.run();
            press(&mut h, Key::ArrowUp);
            assert_eq!(selected(&mut h).as_deref(), Some("item(title='a')"));
            press(&mut h, Key::ArrowDown);
            assert!(has_focus(&column_row(&h, "m")));
            assert!(h.state().selection().is_none(), "{name}");
            if size.x > 900.0 {
                let details = h.get_by_label("Details panel");
                assert!(
                    details
                        .query_by_label_contains("x.nss has errors")
                        .is_some()
                );
                assert!(h.query_by_label("title value").is_none());
            }
            send(&mut h, event);
            assert_eq!(text(&h), good, "{name} at {size:?}");
            let ws = h.state().workspace().unwrap();
            assert_eq!(ws.doc(&file).unwrap().text(), broken, "{name}");
            let status = status_text(&h);
            assert!(status.contains("x.nss has errors"), "{name}: {status}");
        }
    }
}

/// Until the build has seen an edit its rows can't be selected. The one with the focus is then.
#[test]
fn a_row_reached_right_after_an_edit_is_selected_with_the_next_build() {
    for size in [vec2(1280.0, 800.0), vec2(640.0, 400.0)] {
        let (_td, mut h) = start("item(title='a')\nitem(title='b')\nitem(title='c')\n");
        h.set_size(size);
        h.run();
        column_row(&h, "b").focus();
        h.run();
        press(&mut h, Key::ArrowUp);
        assert!(is_selected(&h, "a"));
        let keys = entry_keys();
        let key = |name| keys.iter().find(|k| k.0 == name).unwrap().1.clone();
        hold_refresh(&mut h);
        send(&mut h, key("Ctrl+D"));
        h.key_press(Key::ArrowDown);
        h.step();
        let twice = text(&h);
        assert_eq!(twice.matches("'a'").count(), 2);
        send(&mut h, key("Del"));
        assert!(h.state().workspace().unwrap().refresh_pending());
        assert_eq!(text(&h), twice);
        assert!(status_text(&h).contains("The file changed"));

        resume_refresh(&mut h);
        settle(&mut h);
        assert!(is_selected(&h, "b") && has_focus(&column_row(&h, "b")));
        assert_eq!(selected(&mut h).as_deref(), Some("item(title='b')"));
        send(&mut h, key("Del"));
        let without = "item(title='a')\nitem(title='a')\nitem(title='c')\n";
        assert_eq!(text(&h), without, "{size:?}");
    }
}

/// Tab goes over the rows without selecting them; a key is for the one it stopped at.
#[test]
fn keys_act_on_the_row_with_the_focus() {
    let del = || entry_keys().remove(0).1;
    let (_td, mut h) = start(NESTED);
    click(&mut h, "m");
    click(&mut h, "b");
    column_row(&h, "m").focus();
    h.run();
    assert!(is_selected(&h, "b"));
    send(&mut h, del());
    assert_eq!(text(&h), "item(title='a')\n");

    // A right-click takes the focus along, too.
    let (_td, mut h) = start("item(title='a')\nitem(title='b')\n");
    click(&mut h, "a");
    column_row(&h, "b").click_secondary();
    h.run();
    press(&mut h, Key::Escape);
    assert!(has_focus(&column_row(&h, "b")));
    send(&mut h, del());
    assert_eq!(text(&h), "item(title='a')\n");
}

/// The same key again before the build has seen the first: it is for the same entry.
#[test]
fn a_key_pressed_twice_moves_twice() {
    let (_td, mut h) = start("item(title='a')\nitem(title='b')\nitem(title='c')\n");
    click(&mut h, "a");
    // On a busy machine the two keys take longer than the build waits.
    let wait = |h: &mut H, delay: Duration| {
        let ws = h.state_mut().workspace_mut().unwrap();
        ws.set_refresh_delay(delay);
    };
    let usual = h.state().workspace().unwrap().refresh_delay();
    wait(&mut h, Duration::MAX);
    for _ in 0..2 {
        send(&mut h, entry_keys().pop().unwrap().1);
    }
    assert!(h.state().workspace().unwrap().refresh_pending());
    wait(&mut h, usual);
    let moved = "item(title='b')\nitem(title='c')\nitem(title='a')\n";
    assert_eq!(text(&h), moved);
    settle(&mut h);
    assert!(is_selected(&h, "a") && has_focus(&column_row(&h, "a")));
}

/// The menus with these actions say why they do nothing.
#[test]
fn the_edit_menu_has_nothing_for_a_row_that_cannot_be_selected() {
    let x = "menu(title='m') { item(title='i') }\n";
    let good = "item(title='a')\nimport 'x.nss'\n";
    let (td, mut h) = start_with(&[("shell.nss", good), ("x.nss", x)]);
    let file = td.path().join("x.nss");
    change_on_disk(&mut h, &file, &format!("{x}item(title='q'\n"));
    settle(&mut h);
    click(&mut h, "a");
    click(&mut h, "m");
    open_more(&mut h, &["Edit"]);
    for name in [
        "Cut entry",
        "Paste entry",
        "Duplicate entry",
        "Delete entry",
    ] {
        let entry = h.get_by_label_contains(name);
        assert!(entry.accesskit_node().is_disabled(), "{name}");
    }
}

fn caret_at(h: &mut H, file: &Path, byte: usize) {
    open_tab(h, Tab::Text);
    h.state_mut().open_file(file);
    h.state_mut().set_cursor_byte(byte);
    h.run();
    assert_eq!(h.state().cursor_byte(), Some(byte));
}

/// The caret went to an entry the build can't show yet: the row from before is not it.
#[test]
fn a_row_from_before_the_caret_moved_is_not_the_selection() {
    let good = "item(title='a')\nitem(title='b')\n";
    for size in [vec2(1280.0, 800.0), vec2(640.0, 400.0)] {
        for (name, event) in entry_keys() {
            let (td, mut h) = start(good);
            h.set_size(size);
            h.run();
            let file = td.path().join("shell.nss");
            column_row(&h, "b").focus();
            h.run();
            press(&mut h, Key::ArrowUp);
            assert!(is_selected(&h, "a"));
            let broken = format!("{good}item(title='q'\n");
            change_on_disk(&mut h, &file, &broken);
            settle(&mut h);
            let stale = h.state().workspace().unwrap().stale_files();
            assert_eq!(stale.len(), 1);
            assert!(is_selected(&h, "a"));
            caret_at(&mut h, &file, good.find("title='b'").unwrap());
            let at_b = h.state().selection().unwrap().range.start();
            assert_eq!(usize::from(at_b), good.find("item(title='b'").unwrap());

            open_tab(&mut h, Tab::Menu);
            assert!(!is_selected(&h, "a"), "{name}");
            column_row(&h, "a").focus();
            h.run();
            send(&mut h, event);
            assert_eq!(text(&h), broken, "{name} at {size:?}");
            assert!(h.state().selection().is_none(), "{name}");
            let status = status_text(&h);
            assert!(status.contains("shell.nss has errors"), "{name}: {status}");
        }
    }
}

/// A row that could not be selected in the columns is not wanted any more in the text.
#[test]
fn the_caret_stays_where_it_is_when_a_file_has_no_errors_any_more() {
    let good = "item(title='a')\n\n\nimport 'x.nss'\n";
    let x = "menu(title='m') { item(title='i') }\n\n\n";
    let line = "item(title='q'\n";
    for in_other in [false, true] {
        let (td, mut h) = start_with(&[("shell.nss", good), ("x.nss", x)]);
        let file = td.path().join("x.nss");
        change_on_disk(&mut h, &file, &format!("{x}{line}"));
        settle(&mut h);
        click(&mut h, "m");
        assert!(h.state().selection().is_none());
        let (shown, blank) = match in_other {
            true => (td.path().join("shell.nss"), good.find("\n\n").unwrap() + 1),
            false => (file.clone(), x.find("\n\n").unwrap() + 1),
        };
        caret_at(&mut h, &shown, blank);
        if in_other {
            change_on_disk(&mut h, &file, x);
        } else {
            let faulty = TextSize::of(x);
            let edit = nss_model::edit::TextEdit {
                range: rowan::TextRange::at(faulty, TextSize::of(line)),
                insert: String::new(),
            };
            let kind = nss_editor::document::EditKind::Typing;
            let app = h.state_mut();
            app.edit_file(&file, kind, |_| vec![edit]).unwrap();
        }
        settle(&mut h);
        settle(&mut h);
        assert!(h.state().workspace().unwrap().stale_files().is_empty());
        let app = h.state();
        assert!(app.active().unwrap().ends_with(shown.file_name().unwrap()));
        assert_eq!(app.cursor_byte(), Some(blank), "other file: {in_other}");
        assert!(app.selection().is_none(), "other file: {in_other}");

        open_tab(&mut h, Tab::Menu);
        assert!(!is_selected(&h, "m"));
        assert!(!status_text(&h).contains("has errors"));
        assert!(h.query_by_label_contains("has errors").is_none());
    }
}
