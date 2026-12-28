//! The inspector forms: every field of the selected entry as unset, a flag, a value or an
//! expression, edited as minimal text edits with undo, and looking never edits.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{Event, Key, Modifiers, PointerButton, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::Selection;
use nss_model::ast::{HasProps, PropValue};
use nss_model::imports::import_lines;
use nss_model::locate::entry_at;
use nss_model::outline::OutlineNode;
use nss_model::project::SourceFile;
use nss_model::{Entry, Root};
use rowan::TextSize;

fn file(td: &tempfile::TempDir, name: &str) -> PathBuf {
    td.path().join("imports").join(name)
}

fn text_of(harness: &H, path: &Path) -> String {
    harness
        .state()
        .workspace()
        .unwrap()
        .doc(path)
        .unwrap()
        .text()
        .to_string()
}

/// Selects the entry starting at the first occurrence of `needle` in `path`.
fn select_at(harness: &mut H, path: &Path, needle: &str) {
    let app = harness.state_mut();
    let doc = app.workspace_mut().unwrap().doc_mut(path).unwrap();
    let at = doc
        .text()
        .find(needle)
        .unwrap_or_else(|| panic!("{needle}"));
    let offset = TextSize::new(u32::try_from(at).unwrap());
    let entry = entry_at(&doc.parsed().root, offset).unwrap();
    assert_eq!(entry.syntax().text_range().start(), offset, "{needle}");
    let range = entry.syntax().text_range();
    app.select(Selection {
        file: path.to_path_buf(),
        range,
    });
    harness.run();
}

/// The entry starting at the first occurrence of `needle` in `text`.
fn entry_in(text: &str, needle: &str) -> Entry {
    let (root, _) = Root::parse(text);
    let at = TextSize::new(u32::try_from(text.find(needle).expect(needle)).unwrap());
    entry_at(&root, at).unwrap()
}

/// Scrolls the control `label` of the field row `row` into view, then clicks it.
fn click_in_row(harness: &mut H, row: &str, label: &str) {
    harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label(label)
        .scroll_to_me();
    harness.run();
    harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label(label)
        .click();
    harness.run();
}

fn type_in_row(harness: &mut H, row: &str, field: &str, text: &str) {
    let inspector = harness.get_by_label("Details panel");
    let node = inspector.get_by_label(row).get_by_label(field);
    node.scroll_to_me();
    harness.run();
    harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label(field)
        .focus();
    harness.run();
    harness
        .get_by_label("Details panel")
        .get_by_label(row)
        .get_by_label(field)
        .type_text(text);
    harness.run();
}

fn file_scenario() -> (tempfile::TempDir, H) {
    let (td, mut harness) = fixture();
    harness.state_mut().set_scenario("File");
    harness.run();
    (td, harness)
}

/// Waits out the workspace refresh (and the preview rebuild after it).
fn settle(harness: &mut H) {
    std::thread::sleep(Duration::from_millis(200));
    harness.run();
}

fn all_nodes(nodes: &[OutlineNode], out: &mut Vec<OutlineNode>) {
    for n in nodes {
        out.push(n.clone());
        all_nodes(&n.children, out);
    }
}

#[test]
fn inspecting_never_edits() {
    let (_td, mut harness) = file_scenario();
    let outline = harness.state().workspace().unwrap().outline().clone();
    let mut nodes = Vec::new();
    for group in [
        &outline.menus,
        &outline.rules,
        &outline.variables,
        &outline.images,
        &outline.theme,
        &outline.settings,
    ] {
        all_nodes(group, &mut nodes);
    }
    assert!(nodes.len() > 50, "{}", nodes.len());
    let mut selections: Vec<Selection> = nodes
        .iter()
        .map(|n| Selection {
            file: n.file.clone(),
            range: n.range,
        })
        .collect();
    // Imports are not in the project outline: every enabled one of every file.
    let files: Vec<PathBuf> = harness
        .state()
        .workspace()
        .unwrap()
        .files()
        .map(Path::to_path_buf)
        .collect();
    let mut imports = 0;
    for file in files {
        let root = harness
            .state_mut()
            .workspace_mut()
            .unwrap()
            .parsed(&file)
            .unwrap();
        for line in import_lines(&root).into_iter().filter(|l| l.enabled) {
            imports += 1;
            selections.push(Selection {
                file: file.clone(),
                range: line.range,
            });
        }
    }
    assert!(imports > 5, "{imports}");
    for sel in selections {
        harness.state_mut().select(sel);
        harness.run();
    }
    let ws = harness.state().workspace().unwrap();
    for path in ws.files() {
        let doc = ws.doc(path).unwrap();
        let disk = SourceFile::load(path).unwrap().text;
        assert_eq!(doc.text(), disk, "{}", path.display());
        assert!(!doc.is_dirty(), "{}", path.display());
        assert!(!doc.can_undo(), "{}", path.display());
    }
}

