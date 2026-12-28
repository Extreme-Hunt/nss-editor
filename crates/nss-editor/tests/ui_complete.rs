//! The completion list at the caret, in the code editor and in ƒx fields.
//!
//! Accessibility contract: a list box "Completions" with one option per candidate, named
//! "<label>, <detail>"; the field keeps the focus and names the selected option as its active
//! descendant.

mod common;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::text::{CCursor, CCursorRange};
use eframe::egui::{self, Key, Modifiers, vec2};
use egui_kittest::kittest::{NodeT, Queryable};

const NONE: Modifiers = Modifiers::NONE;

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

fn editor_id(h: &H) -> egui::Id {
    egui::Id::unique(("nss_editor", h.state().active().unwrap()))
}

/// The project with `marked` as its file, the editor focused and the caret at the `|`.
fn open(marked: &str) -> (tempfile::TempDir, H) {
    let at = marked.find('|').unwrap();
    let text = marked.replacen('|', "", 1);
    let (td, mut h) = project(&[("shell.nss", text.as_bytes())]);
    open_in_tree(&mut h, "shell.nss");
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    set_caret(&mut h, marked[..at].chars().count());
    (td, h)
}

fn set_caret(h: &mut H, char: usize) {
    let id = editor_id(h);
    let mut state = egui::TextEdit::load_state(&h.ctx, id).unwrap();
    let range = CCursorRange::one(CCursor::new(char));
    state.cursor.set_char_range(Some(range));
    state.store(&h.ctx, id);
    h.run();
}

/// The active file's text with `|` at the caret.
fn text(h: &H) -> String {
    let state = egui::TextEdit::load_state(&h.ctx, editor_id(h)).unwrap();
    let range = state.cursor.char_range().unwrap();
    assert!(range.is_empty());
    let mut text: Vec<char> = active_text(h).chars().collect();
    text.insert(range.primary.index.0, '|');
    text.into_iter().collect()
}

/// The rows of the open list; the files and the problems are lists too.
fn completions(h: &H) -> Vec<egui_kittest::Node<'_>> {
    let list = h.query_by_role_and_label(Role::ListBox, "Completions");
    let nodes = list.iter().flat_map(|l| l.children_recursive());
    nodes
        .filter(|n| n.accesskit_node().role() == Role::ListBoxOption)
        .collect()
}

fn options(h: &H) -> Vec<String> {
    completions(h)
        .into_iter()
        .filter_map(|n| n.accesskit_node().label())
        .map(|l| l.split(", ").next().unwrap().to_string())
        .collect()
}

fn chosen(h: &H) -> String {
    let all: Vec<_> = completions(h)
        .into_iter()
        .filter(|n| n.accesskit_node().is_selected() == Some(true))
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    assert_eq!(all.len(), 1);
    all[0].split(", ").next().unwrap().to_string()
}

fn is_open(h: &H) -> bool {
    h.query_by_label("Completions").is_some()
}

fn editor_focused(h: &H) -> bool {
    h.get_by_role(Role::MultilineTextInput)
        .accesskit_node()
        .is_focused()
}

#[test]
fn typing_two_letters_opens_the_list_and_enter_accepts() {
    let (_td, mut h) = open("item(title='é😀' |)\r\nitem(title='b')\r\n");
    type_keys(&mut h, "t");
    assert!(!is_open(&h));
    type_keys(&mut h, "i");
    assert_eq!(options(&h), ["tip"]);
    press(&mut h, NONE, Key::Enter);
    assert!(!is_open(&h));
    assert_eq!(text(&h), "item(title='é😀' tip|)\r\nitem(title='b')\r\n");
    assert!(editor_focused(&h));
    // Typing goes on right there.
    type_keys(&mut h, "=1");
    assert_eq!(text(&h), "item(title='é😀' tip=1|)\r\nitem(title='b')\r\n");
}

