//! Find in the file (Ctrl+F) and in the project (Ctrl+Shift+F).
//!
//! Accessibility contract: the bar is a group "Find in file" with the field "Find", the count
//! ("2 of 3") as a label, and the buttons "Previous match", "Next match", "Match case" and
//! "Close find". The project search is the page "Find" with the field "Find in the whole project",
//! "Match case", the list "Files with matches", the list "Matches" with one row per match,
//! "<line>: <text>", and the group "Entry of the match".

mod common;

use common::*;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{self, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::Tab;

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

const FIELD: &str = "Find in the whole project";

/// Opens the project search and types into its field.
fn search(h: &mut H, text: &str) {
    press(h, ctrl_shift(), Key::F);
    type_keys(h, text);
}

fn field<'h>(h: &'h H) -> egui_kittest::Node<'h> {
    h.get_by_role_and_label(Role::TextInput, FIELD)
}

fn on_page(h: &H) -> bool {
    h.query_by_role_and_label(Role::TextInput, FIELD).is_some()
}

/// The matches in sight.
fn results(h: &H) -> Vec<String> {
    match h.query_by_role_and_label(Role::ListBox, "Matches") {
        Some(_) => list_rows(h, "Matches").into_iter().map(|r| r.0).collect(),
        None => Vec::new(),
    }
}

fn result<'h>(h: &'h H, row: &'h str) -> egui_kittest::Node<'h> {
    h.get_by_role_and_label(Role::ListBoxOption, row)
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
        h.get_by_role_and_label(Role::TextInput, "Find")
            .accesskit_node()
            .value()
            .as_deref(),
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
    h.get_by_role_and_label(Role::TextInput, "Find").focus();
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
    search(&mut h, "title");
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
    open_more(&mut h, &["Edit", "Find…"]);
    let bar = h
        .get_by_role_and_label(Role::TextInput, "Find")
        .accesskit_node();
    assert!(bar.is_focused());
    assert_eq!(bar.value().as_deref(), Some("item"));
    open_more(&mut h, &["Edit", "Find in project…"]);
    assert!(field(&h).accesskit_node().is_focused());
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
    search(&mut h, "NEEDLE");
    h.get_by_label("3 matches in 2 files");
    let files = list_rows(&h, "Files with matches");
    let files: Vec<_> = files
        .iter()
        .map(|(f, n)| (f.as_str(), n.as_str()))
        .collect();
    let expected = [
        ("All files", "3 matches"),
        ("imports/a.nss", "2 matches"),
        ("shell.nss", "1 match"),
    ];
    assert_eq!(files, expected);
    let found = results(&h);
    assert_eq!(found.len(), 3);
    for row in ["2: item(title='Needle')", "4: item(tip='needle')"] {
        assert!(found.iter().any(|r| r == row), "{found:?}");
    }
    assert!(found.iter().any(|r| r.ends_with(": // needle here")));

    // Choosing one opens nothing yet.
    let before = h.state().active().map(ToOwned::to_owned);
    let row = result(&h, "4: item(tip='needle')").rect().center();
    result(&h, "4: item(tip='needle')").click();
    h.run();
    assert!(on_page(&h));
    assert_eq!(h.state().active().map(ToOwned::to_owned), before);
    double_click(&mut h, row);
    let a = td.path().join("imports").join("a.nss");
    assert_eq!(h.state().active(), Some(a.as_path()));
    assert!(!on_page(&h));
    assert!(editor_focused(&h));
    assert_eq!(selected(&h), "needle");
    type_keys(&mut h, "x");

    // The search is kept for the next time, and its results follow the edit.
    press(&mut h, ctrl_shift(), Key::F);
    assert_eq!(
        field(&h).accesskit_node().value().as_deref(),
        Some("NEEDLE")
    );
    assert_eq!(results(&h).len(), 2);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(!on_page(&h));
    assert!(editor_focused(&h));
    assert!(h.query_by_label("Problems").is_some());
}