#[test]
fn edit_title_keeps_quotes() {
    let (td, mut harness) = file_scenario();
    let path = develop(&td);
    select_at(
        &mut harness,
        &path,
        "menu(mode=\"multiple\" title='&Develop'",
    );
    type_in_row(&mut harness, "title", "title value", "Tools");
    let text = text_of(&harness, &path);
    assert!(
        text.contains("title='&DevelopTools' sep=sep.bottom"),
        "{text}"
    );
    settle(&mut harness);
    assert!(
        region(&mut harness, "Menu preview")
            .query_by_label("DevelopTools")
            .is_some()
    );
    // The selection stays on the menu, and one undo step takes the typing back.
    let (_, entry) = harness.state_mut().current_entry().unwrap();
    assert!(
        entry
            .syntax()
            .text()
            .to_string()
            .starts_with("menu(mode=\"multiple\" title='&DevelopTools'")
    );
    let ws = harness.state_mut().workspace_mut().unwrap();
    let doc = ws.doc_mut(&path).unwrap();
    assert!(doc.undo());
    assert!(!doc.is_dirty());
}

#[test]
fn undo_while_typing_shows_the_undone_value() {
    let (td, mut harness) = file_scenario();
    let path = develop(&td);
    let before = text_of(&harness, &path);
    select_at(
        &mut harness,
        &path,
        "menu(mode=\"multiple\" title='&Develop'",
    );
    type_in_row(&mut harness, "title", "title value", "Tools");
    harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    harness.run();
    assert_eq!(text_of(&harness, &path), before);
    // The focused field drops its draft for the text as it now is.
    let value = harness
        .get_by_label("Details panel")
        .get_by_label("title")
        .get_by_label("title value")
        .value();
    assert_eq!(value.as_deref(), Some("&Develop"));
}

#[test]
fn form_edit_keeps_selection_with_cursor_elsewhere() {
    let (td, mut harness) = file_scenario();
    let path = develop(&td);
    open_develop(&mut harness);
    // The caret rests in the Develop menu's body, just before the `editors` submenu: the
    // selection is derived from it.
    let child = active_text(&harness)
        .find("menu(mode=\"single\" title='editors'")
        .unwrap();
    harness.state_mut().set_cursor_byte(child - 1);
    harness.run();
    let (_, entry) = harness.state_mut().current_entry().unwrap();
    assert!(entry.syntax().text().to_string().contains("&Develop"));
    // Removing `sep=sep.bottom` moves the text under the caret's old offset.
    click_in_row(&mut harness, "sep", "Clear Separator");
    assert!(!text_of(&harness, &path).contains("sep=sep.bottom"));
    settle(&mut harness);
    // Back in the editor (e.g. by keyboard), the caret is where the text it was in went.
    harness.get_by_role(Role::MultilineTextInput).focus();
    harness.run();
    settle(&mut harness);
    let (_, entry) = harness.state_mut().current_entry().unwrap();
    let selected = entry.syntax().text().to_string();
    assert!(
        selected.starts_with("menu(mode=\"multiple\" title='&Develop'"),
        "{selected}"
    );
    let caret = harness.state().cursor_byte().unwrap();
    assert_eq!(
        caret,
        active_text(&harness).find("menu(mode=\"single\"").unwrap() - 1
    );
}