#[test]
fn accepting_is_one_undo_step() {
    let (_td, mut h) = open("item(title='a' |)\r\n");
    type_keys(&mut h, "cm");
    press(&mut h, NONE, Key::Tab);
    assert_eq!(text(&h), "item(title='a' cmd|)\r\n");
    type_keys(&mut h, "=");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(active_text(&h), "item(title='a' cmd)\r\n");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(active_text(&h), "item(title='a' cm)\r\n");
    assert!(!is_open(&h));
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(active_text(&h), "item(title='a' )\r\n");
}

#[test]
fn arrows_choose_and_wrap_without_moving_the_caret() {
    let (_td, mut h) = open("\n$a = str.|\n");
    press(&mut h, Modifiers::CTRL, Key::Space);
    let all = options(&h);
    assert!(all.len() > 3);
    assert_eq!(chosen(&h), all[0]);
    press(&mut h, NONE, Key::ArrowDown);
    assert_eq!(chosen(&h), all[1]);
    press(&mut h, NONE, Key::ArrowUp);
    press(&mut h, NONE, Key::ArrowUp);
    assert_eq!(chosen(&h), *all.last().unwrap());
    assert_eq!(text(&h), "\n$a = str.|\n");
    press(&mut h, NONE, Key::ArrowDown);
    press(&mut h, NONE, Key::ArrowDown);
    press(&mut h, NONE, Key::Enter);
    assert_eq!(text(&h), format!("\n$a = str.{}|\n", all[1]));
}

#[test]
fn assistive_technology_follows_the_chosen_option() {
    let (_td, mut h) = open("$a = str.|\n");
    press(&mut h, Modifiers::CTRL, Key::Space);
    press(&mut h, NONE, Key::ArrowDown);
    let list = h.get_by_label("Completions");
    assert_eq!(list.accesskit_node().role(), Role::ListBox);
    // Where the field with the focus names an option, that is what is read out.
    let second = completions(&h)[1];
    assert!(second.accesskit_node().is_focused());
    let editor = h.get_by_role(Role::MultilineTextInput);
    let active = editor.accesskit_node().active_descendant().unwrap();
    assert_eq!(active.id(), second.accesskit_node().id());
    assert!(h.ctx.memory(|m| m.has_focus(editor_id(&h))));
}

#[test]
fn escape_closes_the_list_for_this_word() {
    let (_td, mut h) = open("item(|)\n");
    type_keys(&mut h, "ti");
    assert!(is_open(&h));
    press(&mut h, NONE, Key::Escape);
    assert!(!is_open(&h) && editor_focused(&h));
    type_keys(&mut h, "t");
    assert!(!is_open(&h));
    // Asking for it brings it back.
    press(&mut h, Modifiers::CTRL, Key::Space);
    assert_eq!(options(&h), ["title"]);
    press(&mut h, NONE, Key::Escape);
    type_keys(&mut h, "le=$");
    press(&mut h, NONE, Key::Escape);
    assert_eq!(text(&h), "item(title=$|)\n");
    // Another word in the same place is another matter.
    let (_td, mut h) = open("item(|)\n");
    type_keys(&mut h, "ti");
    press(&mut h, NONE, Key::Escape);
    press(&mut h, NONE, Key::Backspace);
    press(&mut h, NONE, Key::Backspace);
    type_keys(&mut h, "cm");
    assert!(is_open(&h));
}

#[test]
fn escape_closes_the_list_before_the_find_bar() {
    let (_td, mut h) = open("item(title='a' |)\n");
    press(&mut h, Modifiers::COMMAND, Key::F);
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    type_keys(&mut h, "cm");
    assert!(is_open(&h));
    press(&mut h, NONE, Key::Escape);
    assert!(!is_open(&h) && h.query_by_label("Find in file").is_some());
    press(&mut h, NONE, Key::Escape);
    assert!(h.query_by_label("Find in file").is_none());
}

#[test]
fn closed_the_keys_do_what_they_always_did() {
    let (_td, mut h) = open("a|\nb\n");
    press(&mut h, NONE, Key::Enter);
    assert_eq!(text(&h), "a\n|\nb\n");
    press(&mut h, NONE, Key::ArrowDown);
    assert_eq!(text(&h), "a\n\n|b\n");
    press(&mut h, NONE, Key::ArrowUp);
    press(&mut h, NONE, Key::Tab);
    assert_eq!(text(&h), "a\n\t|\nb\n");
}

