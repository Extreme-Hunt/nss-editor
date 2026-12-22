//! Find in the file (Ctrl+F) and in the project (Ctrl+Shift+F).
//!
//! Accessibility contract: the bar is a group "Find in file" with the field "Find", the count
//! ("2 of 3") as a label, and the buttons "Previous match", "Next match", "Match case" and
//! "Close find". The project search is a group "Find in project" with a field of that name,
//! "Match case", "Close search", one label per file and one button per result, "<line>: <text>".

mod common;

use common::*;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};

const CTRL: Modifiers = Modifiers::COMMAND;

fn ctrl_shift() -> Modifiers {
    Modifiers::COMMAND | Modifiers::SHIFT
}

fn press(h: &mut H, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run();
}

/// Types into whatever has the focus, one character per frame.
fn type_keys(h: &mut H, text: &str) {
    for c in text.chars() {
        h.event(egui::Event::Text(c.to_string()));
        h.run();
    }
}

fn open(text: &str) -> (tempfile::TempDir, H) {
    let (td, mut h) = project(&[("shell.nss", text.as_bytes())]);
    open_in_tree(&mut h, "shell.nss");
    (td, h)
}

fn editor_focused(h: &H) -> bool {
    h.get_by_role(Role::MultilineTextInput)
        .accesskit_node()
        .is_focused()
}

/// The text selected in the active file's editor.
fn selected(h: &H) -> String {
    let id = egui::Id::unique(("nss_editor", h.state().active().unwrap()));
    let state = egui::TextEdit::load_state(&h.ctx, id).unwrap();
    let [a, b] = state.cursor.char_range().unwrap().sorted_cursors();
    active_text(h)
        .chars()
        .skip(a.index.0)
        .take(b.index.0 - a.index.0)
        .collect()
}

fn count(h: &H, label: &str) -> bool {
    h.get_by_label("Find in file")
        .query_by_label(label)
        .is_some()
}

fn bar_open(h: &H) -> bool {
    h.query_by_label("Find in file").is_some()
}

fn results(h: &H) -> Vec<String> {
    h.query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .filter(|l| {
            l.split_once(": ")
                .is_some_and(|(n, _)| n.parse::<u32>().is_ok())
        })
        .collect()
}

#[test]
fn typing_finds_and_enter_steps_around_both_ends() {
    let (_td, mut h) = open("item(title='One')\nitem(title='one')\nitem(title='ONE')\n");
    press(&mut h, CTRL, Key::F);
    type_keys(&mut h, "one");
    assert!(count(&h, "1 of 3"));
    assert!(!editor_focused(&h));
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert!(count(&h, "2 of 3"));
    press(&mut h, Modifiers::NONE, Key::F3);
    assert!(count(&h, "3 of 3"));
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert!(count(&h, "1 of 3"));
    press(&mut h, Modifiers::SHIFT, Key::Enter);
    assert!(count(&h, "3 of 3"));
    press(&mut h, Modifiers::SHIFT, Key::F3);
    assert!(count(&h, "2 of 3"));
    // The file is as it was, and Enter did not take the focus from the field.
    assert_eq!(active_text(&h).matches('\n').count(), 3);
    type_keys(&mut h, "x");
    assert!(count(&h, "No matches"));
}

#[test]
fn match_case_and_the_buttons() {
    let (_td, mut h) = open("item(title='One')\nitem(title='one')\n");
    press(&mut h, CTRL, Key::F);
    type_keys(&mut h, "one");
    h.get_by_label("Next match").click();
    h.run();
    assert!(count(&h, "2 of 2"));
    h.get_by_label("Previous match").click();
    h.run();
    assert!(count(&h, "1 of 2"));
    h.get_by_label("Match case").click();
    h.run();
    assert!(count(&h, "1 of 1"));
    let on = h.get_by_label("Match case").accesskit_node().toggled();
    assert_eq!(on, Some(Toggled::True));
    h.get_by_label("Close find").click();
    h.run();
    assert!(!bar_open(&h));
    assert!(editor_focused(&h));
    assert_eq!(selected(&h), "one");
}