#[test]
fn clear_and_flag() {
    let (td, mut harness) = file_scenario();
    let path = develop(&td);
    select_at(
        &mut harness,
        &path,
        "menu(mode=\"multiple\" title='&Develop'",
    );
    click_in_row(&mut harness, "sep", "Clear Separator");
    let text = text_of(&harness, &path);
    assert!(
        text.contains("menu(mode=\"multiple\" title='&Develop' image=\\uE26E){"),
        "{text}"
    );

    select_at(
        &mut harness,
        &path,
        "item(mode=\"single\" type='file|dir|back.dir|drive'",
    );
    add_property(&mut harness, "Run as admin, Command", "");
    click_in_row(&mut harness, "admin", "Other ways to write Run as admin");
    harness.get_by_label("The word admin").click();
    harness.run();
    let text = text_of(&harness, &path);
    let Entry::Item(item) = entry_in(&text, "item(mode=\"single\" type='file|dir|back.dir|drive'")
    else {
        panic!("an item")
    };
    let admin = item.prop("admin").expect("admin written");
    assert_eq!(admin.value(), PropValue::Bare);
    assert!(!admin.has_assign());
    assert_eq!(admin.name_text(), "admin");
}

#[test]
fn expr_mode_is_kept() {
    let (td, mut harness) = file_scenario();
    let path = file(&td, "taskbar.nss");
    select_at(
        &mut harness,
        &path,
        "item(vis=key.shift() title=title.exit_explorer",
    );
    let inspector = harness.get_by_label("Details panel");
    let row = inspector.get_by_label("vis");
    let fx = row.get_by_label("Visibility as expression");
    assert_eq!(fx.accesskit_node().toggled(), Some(Toggled::True));
    // It can't be switched off, and says why.
    assert!(fx.accesskit_node().is_disabled());
    assert_eq!(
        fx.accesskit_node().description().as_deref(),
        Some("this expression can't be shown as a value")
    );
    assert_eq!(
        row.get_by_label("vis value").value().as_deref(),
        Some("key.shift()")
    );
    // Clicking the disabled toggle changes nothing.
    let before = text_of(&harness, &path);
    click_in_row(&mut harness, "vis", "Visibility as expression");
    assert_eq!(text_of(&harness, &path), before);
}

#[test]
fn type_grid_writes_list() {
    let (td, mut harness) = file_scenario();
    let path = develop(&td);
    let needle = "item(mode=\"single\" type='file|dir|back.dir|drive'";
    select_at(&mut harness, &path, needle);
    harness.get_by_label("Other places").click();
    harness.run();
    click_in_row(&mut harness, "type", "usb");
    assert!(text_of(&harness, &path).contains("type='file|dir|back.dir|drive|usb'"));
    // A second click excludes, a third removes.
    click_in_row(&mut harness, "type", "file");
    assert!(text_of(&harness, &path).contains("type='~file|dir|back.dir|drive|usb'"));
    click_in_row(&mut harness, "type", "file");
    assert!(text_of(&harness, &path).contains("type='dir|back.dir|drive|usb'"));
}

#[test]
fn a_new_build_moves_nothing_from_under_a_pointer_that_clicks() {
    let (td, mut harness) = file_scenario();
    let path = develop(&td);
    let needle = "item(mode=\"single\" type='file|dir|back.dir|drive'";
    select_at(&mut harness, &path, needle);
    harness.get_by_label("Other places").click();
    harness.run();
    let file = |h: &H| {
        let row = h.get_by_label("Details panel").get_by_label("type");
        row.get_by_label("file").rect().left_top()
    };
    click_in_row(&mut harness, "type", "file");
    let before = file(&harness);
    let at = before + vec2(10.0, 10.0);
    settle(&mut harness);
    // The entry is out of the menu now. Its picture above the form goes when the pointer does.
    assert_eq!(file(&harness), before);
    click_as_refresh_comes(&mut harness, at, false);
    assert!(text_of(&harness, &path).contains("type='dir|back.dir|drive'"));
    assert_eq!(file(&harness), before);
    harness.hover_at(at - vec2(300.0, 0.0));
    harness.run();
    assert!(file(&harness).y < before.y - 100.0);
}