#[test]
fn enter_is_a_line_break_when_the_user_could_not_see_the_list() {
    // Letters and Enter in one frame.
    let (_td, mut h) = open("item(|)\n");
    type_keys(&mut h, "t");
    let events = &mut h.input_mut().events;
    events.push(egui::Event::Text("i".into()));
    events.push(egui::Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: NONE,
    });
    h.run();
    assert_eq!(text(&h), "item(ti\n|)\n");
    assert!(!is_open(&h));
    // The word is complete as it is.
    let (_td, mut h) = open("item(|)\n");
    type_keys(&mut h, "image");
    assert!(is_open(&h));
    press(&mut h, NONE, Key::Enter);
    assert_eq!(text(&h), "item(image\n|)\n");
}

#[test]
fn it_closes_when_the_caret_leaves_the_word() {
    let (_td, mut h) = open("item(|)\n");
    type_keys(&mut h, "ti");
    press(&mut h, NONE, Key::ArrowLeft);
    assert!(is_open(&h));
    press(&mut h, NONE, Key::ArrowLeft);
    assert!(!is_open(&h));
    press(&mut h, NONE, Key::End);
    type_keys(&mut h, "x");
    assert!(!is_open(&h));
    // A space ends the word.
    let (_td, mut h) = open("item(|)\n");
    type_keys(&mut h, "ti ");
    assert!(!is_open(&h));
    // Nor is it there in a comment or a string.
    let (_td, mut h) = open("// |\n");
    type_keys(&mut h, "item");
    assert!(!is_open(&h));
}

#[test]
fn a_click_accepts_and_keeps_the_focus() {
    let (_td, mut h) = open("$a = str.|\n");
    press(&mut h, Modifiers::CTRL, Key::Space);
    let second = options(&h)[1].clone();
    let rect = completions(&h)[1].rect();
    h.hover_at(rect.center());
    h.run();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: rect.center(),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: NONE,
        });
        h.step();
    }
    h.run();
    assert_eq!(text(&h), format!("$a = str.{second}|\n"));
    assert!(editor_focused(&h) && !is_open(&h));
    // A click elsewhere takes the focus as always.
    press(&mut h, Modifiers::CTRL, Key::Space);
    assert!(is_open(&h));
    h.get_by_role_and_label(Role::Button, "More").click();
    h.run();
    assert!(!is_open(&h));
}

#[test]
fn project_names_are_offered_as_they_are_typed() {
    let (_td, mut h) = project(&[
        ("shell.nss", b"import 'a.nss'\n$b = \n"),
        ("a.nss", b"$accent = 1\n@my_icon = image.glyph(1)\n"),
    ]);
    open_in_tree(&mut h, "shell.nss");
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    set_caret(&mut h, "import 'a.nss'\n$b = ".len());
    type_keys(&mut h, "$");
    assert_eq!(options(&h), ["$accent", "$b"]);
    type_keys(&mut h, "a");
    assert_eq!(options(&h), ["$accent"]);
    press(&mut h, NONE, Key::Tab);
    assert_eq!(text(&h), "import 'a.nss'\n$b = $accent|\n");
}

#[test]
fn the_list_stays_in_a_small_window() {
    let lines = "\n".repeat(60);
    let long = " ".repeat(200);
    for marked in [
        format!("{lines}$a = str.|\n"),
        format!("$a = {long}str.|\n"),
    ] {
        let (_td, mut h) = open(&marked);
        h.set_size(vec2(760.0, 560.0));
        h.run();
        press(&mut h, NONE, Key::ArrowLeft);
        press(&mut h, NONE, Key::ArrowRight);
        press(&mut h, Modifiers::CTRL, Key::Space);
        assert!(is_open(&h));
        let rect = h.get_by_label("Completions").rect();
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(760.0, 560.0));
        assert!(window.contains_rect(rect), "{rect:?}");
        // The last option can be reached and is in the list's view.
        press(&mut h, NONE, Key::ArrowUp);
        h.run();
        let last = completions(&h).pop().unwrap();
        assert!(rect.expand(1.0).contains_rect(last.rect()));
    }
}