#[test]
fn escape_returns_to_the_editor_with_the_match_selected() {
    let text = "// äöü 😀 İß\r\nitem(title='É' tip='é')\r\n";
    let (_td, mut h) = open(text);
    press(&mut h, CTRL, Key::F);
    type_keys(&mut h, "é");
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert!(count(&h, "2 of 2"));
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(!bar_open(&h));
    assert!(editor_focused(&h));
    assert_eq!(h.state().cursor_byte(), text.find('é'));
    assert_eq!(selected(&h), "é");
    // Typing replaces exactly the match.
    type_keys(&mut h, "x");
    assert_eq!(active_text(&h), text.replace('é', "x"));
    // Esc in the editor closes the bar too.
    press(&mut h, CTRL, Key::F);
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(!bar_open(&h));
    assert!(editor_focused(&h));
}

#[test]
fn a_selection_in_one_line_is_searched_for() {
    let text = "item(title='a')\nitem(title='b')\n";
    let (_td, mut h) = open(text);
    h.state_mut().set_cursor_byte(text.find("title").unwrap());
    h.run();
    for _ in 0..5 {
        press(&mut h, Modifiers::SHIFT, Key::ArrowRight);
    }
    press(&mut h, CTRL, Key::F);
    assert!(count(&h, "1 of 2"));
    // The text is selected: typing replaces it.
    type_keys(&mut h, "item");
    assert!(count(&h, "2 of 2"));
    // Two lines are not a query; the last one stays.
    press(&mut h, Modifiers::NONE, Key::Escape);
    press(&mut h, CTRL, Key::A);
    press(&mut h, CTRL, Key::F);
    assert_eq!(
        h.get_by_label("Find").accesskit_node().value().as_deref(),
        Some("item")
    );
}

#[test]
fn matches_follow_edits_and_undo_in_the_field_is_its_own() {
    let (_td, mut h) = open("item(title='a')\n");
    press(&mut h, CTRL, Key::F);
    type_keys(&mut h, "item");
    assert!(count(&h, "1 of 1"));
    h.state_mut().set_cursor_byte(0);
    h.run();
    type_keys(&mut h, "item() ");
    assert!(count(&h, "2 matches") || count(&h, "2 of 2"));
    let edited = active_text(&h);
    h.get_by_label("Find").focus();
    h.run();
    press(&mut h, CTRL, Key::Z);
    assert_eq!(active_text(&h), edited);
}

#[test]
fn a_keyboard_press_on_a_button_never_types_into_the_editor() {
    let (_td, mut h) = open("item(title='a')\n");
    let before = active_text(&h);
    press(&mut h, CTRL, Key::F);
    type_keys(&mut h, "item");
    h.get_by_label("Close find").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert!(!bar_open(&h));
    assert_eq!(active_text(&h), before);
    press(&mut h, ctrl_shift(), Key::F);
    type_keys(&mut h, "title");
    press(&mut h, Modifiers::NONE, Key::Enter);
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert!(editor_focused(&h));
    assert_eq!(active_text(&h), before);
    assert_eq!(selected(&h), "title");
}

#[test]
fn edit_menu_opens_both() {
    let (_td, mut h) = open("item(title='a')\n");
    h.state_mut().set_cursor_byte(0);
    h.run();
    for _ in 0..4 {
        press(&mut h, Modifiers::SHIFT, Key::ArrowRight);
    }
    h.get_by_role_and_label(Role::Button, "Edit").click();
    h.run();
    h.get_by_label_contains("Find…").click();
    h.run();
    let field = h.get_by_label("Find").accesskit_node();
    assert!(field.is_focused());
    assert_eq!(field.value().as_deref(), Some("item"));
    h.get_by_role_and_label(Role::Button, "Edit").click();
    h.run();
    h.get_by_label_contains("Find in project…").click();
    h.run();
    let field = h.get_by_role_and_label(Role::TextInput, "Find in project");
    assert!(field.accesskit_node().is_focused());
}

