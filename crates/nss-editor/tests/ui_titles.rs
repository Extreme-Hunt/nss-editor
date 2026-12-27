//! The names of rows, and of rules in the inspector's heading: titles as the menu shows them.

mod common;

use common::*;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use nss_editor::app::{Selection, Tab};
use nss_model::locate::entry_at;
use rowan::TextSize;

/// Whether the columns have a row of that name; in Rules the outline.
fn has_row(h: &mut H, label: &str) -> bool {
    let (part, role) = match h.state().tab() {
        Tab::Rules => ("Outline", Role::Button),
        _ => ("Columns", Role::ListBoxOption),
    };
    region(h, part)
        .query_by_role_and_label(role, label)
        .is_some()
}

fn has_text(h: &H, text: &str) -> bool {
    h.query_by_label_contains(text).is_some()
}

fn hover(h: &mut H, label: &str) {
    menu_row(h, label).hover();
    h.run();
}

fn open_menu(h: &mut H, label: &str) {
    menu_row(h, label).click();
    h.run();
}

/// Selects the entry at `needle` in `shell.nss`.
fn select(td: &tempfile::TempDir, h: &mut H, needle: &str) {
    let file = td.path().join("shell.nss");
    let app = h.state_mut();
    let doc = app.workspace_mut().unwrap().doc_mut(&file).unwrap();
    let at = doc.text().find(needle).expect(needle);
    let at = TextSize::new(u32::try_from(at).unwrap());
    let range = entry_at(&doc.parsed().root, at)
        .unwrap()
        .syntax()
        .text_range();
    app.select(Selection { file, range });
    h.run();
}

#[test]
fn a_row_and_the_details_show_the_evaluated_title() {
    let (td, mut h) = project(&[("shell.nss", b"$greet='Hello'\nitem(title=greet)\n")]);
    assert!(has_row(&mut h, "Hello"));
    assert!(!has_row(&mut h, "greet"));
    hover(&mut h, "Hello");
    assert!(has_text(&h, "Title: greet"));
    select(&td, &mut h, "item(");
    let title = h.get_by_label("Inspector").get_by_label("title");
    assert!(title.query_by_label("Hello").is_some());
}

#[test]
fn a_title_has_no_markers_and_no_shortcut() {
    let (_td, mut h) = project(&[(
        "shell.nss",
        b"item(title='&Save && close')\nitem(title=\"&Open\\tCtrl+O\")\n",
    )]);
    assert!(has_row(&mut h, "Save & close"));
    assert!(has_row(&mut h, "Open"));
}

#[test]
fn a_title_that_says_nothing_keeps_the_written_name() {
    let (td, mut h) = project(&[(
        "shell.nss",
        b"item(title=nosuch.thing(1))\nitem(title='' image=icon.copy)\nitem(image=icon.cut)\n",
    )]);
    assert!(has_row(&mut h, "nosuch.thing(1)"));
    hover(&mut h, "nosuch.thing(1)");
    assert!(has_text(&h, "Can't tell: "));
    // Without a title and a command a row has its icon and what it is; the details say which.
    let rows = region(&mut h, "Columns")
        .query_all_by_role_and_label(Role::ListBoxOption, "item")
        .count();
    assert_eq!(rows, 2);
    for (entry, name) in [("item(title=''", "icon.copy"), ("item(image", "icon.cut")] {
        select(&td, &mut h, entry);
        let image = h.get_by_label("Inspector").get_by_label("image value");
        assert_eq!(image.value().as_deref(), Some(name));
    }
}

#[test]
fn hidden_entries_are_named_too() {
    let (_td, mut h) = project(&[(
        "shell.nss",
        b"$greet='Hello'\nitem(where=false title=greet)\nitem(type='taskbar' title=greet+' bar')\nmenu(where=false title='m') {\n $own='Inner'\n item(title=own)\n}\n",
    )]);
    assert!(has_row(&mut h, "Hello, only sometimes, not shown here"));
    assert!(has_row(&mut h, "Hello bar, not shown here"));
    open_menu(&mut h, "m, only sometimes, not shown here");
    assert!(has_row(&mut h, "Inner, not shown here"));
    hover(&mut h, "Hello, only sometimes, not shown here");
    assert!(has_text(&h, "Title: greet"));
    assert!(has_text(&h, "Not shown here: "));
}

#[test]
fn a_rule_is_named_by_the_title_it_gives() {
    let (_td, mut h) = project(&[(
        "shell.nss",
        b"$greet='Hello'\nmodify(find='copy' title=greet)\nmodify(find='cut' title=this.title+'!')\nremove(find='edit')\n",
    )]);
    open_tab(&mut h, Tab::Rules);
    assert!(has_row(&mut h, "modify: Hello"));
    // It differs per item, so there is no one title.
    assert!(has_row(&mut h, "modify: cut"));
    assert!(has_row(&mut h, "remove: edit"));
    region(&mut h, "Outline")
        .get_by_label("modify: Hello")
        .hover();
    h.run();
    assert!(has_text(&h, "modify: copy"));
}

#[test]
fn an_open_menu_stays_open_when_the_scenario_renames_it() {
    let (_td, mut h) = project(&[(
        "shell.nss",
        b"menu(type='*' title=if(window.is_taskbar, 'Bar', 'One')) {\n item(title='a')\n}\n",
    )]);
    open_menu(&mut h, "One");
    assert!(has_row(&mut h, "a"));
    assert!(h.state_mut().set_scenario("Taskbar"));
    h.run();
    assert!(has_row(&mut h, "Bar"));
    assert!(has_row(&mut h, "a"), "its column closed");
    h.get_by_role_and_label(Role::ListBox, "Entries of Bar");
}

#[test]
fn titles_are_evaluated_once_per_build() {
    let (_td, mut h) = project(&[(
        "shell.nss",
        b"$greet='Hello'\nitem(where=false title=greet)\n",
    )]);
    assert!(has_row(&mut h, "Hello, only sometimes, not shown here"));
    let count = h.state().preview().field_evaluations();
    assert!(count > 0);
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(h.state().preview().field_evaluations(), count);
}

/// The columns show a file with parse errors from its last good text, as the preview does. Its
/// offsets mean nothing in the current one, so the names are of then, too.
#[test]
fn a_file_with_errors_keeps_its_last_names() {
    let (td, mut h) = project(&[("shell.nss", b"$greet='Hello'\nitem(title=greet)\n")]);
    change_on_disk(
        &mut h,
        &td.path().join("shell.nss"),
        "$greet='Bye'\nitem(title=greet)\nitem(title='b'\n",
    );
    settle(&mut h);
    assert!(has_row(&mut h, "Hello"));
    assert!(!has_row(&mut h, "b"));
    open_menu(&mut h, "Hello");
    assert!(h.state().selection().is_none());
    assert!(status_text(&h).contains("shell.nss has errors"));
}