#[test]
fn asked_for_out_of_sight_it_scrolls_to_the_caret() {
    let (_td, mut h) = open(&format!("{}$a = str.|\n", "\n".repeat(200)));
    press(&mut h, Modifiers::CTRL, Key::Space);
    h.run();
    assert!(is_open(&h));
    // Scrolling away closes it.
    let over = h.get_by_role(Role::MultilineTextInput).rect().center_top();
    h.hover_at(egui::pos2(
        over.x,
        h.get_by_label("Completions").rect().min.y - 40.0,
    ));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Wheel,
        delta: vec2(0.0, 2000.0),
        phase: egui::TouchPhase::Move,
        modifiers: NONE,
    });
    h.run();
    h.run();
    assert!(!is_open(&h));
}

#[test]
fn a_panel_that_grows_over_the_caret_does_not_close_the_list() {
    let (_td, mut h) = open(&format!("{}|", "$a = 1\n".repeat(200)));
    type_keys(&mut h, "item(");
    press(&mut h, Modifiers::CTRL, Key::Space);
    assert!(is_open(&h));
    // The problems show up, and take their room.
    h.set_size(vec2(1000.0, 560.0));
    settle(&mut h);
    settle(&mut h);
    assert!(is_open(&h));
}

fn inspector_field(h: &H) -> egui_kittest::Node<'_> {
    h.get_by_label("Details panel").get_by_label("vis value")
}

/// An item whose `vis` is an expression, in the inspector, with that field focused and the
/// caret at its end.
fn vis_field() -> (tempfile::TempDir, H) {
    let (td, mut h) = open("|item(title='é' vis=sel.count>1)\r\n");
    set_caret(&mut h, 3);
    inspector_field(&h).focus();
    h.run();
    press(&mut h, NONE, Key::End);
    (td, h)
}

#[test]
fn an_expression_field_completes_too() {
    let (_td, mut h) = vis_field();
    type_keys(&mut h, " or se");
    assert_eq!(chosen(&h), "sel");
    press(&mut h, NONE, Key::Enter);
    assert!(inspector_field(&h).accesskit_node().is_focused());
    type_keys(&mut h, ".di");
    let first = chosen(&h);
    assert!(first.starts_with("di"), "{first}");
    press(&mut h, NONE, Key::ArrowDown);
    press(&mut h, NONE, Key::ArrowUp);
    press(&mut h, NONE, Key::Tab);
    let done = active_text(&h);
    assert!(done.contains(&format!("or sel.{first}")), "{done}");
    assert!(done.ends_with(")\r\n") && done.starts_with("item(title='é' vis="));
    assert!(inspector_field(&h).accesskit_node().is_focused());
    // One undo step for what was accepted, apart from what is typed around it.
    type_keys(&mut h, "x");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(active_text(&h), done);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert!(
        active_text(&h).contains("or sel.di)"),
        "{}",
        active_text(&h)
    );
}

#[test]
fn escape_in_an_expression_field_only_closes_the_list() {
    let (_td, mut h) = vis_field();
    type_keys(&mut h, " or se");
    let before = active_text(&h);
    press(&mut h, NONE, Key::Escape);
    assert!(!is_open(&h));
    assert!(inspector_field(&h).accesskit_node().is_focused());
    assert_eq!(active_text(&h), before);
}

/// The chosen row's fill alone is too faint to see.
#[test]
fn the_chosen_row_has_a_line() {
    let (_td, mut h) = open("item(title='a' |)\n");
    press(&mut h, Modifiers::CTRL, Key::Space);
    let line = h.ctx.global_style().visuals.widgets.inactive.bg_stroke;
    let rows = completions(&h);
    assert!(rows.len() > 1);
    for row in rows {
        let chosen = row.accesskit_node().is_selected() == Some(true);
        assert_eq!(outlines(&h, row.rect()).contains(&line), chosen);
    }
}