#[test]
fn a_capped_search_says_so() {
    let text = "item(title='a')\n".repeat(600);
    let (_td, mut h) = open(&text);
    search(&mut h, "title");
    h.get_by_label("First 500 matches");
    h.get_by_label_contains("Only the first 500");
    // Only the rows in sight are drawn; the last one is the 500th.
    assert!(results(&h).len() < 50, "{}", results(&h).len());
    press(&mut h, Modifiers::NONE, Key::Enter);
    press(&mut h, Modifiers::NONE, Key::End);
    assert_eq!(results(&h).last().unwrap(), "500: item(title='a')");
}

const TOOLS: &str = "menu(title='Develop')\n{\n    menu(title='Editors')\n    {\n        item(title='Notepad' cmd='notepad.exe')\n        item(title='Neovim' cmd='nvim.exe')\n    }\n}\n";

fn tools() -> (tempfile::TempDir, H) {
    project(&[
        (
            "shell.nss",
            b"import 'imports/tools.nss'\nitem(title='notepad here' cmd='a')\n",
        ),
        ("imports/tools.nss", TOOLS.as_bytes()),
        ("loose.nss", b"item(title='Loose notepad' cmd='b')\n"),
    ])
}

#[test]
fn matches_by_file_with_the_entry_beside() {
    let (_td, mut h) = tools();
    search(&mut h, "notepad");
    click_in_list(&mut h, "Files with matches", "imports/tools.nss");
    h.get_by_label("2 matches in imports/tools.nss");
    let row = "5: item(title='Notepad' cmd='notepad.exe')";
    assert_eq!(results(&h), [row, row]);
    let entry = text_in(&h, "Entry of the match");
    for part in ["Notepad", "Develop › Editors", "Command", "notepad.exe"] {
        assert!(entry.contains(part), "{part}: {entry}");
    }
    // Shell doesn't read this one: there is no menu to show it in.
    click_in_list(&mut h, "Files with matches", "loose.nss");
    assert!(text_in(&h, "Entry of the match").contains("Loose notepad"));
    assert!(h.query_by_label("Show in Menu").is_none());

    click_in_list(&mut h, "Files with matches", "imports/tools.nss");
    h.get_by_label("Show in Menu").click();
    h.run();
    assert!(!on_page(&h));
    assert_eq!(h.state().tab(), Tab::Menu);
    let (_, entry) = h.state_mut().current_entry().expect("selected");
    assert!(entry.syntax().text().to_string().contains("notepad.exe"));
}

#[test]
fn match_case() {
    let (_td, mut h) = tools();
    search(&mut h, "Notepad");
    h.get_by_label("4 matches in 3 files");
    h.get_by_role_and_label(Role::CheckBox, "Match case")
        .click();
    h.run();
    h.get_by_label("1 match in 1 file");
    assert_eq!(list_rows(&h, "Files with matches").len(), 1);
    // It is kept with the search.
    press(&mut h, Modifiers::NONE, Key::Escape);
    press(&mut h, ctrl_shift(), Key::F);
    h.get_by_label("1 match in 1 file");
    type_keys(&mut h, "nowhere");
    h.get_by_label("No matches");
}

#[test]
fn enter_opens_the_match_in_the_text() {
    let (td, mut h) = tools();
    search(&mut h, "nvim");
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert!(on_page(&h), "the first Enter goes to the matches");
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert!(!on_page(&h));
    assert_eq!(h.state().tab(), Tab::Text);
    let tools = td.path().join("imports").join("tools.nss");
    assert_eq!(h.state().active(), Some(tools.as_path()));
    assert_eq!(selected(&h), "nvim");
    assert!(editor_focused(&h));
    assert_eq!(active_text(&h), TOOLS);
}

#[test]
fn closing_the_search_returns_to_where_the_user_was() {
    let (_td, mut h) = tools();
    menu_row(&mut h, "notepad here").click();
    h.run();
    let selection = h.state().selection().cloned();
    assert!(selection.is_some());
    search(&mut h, "nvim");
    press(&mut h, Modifiers::NONE, Key::Enter);
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(!on_page(&h));
    assert_eq!(h.state().tab(), Tab::Menu);
    assert_eq!(h.state().selection().cloned(), selection);
}