#[test]
fn project_search_lists_unsaved_text_and_opens_at_the_match() {
    let (td, mut h) = project(&[
        ("shell.nss", b"import 'imports/a.nss'\n"),
        (
            "imports/a.nss",
            "// \u{e9}\r\nitem(title='Needle')\r\n\r\n\titem(tip='needle')\r\n".as_bytes(),
        ),
    ]);
    open_in_tree(&mut h, "shell.nss");
    type_in_editor(&mut h, "// needle here\n");
    press(&mut h, ctrl_shift(), Key::F);
    type_keys(&mut h, "NEEDLE");
    let panel = h.get_all_by_label("Find in project").next().unwrap();
    assert!(panel.query_by_label("3 in 2 files").is_some());
    assert!(panel.query_by_label("imports/a.nss").is_some());
    let found = results(&h);
    assert_eq!(found.len(), 3);
    for row in ["2: item(title='Needle')", "4: item(tip='needle')"] {
        assert!(found.iter().any(|r| r == row), "{found:?}");
    }
    assert!(found.iter().any(|r| r.ends_with(": // needle here")));

    h.get_by_label("4: item(tip='needle')").click();
    h.run();
    let a = td.path().join("imports").join("a.nss");
    assert_eq!(h.state().active(), Some(a.as_path()));
    assert!(editor_focused(&h));
    assert_eq!(selected(&h), "needle");
    // The results follow the edit, and the list stays open.
    type_keys(&mut h, "x");
    assert_eq!(results(&h).len(), 2);

    h.get_by_role_and_label(Role::TextInput, "Find in project")
        .focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(h.query_by_label("Find in project").is_none());
    assert!(editor_focused(&h));
    assert!(h.query_by_label("Problems").is_some());
}

#[test]
fn a_capped_search_says_so() {
    let text = "item(title='a')\n".repeat(600);
    let (_td, mut h) = open(&text);
    press(&mut h, ctrl_shift(), Key::F);
    type_keys(&mut h, "title");
    assert!(h.query_by_label("First 500 matches").is_some());
    assert_eq!(results(&h).len(), 500);
    assert!(h.query_by_label_contains("Only the first 500").is_some());
}

#[test]
fn nothing_opens_behind_a_dialog_or_without_a_file() {
    let mut h = harness_for(nss_editor::app::App::new(None, None));
    press(&mut h, CTRL, Key::F);
    press(&mut h, ctrl_shift(), Key::F);
    assert!(!bar_open(&h));
    assert!(h.query_by_label("Find in project").is_none());

    let (_td, mut h) = open("item(title='a')\n");
    type_in_editor(&mut h, " ");
    request_close(&mut h);
    h.run();
    press(&mut h, CTRL, Key::F);
    assert!(!bar_open(&h));
}

#[test]
fn everything_fits_a_small_window() {
    let (_td, mut h) = open("item(title='a')\n");
    h.set_size(egui::vec2(760.0, 560.0));
    h.run();
    press(&mut h, ctrl_shift(), Key::F);
    type_keys(&mut h, "a");
    press(&mut h, CTRL, Key::F);
    type_keys(&mut h, "zz");
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(760.0, 560.0));
    for name in [
        "Find",
        "Previous match",
        "Next match",
        "Close find",
        "Close search",
    ] {
        let r = h.get_by_label(name).rect();
        assert!(window.contains_rect(r) && r.width() > 10.0, "{name}: {r:?}");
    }
    let bar: Vec<_> = [
        "Find",
        "No matches",
        "Previous match",
        "Next match",
        "Close find",
    ]
    .iter()
    .map(|n| h.get_by_label("Find in file").get_by_label(n).rect())
    .collect();
    assert!(bar.windows(2).all(|w| w[0].max.x <= w[1].min.x), "{bar:?}");
}

#[test]
fn arrows_go_through_the_results() {
    let (td, mut h) = open("item(title='a')\nitem(title='b')\nitem(title='c')\n");
    press(&mut h, ctrl_shift(), Key::F);
    type_keys(&mut h, "title");
    let focused = |h: &H, row: &str| h.get_by_label(row).accesskit_node().is_focused();
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert!(focused(&h, "1: item(title='a')"));
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert!(focused(&h, "2: item(title='b')"));
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert!(focused(&h, "3: item(title='c')"));
    // The keys for the selected entry are not for a result.
    let path = td.path().join("shell.nss");
    let text = |h: &H| {
        h.state()
            .workspace()
            .unwrap()
            .doc(&path)
            .unwrap()
            .text()
            .to_string()
    };
    let before = text(&h);
    h.state_mut().select_after_edit(&path, 0.into());
    press(&mut h, Modifiers::NONE, Key::Delete);
    press(&mut h, Modifiers::COMMAND, Key::D);
    h.event(eframe::egui::Event::Cut);
    h.run();
    assert_eq!(text(&h), before);
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    let field = h.get_by_role_and_label(Role::TextInput, "Find in project");
    assert!(field.accesskit_node().is_focused());
}