/// After a tap there is no pointer until the next one.
#[test]
fn a_new_build_moves_nothing_between_two_taps() {
    let (td, mut harness) = file_scenario();
    let path = develop(&td);
    let needle = "item(mode=\"single\" type='file|dir|back.dir|drive'";
    select_at(&mut harness, &path, needle);
    harness.get_by_label("Other places").click();
    harness.run();
    let file = |h: &H| {
        let row = h.get_by_label("Details panel").get_by_label("type");
        row.get_by_label("file").rect().left_top()
    };
    let tap = |h: &mut H, at| {
        let button = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        h.event(Event::PointerMoved(at));
        h.event(button(true));
        h.step();
        h.event(button(false));
        h.event(Event::PointerGone);
        h.run();
    };
    let before = file(&harness);
    let at = before + vec2(10.0, 10.0);
    tap(&mut harness, at);
    assert!(text_of(&harness, &path).contains("type='~file|dir|back.dir|drive'"));
    settle(&mut harness);
    assert_eq!(file(&harness), before);
    tap(&mut harness, at);
    assert!(text_of(&harness, &path).contains("type='dir|back.dir|drive'"));
    assert_eq!(file(&harness), before);
    // A tap beside the form.
    let beside = eframe::egui::pos2(500.0, status_top(&harness) + 8.0);
    tap(&mut harness, beside);
    settle(&mut harness);
    assert!(file(&harness).y < before.y - 100.0);
}

#[test]
fn where_shows_evaluated() {
    let (td, mut harness) = file_scenario();
    let path = file(&td, "file-manage.nss");
    select_at(&mut harness, &path, "menu(where=sel.count>0");
    let inspector = harness.get_by_label("Details panel");
    assert!(
        inspector
            .query_by_label("True for the current right-click.")
            .is_some()
    );
    // Cached: further frames evaluate nothing.
    let count = harness.state().preview().field_evaluations();
    for _ in 0..5 {
        harness.step();
    }
    assert_eq!(harness.state().preview().field_evaluations(), count);
}

#[test]
fn alias_label_shown() {
    let (td, mut harness) = file_scenario();
    let path = file(&td, "file-manage.nss");
    select_at(&mut harness, &path, "menu(separator=\"after\"");
    let inspector = harness.get_by_label("Details panel");
    let row = inspector.get_by_label("sep");
    assert!(row.query_by_label("Separator").is_some());
    assert!(row.query_by_label("separator").is_some());
}

#[test]
fn modify_shows_subset() {
    let (td, mut harness) = file_scenario();
    let path = file(&td, "modify.nss");
    select_at(&mut harness, &path, "modify(find=\"unpin*\"");
    assert!(
        harness
            .get_by_label("Details panel")
            .query_by_label("find")
            .is_some()
    );
    harness.get_by_label("Add property").click();
    harness.run();
    harness
        .get_by_role_and_label(Role::ListBoxOption, "Command")
        .click();
    harness.run();
    let has = |label: &str| harness.query_by_label(label).is_some();
    assert!(has("Invoke, Command"));
    assert!(!has("Command, Command"));
    assert!(!has("Run as admin, Command"));
}

#[test]
fn variable_value_edits() {
    let (td, mut harness) = file_scenario();
    let path = file(&td, "terminal.nss");
    select_at(&mut harness, &path, "$has_admin=");
    type_in_row(&mut harness, "value", "value value", " or key.ctrl()");
    let text = text_of(&harness, &path);
    assert!(
        text.contains("$has_admin=key.shift() or key.rbutton() or key.ctrl()\n"),
        "{text}"
    );
}

fn selected_range(harness: &H) -> Option<rowan::TextRange> {
    harness.state().selection().map(|s| s.range)
}

fn undo(harness: &mut H, path: &Path) -> bool {
    let ws = harness.state_mut().workspace_mut().unwrap();
    ws.doc_mut(path).unwrap().undo()
}

#[test]
fn row_click_never_flickers_back_to_the_caret() {
    const VS_CODE: &str = "Open with VS Code";
    let (td, mut harness) = file_scenario();
    // Its row is far down, and only those in sight are drawn.
    harness.set_size(vec2(1200.0, 1600.0));
    let path = develop(&td);
    open_develop(&mut harness);
    // The caret sits in the Develop menu (X), which becomes the selection.
    let at = active_text(&harness).find("title='&Develop'").unwrap();
    harness.state_mut().set_cursor_byte(at);
    harness.run();
    let x = selected_range(&harness).unwrap();
    let y = entry_in(
        &text_of(&harness, &path),
        "item(mode=\"single\" type='file|dir|back.dir|drive'",
    )
    .syntax()
    .text_range();
    region(&mut harness, "Columns")
        .get_by_label(VS_CODE)
        .scroll_to_me();
    harness.run();
    assert_eq!(selected_range(&harness), Some(x));
    region(&mut harness, "Columns")
        .get_by_label(VS_CODE)
        .click();
    let mut seen = Vec::new();
    for _ in 0..10 {
        harness.step();
        seen.push(selected_range(&harness).unwrap());
    }
    let first_y = seen.iter().position(|r| *r == y).expect("Y selected");
    assert!(seen[..first_y].iter().all(|r| *r == x), "{seen:?}");
    assert!(seen[first_y..].iter().all(|r| *r == y), "{seen:?}");
}