#[test]
fn a_narrow_search_goes_one_step_at_a_time() {
    let (_td, mut h) = tools();
    h.set_size(egui::vec2(640.0, 400.0));
    h.run();
    search(&mut h, "nvim");
    assert!(results(&h).is_empty());
    press(&mut h, Modifiers::NONE, Key::Enter);
    let row = "6: item(title='Neovim' cmd='nvim.exe')";
    assert_eq!(results(&h), [row]);
    assert!(!on_page(&h));
    result(&h, row).click();
    h.run();
    h.get_by_label("Entry of the match");
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(result(&h, row).accesskit_node().is_focused());
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(on_page(&h));
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert!(!on_page(&h));
}

#[test]
fn nothing_opens_behind_a_dialog_or_without_a_file() {
    let mut h = harness_for(nss_editor::app::App::new(None, None));
    press(&mut h, CTRL, Key::F);
    press(&mut h, ctrl_shift(), Key::F);
    assert!(!bar_open(&h));
    assert!(!on_page(&h));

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
    let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(760.0, 560.0));
    let fits = |h: &H, role, name| {
        let r = h.get_by_role_and_label(role, name).rect();
        assert!(window.contains_rect(r) && r.width() > 10.0, "{name}: {r:?}");
    };
    search(&mut h, "a");
    fits(&h, Role::TextInput, FIELD);
    fits(&h, Role::CheckBox, "Match case");
    press(&mut h, Modifiers::NONE, Key::Escape);
    press(&mut h, CTRL, Key::F);
    type_keys(&mut h, "zz");
    fits(&h, Role::TextInput, "Find");
    for name in ["Previous match", "Next match", "Close find"] {
        fits(&h, Role::Button, name);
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
    search(&mut h, "title");
    let focused = |h: &H, row: &str| result(h, row).accesskit_node().is_focused();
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
    assert!(field(&h).accesskit_node().is_focused());
}

/// An edit made from a match does not lose the place in the list.
#[test]
fn an_edit_keeps_the_nearest_match_chosen() {
    let (_td, mut h) = tools();
    search(&mut h, "title");
    press(&mut h, Modifiers::NONE, Key::Enter);
    let neovim = "6: item(title='Neovim' cmd='nvim.exe')";
    while !result(&h, neovim).accesskit_node().is_focused() {
        press(&mut h, Modifiers::NONE, Key::ArrowDown);
    }
    press(&mut h, Modifiers::NONE, Key::Enter);
    // Over the match, which goes.
    type_keys(&mut h, "tip");
    press(&mut h, ctrl_shift(), Key::F);
    let chosen = |h: &H| {
        let list = h.get_by_role_and_label(Role::ListBox, "Matches");
        let mut rows = list.query_all_by_role(Role::ListBoxOption);
        let row = rows.find(|n| n.accesskit_node().is_selected() == Some(true));
        row.and_then(|n| n.accesskit_node().label())
    };
    let nearest = "5: item(title='Notepad' cmd='notepad.exe')";
    assert_eq!(chosen(&h).as_deref(), Some(nearest));
    // Another search starts at its first.
    press(&mut h, CTRL, Key::A);
    type_keys(&mut h, "cmd");
    let first = results(&h)[0].clone();
    assert_eq!(chosen(&h), Some(first));
}

/// In a narrow window the matches are the next step, which nothing leads to without one.
#[test]
fn a_narrow_search_says_that_nothing_was_found() {
    const NONE: &str = "No file of the project has this text.";
    let (_td, mut h) = tools();
    for size in [egui::vec2(640.0, 400.0), egui::vec2(1280.0, 800.0)] {
        h.set_size(size);
        h.run();
        search(&mut h, "nvim");
        assert!(h.query_by_label(NONE).is_none());
        press(&mut h, Modifiers::COMMAND, Key::A);
        search(&mut h, "nowhere");
        // Once, wherever it is.
        h.get_by_label(NONE);
        press(&mut h, Modifiers::NONE, Key::Escape);
    }
}
