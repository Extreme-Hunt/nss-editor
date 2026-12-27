//! The names of outline rows and the inspector's heading: titles as the menu shows them.

mod common;

use common::*;
use eframe::egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use nss_editor::app::{Selection, Tab};
use nss_model::locate::entry_at;
use rowan::TextSize;

fn has_row(h: &mut H, label: &str) -> bool {
    region(h, "Outline")
        .query_by_role_and_label(Role::Button, label)
        .is_some()
}

fn has_text(h: &H, text: &str) -> bool {
    h.query_by_label_contains(text).is_some()
}

fn hover(h: &mut H, label: &str) {
    region(h, "Outline").get_by_label(label).hover();
    h.run();
}

fn open_group(h: &mut H, label: &str) {
    region(h, "Outline").get_by_label(label).click();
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
fn a_row_and_the_heading_show_the_evaluated_title() {
    let (td, mut h) = project(&[("shell.nss", b"$greet='Hello'\nitem(title=greet)\n")]);
    assert!(has_row(&mut h, "Hello"));
    assert!(!has_row(&mut h, "greet"));
    hover(&mut h, "Hello");
    assert!(has_text(&h, "Title: greet"));
    select(&td, &mut h, "item(");
    h.get_by_label("Inspector").get_by_label("item  \"Hello\"");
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
    let (_td, mut h) = project(&[(
        "shell.nss",
        b"item(title=nosuch.thing(1))\nitem(title='' image=icon.copy)\nitem(image=icon.cut)\n",
    )]);
    assert!(has_row(&mut h, "nosuch.thing(1) ?"));
    assert!(has_row(&mut h, "icon.copy"));
    assert!(has_row(&mut h, "icon.cut"));
}

#[test]
fn hidden_entries_are_named_too() {
    let (_td, mut h) = project(&[(
        "shell.nss",
        b"$greet='Hello'\nitem(where=false title=greet)\nitem(type='taskbar' title=greet+' bar')\nmenu(where=false title='m') {\n $own='Inner'\n item(title=own)\n}\n",
    )]);
    assert!(has_row(&mut h, "Hello"));
    assert!(has_row(&mut h, "Hello bar"));
    open_group(&mut h, "Expand m");
    assert!(has_row(&mut h, "Inner"));
    hover(&mut h, "Hello");
    assert!(has_text(&h, "Title: greet"));
    assert!(has_text(&h, "Hidden: "));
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
    hover(&mut h, "modify: Hello");
    assert!(has_text(&h, "modify: copy"));
}

#[test]
fn an_open_menu_stays_open_when_the_scenario_renames_it() {
    let (_td, mut h) = project(&[(
        "shell.nss",
        b"menu(type='*' title=if(window.is_taskbar, 'Bar', 'One')) {\n item(title='a')\n}\n",
    )]);
    open_group(&mut h, "Expand One");
    assert!(has_row(&mut h, "a"));
    assert!(h.state_mut().set_scenario("Taskbar"));
    h.run();
    assert!(has_row(&mut h, "Bar"));
    assert!(has_row(&mut h, "a"), "the menu folded up");
    region(&mut h, "Outline").get_by_label("Collapse Bar");
}

#[test]
fn titles_are_evaluated_once_per_build() {
    let (_td, mut h) = project(&[(
        "shell.nss",
        b"$greet='Hello'\nitem(where=false title=greet)\n",
    )]);
    assert!(has_row(&mut h, "Hello"));
    let count = h.state().preview().field_evaluations();
    assert!(count > 0);
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(h.state().preview().field_evaluations(), count);
}

/// The preview shows a file with parse errors from its last good text, whose offsets mean
/// nothing in the current one.
#[test]
fn a_file_with_errors_keeps_the_written_names() {
    let (td, mut h) = project(&[("shell.nss", b"$greet='Hello'\nitem(title=greet)\n")]);
    change_on_disk(
        &mut h,
        &td.path().join("shell.nss"),
        "$greet='Hello'\nitem(title=greet)\nitem(title='b'\n",
    );
    settle(&mut h);
    assert!(has_row(&mut h, "greet"));
    assert!(!has_row(&mut h, "Hello"));
}

#[test]
fn a_file_that_is_not_imported_shows_its_titles_in_file_mode() {
    let (_td, mut h) = project(&[
        ("shell.nss", b"$greet='Hello'\n"),
        ("off.nss", b"item(title=greet)\n"),
    ]);
    open_in_tree(&mut h, "off.nss");
    region(&mut h, "Outline").get_by_label("File").click();
    h.run();
    assert!(has_row(&mut h, "Hello"));
}