#[test]
fn edit_in_text_selects_the_block() {
    let (_td, mut harness) = project(&[("shell.nss", b"item(title='x' args{ 'y' })\n")]);
    harness.state_mut().set_scenario("File");
    harness.run();
    let path = harness
        .state()
        .workspace()
        .unwrap()
        .root()
        .join("shell.nss");
    select_at(&mut harness, &path, "item(");
    let item = selected_range(&harness).unwrap();
    let text = text_of(&harness, &path);
    let start = text.find("{ 'y' }").unwrap();
    let block = rowan::TextRange::at(
        TextSize::new(u32::try_from(start).unwrap()),
        TextSize::of("{ 'y' }"),
    );
    harness
        .get_by_label("Details panel")
        .get_by_label("args")
        .get_by_label("Edit in text")
        .scroll_to_me();
    harness.run();
    harness
        .get_by_label("Details panel")
        .get_by_label("args")
        .get_by_label("Edit in text")
        .click();
    let mut seen = Vec::new();
    for _ in 0..10 {
        harness.step();
        seen.push(selected_range(&harness).unwrap());
    }
    let first = seen
        .iter()
        .position(|r| *r == block)
        .unwrap_or_else(|| panic!("{block:?} not in {seen:?}"));
    assert!(seen[..first].iter().all(|r| *r == item), "{seen:?}");
    assert!(seen[first..].iter().all(|r| *r == block), "{seen:?}");
    assert_eq!(harness.state().cursor_byte(), Some(start));
}

#[test]
fn enter_on_edit_in_text_keeps_the_text() {
    let (td, mut harness) = project(&[("shell.nss", b"item(title='x') { cmd='y' }\n")]);
    let path = td.path().join("shell.nss");
    select_at(&mut harness, &path, "item(");
    let before = text_of(&harness, &path);
    harness
        .get_all_by_label("Edit in text")
        .next()
        .unwrap()
        .focus();
    harness.run();
    harness.key_press(Key::Enter);
    harness.run();
    assert!(
        harness.state().cursor_byte().is_some(),
        "the code has the focus"
    );
    assert_eq!(text_of(&harness, &path), before);
}

#[test]
fn typing_in_two_fields_is_two_undo_steps() {
    let (td, mut harness) = file_scenario();
    let path = develop(&td);
    let before = text_of(&harness, &path);
    let needle = "item(mode=\"single\" type='file|dir|back.dir|drive'";
    select_at(&mut harness, &path, needle);
    type_in_row(&mut harness, "title", "title value", "A");
    type_in_row(&mut harness, "cmd", "cmd value", "B");
    let text = text_of(&harness, &path);
    assert!(text.contains("title='Open with VS CodeA'"), "{text}");
    assert!(text.contains("Code.exeB'"), "{text}");
    assert!(undo(&mut harness, &path));
    let text = text_of(&harness, &path);
    assert!(text.contains("title='Open with VS CodeA'"), "{text}");
    assert!(!text.contains("Code.exeB'"), "{text}");
    assert!(undo(&mut harness, &path));
    assert_eq!(text_of(&harness, &path), before);
}

#[test]
fn typing_in_the_editor_then_a_field_is_two_undo_steps() {
    let (td, mut harness) = file_scenario();
    let path = develop(&td);
    let before = text_of(&harness, &path);
    open_develop(&mut harness);
    harness.state_mut().set_cursor_byte(0);
    harness.run();
    // Nothing that is an error: the form of a file with errors writes nothing.
    type_in_editor(&mut harness, " ");
    select_at(
        &mut harness,
        &path,
        "menu(mode=\"multiple\" title='&Develop'",
    );
    type_in_row(&mut harness, "title", "title value", "Z");
    assert!(text_of(&harness, &path).contains("title='&DevelopZ'"));
    assert!(undo(&mut harness, &path));
    let text = text_of(&harness, &path);
    assert!(
        text.starts_with(' ') && !text.contains("DevelopZ"),
        "{text}"
    );
    assert!(undo(&mut harness, &path));
    assert_eq!(text_of(&harness, &path), before);
}
