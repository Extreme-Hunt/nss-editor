//! Typing into the forms one character at a time: only the value's own bytes ever change, text
//! that is not a complete value stays in the field (marked), and numbers are in the document as
//! they are typed.

mod common;

use std::path::{Path, PathBuf};

use common::*;
use eframe::egui::{Event, Key, Modifiers, OutputCommand, ViewportCommand};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{Selection, Tab};
use nss_model::locate::entry_at;
use rowan::TextSize;

fn text_of(harness: &H, path: &Path) -> String {
    let ws = harness.state().workspace().unwrap();
    ws.doc(path).unwrap().text().to_string()
}

fn shell(td: &tempfile::TempDir) -> PathBuf {
    td.path().join("shell.nss")
}

/// A project of one `shell.nss`, with the entry starting at `needle` selected.
fn opened(text: &str, needle: &str) -> (tempfile::TempDir, H) {
    let (td, mut harness) = project(&[("shell.nss", text.as_bytes())]);
    let path = shell(&td);
    select_at(&mut harness, &path, needle);
    (td, harness)
}

fn select_at(harness: &mut H, path: &Path, needle: &str) {
    let app = harness.state_mut();
    let doc = app.workspace_mut().unwrap().doc_mut(path).unwrap();
    let at = TextSize::new(u32::try_from(doc.text().find(needle).unwrap()).unwrap());
    let range = entry_at(&doc.parsed().root, at)
        .unwrap()
        .syntax()
        .text_range();
    app.select(Selection {
        file: path.to_path_buf(),
        range,
    });
    harness.run();
}

/// Focuses `field` in the inspector, with all its text selected.
fn focus(harness: &mut H, field: &str) {
    for _ in 0..2 {
        let node = harness.get_by_label("Details panel").get_by_label(field);
        node.scroll_to_me();
        node.focus();
        harness.run();
    }
    harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
    harness.run();
}

fn type_char(harness: &mut H, field: &str, c: char) {
    harness
        .get_by_label("Details panel")
        .get_by_label(field)
        .type_text(&c.to_string());
    harness.run();
}

fn type_all(harness: &mut H, field: &str, text: &str) {
    for c in text.chars() {
        type_char(harness, field, c);
    }
}

fn value_of(harness: &H, field: &str) -> String {
    harness
        .get_by_label("Details panel")
        .get_by_label(field)
        .value()
        .unwrap_or_default()
}

/// The reason shown in the inspector for text that is not in the file.
fn not_applied(harness: &H) -> Option<String> {
    harness
        .get_by_label("Details panel")
        .children_recursive()
        .filter_map(|n| {
            let n = n.accesskit_node();
            n.label().or_else(|| n.value())
        })
        .find(|t| t.starts_with("not applied"))
}

const TYPED: &[&str] = &[
    "sel.count>0 and sel.type==1",
    "str.len(sel.name)>2",
    "sel.name=='x'",
    "[1]",
    "a ? b : c",
    "a // b",
    "color.rgb(1,2,3)",
];

/// Types each of [`TYPED`] over the value between `before` and `after`, then backspaces it all.
fn check_typing(harness: &mut H, path: &Path, field: &str, before: &str, after: &str) {
    for typed in TYPED {
        focus(harness, field);
        let mut last = text_of(harness, path);
        let mut check = |harness: &H, raw: &str| {
            let text = text_of(harness, path);
            let value = text
                .strip_prefix(before)
                .and_then(|t| t.strip_suffix(after))
                .unwrap_or_else(|| panic!("{raw:?} changed the text around the value: {text}"));
            assert_eq!(value_of(harness, field), raw);
            // Either applied, or marked and the file as it was.
            if not_applied(harness).is_some() {
                assert_eq!(text, last, "{raw:?}");
            } else {
                assert_eq!(value, raw.trim(), "{raw:?}");
            }
            last = text;
        };
        for (i, c) in typed.char_indices() {
            type_char(harness, field, c);
            check(harness, &typed[..i + c.len_utf8()]);
        }
        for (i, _) in typed.char_indices().rev() {
            harness.key_press(Key::Backspace);
            harness.run();
            check(harness, &typed[..i]);
        }
        assert!(not_applied(harness).unwrap().contains("there is no value"));
        // Undo gives the value in the file back.
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        harness.run();
        assert_eq!(not_applied(harness), None);
    }
}

#[test]
fn typing_a_property_changes_only_its_value() {
    // An item's own condition goes with its last character (see `ui_details`).
    let before = "modify(where=";
    let after = " image=\\uE0F3 find='x')\nitem(title='second' cmd='y')\n";
    let (td, mut harness) = opened(&format!("{before}sel.count>1{after}"), "modify(where");
    check_typing(&mut harness, &shell(&td), "where value", before, after);
}

#[test]
fn typing_a_variable_changes_only_its_value() {
    let (before, after) = ("$a = ", "\n$b = 2\nitem(title='x' cmd='y')\n");
    let (td, mut harness) = opened(&format!("{before}1{after}"), "$a");
    check_typing(&mut harness, &shell(&td), "value value", before, after);
}

#[test]
fn typing_an_image_declaration_changes_only_its_value() {
    let (before, after) = ("@a = ", "\n@b = #fff\nitem(title='x' image=icon.a)\n");
    let (td, mut harness) = opened(&format!("{before}#000{after}"), "@a");
    check_typing(&mut harness, &shell(&td), "value value", before, after);
}

#[test]
fn typing_a_theme_key_changes_only_its_value() {
    let before = "theme{\n  background.color = ";
    let after = "\n  border.size = 2\n}\nitem(title='x' cmd='y')\n";
    let (td, mut harness) = opened(&format!("{before}sys.x{after}"), "background.color");
    let field = "background.color value";
    check_typing(&mut harness, &shell(&td), field, before, after);
}

const TWO: &str = "item(title='a' where=x cmd='c')\nitem(title='b' where=x cmd='c')\n";

#[test]
fn unfinished_text_stays_in_the_field_until_it_is_complete() {
    let (td, mut harness) = opened(TWO, "item(title='a'");
    let path = shell(&td);
    focus(&mut harness, "Only when value");
    type_all(&mut harness, "Only when value", "f(y");
    let kept = TWO.replacen("where=x", "where=f", 1);
    assert_eq!(text_of(&harness, &path), kept);
    assert!(not_applied(&harness).unwrap().contains("expected `)`"));
    // Through a refresh, and an edit in another field after leaving this one.
    settle(&mut harness);
    focus(&mut harness, "title value");
    type_all(&mut harness, "title value", "q");
    settle(&mut harness);
    assert_eq!(value_of(&harness, "Only when value"), "f(y");
    assert!(not_applied(&harness).is_some());
    let kept = kept.replacen("'a'", "'q'", 1);
    assert_eq!(text_of(&harness, &path), kept);
    // Completed later, it is written.
    let node = harness
        .get_by_label("Details panel")
        .get_by_label("Only when value");
    node.focus();
    harness.run();
    harness.key_press(Key::End);
    type_char(&mut harness, "Only when value", ')');
    assert_eq!(not_applied(&harness), None);
    assert_eq!(
        text_of(&harness, &path),
        kept.replacen("where=f", "where=f(y)", 1)
    );
}

#[test]
fn unfinished_text_never_reaches_another_entry() {
    let (td, mut harness) = opened(TWO, "item(title='a'");
    let path = shell(&td);
    focus(&mut harness, "Only when value");
    type_all(&mut harness, "Only when value", "'zz");
    select_at(&mut harness, &path, "item(title='b'");
    assert_eq!(value_of(&harness, "Only when value"), "x");
    assert_eq!(not_applied(&harness), None);
    assert!(status_text(&harness).contains("Only when: unfinished text dropped: 'zz"));
    assert_eq!(text_of(&harness, &path), TWO);
    // Deleting the entry puts the next one in its place, at the same offset.
    select_at(&mut harness, &path, "item(title='a'");
    focus(&mut harness, "Only when value");
    type_all(&mut harness, "Only when value", "'zz");
    harness.state_mut().delete_selected();
    harness.run();
    assert_eq!(value_of(&harness, "title value"), "b");
    assert_eq!(value_of(&harness, "Only when value"), "x");
    assert_eq!(not_applied(&harness), None);
}

#[test]
fn undo_drops_unfinished_text_before_any_edit() {
    let (td, mut harness) = opened(TWO, "item(title='a'");
    let path = shell(&td);
    focus(&mut harness, "Only when value");
    type_all(&mut harness, "Only when value", "y+");
    let applied = TWO.replacen("where=x", "where=y", 1);
    let undo = |harness: &mut H| {
        harness.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        harness.run();
    };
    undo(&mut harness);
    assert_eq!(value_of(&harness, "Only when value"), "y");
    assert_eq!(text_of(&harness, &path), applied);
    undo(&mut harness);
    assert_eq!(value_of(&harness, "Only when value"), "x");
    assert_eq!(text_of(&harness, &path), TWO);
}

#[test]
fn unfinished_text_and_focus_survive_a_change_above_the_entry() {
    let (td, mut harness) = opened(TWO, "item(title='b'");
    let path = shell(&td);
    focus(&mut harness, "Only when value");
    type_all(&mut harness, "Only when value", "f(");
    // Save, so that the change on disk reloads.
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
    let now = format!("// new\n{}", text_of(&harness, &path));
    change_on_disk(&mut harness, &path, &now);
    settle(&mut harness);
    assert_eq!(value_of(&harness, "Only when value"), "f(");
    // Still typing into the same field.
    harness.event(eframe::egui::Event::Text("1)".into()));
    harness.run();
    assert_eq!(value_of(&harness, "Only when value"), "f(1)");
    assert_eq!(
        text_of(&harness, &path),
        format!(
            "// new\n{}",
            TWO.replacen("title='b' where=x", "title='b' where=f(1)", 1)
        )
    );
}

#[test]
fn a_change_of_the_value_itself_wins_over_unfinished_text() {
    let (td, mut harness) = opened(TWO, "item(title='a'");
    let path = shell(&td);
    focus(&mut harness, "Only when value");
    type_all(&mut harness, "Only when value", "'q");
    let now = TWO.replacen("where=x", "where=theirs", 1);
    change_on_disk(&mut harness, &path, &now);
    assert_eq!(value_of(&harness, "Only when value"), "theirs");
    assert!(status_text(&harness).contains("Only when: unfinished text dropped: 'q"));
    assert_eq!(text_of(&harness, &path), now);
}

#[test]
fn a_bad_glyph_code_is_marked() {
    let text = "item(title='a' image=\\uE0F3 cmd='c')\n";
    let (td, mut harness) = opened(text, "item(");
    focus(&mut harness, "image value");
    type_all(&mut harness, "image value", "E0G");
    assert!(not_applied(&harness).unwrap().contains("hex code"));
    assert_eq!(text_of(&harness, &shell(&td)), text.replace("E0F3", "00E0"));
}

#[test]
fn a_broken_value_is_left_to_the_text() {
    let text = "item(title='a' where=b && cmd='c')\n";
    let (td, mut harness) = opened(text, "item(");
    focus(&mut harness, "Only when value");
    type_all(&mut harness, "Only when value", "b");
    assert!(not_applied(&harness).unwrap().contains("syntax error"));
    // Nor does "Clear" take the text that followed.
    let row = harness.get_by_label("Details panel").get_by_label("where");
    row.get_by_label("Clear Only when").click();
    harness.run();
    assert_eq!(text_of(&harness, &shell(&td)), text);
    assert!(status_text(&harness).contains("Could not change Only when"));
}

fn save(harness: &mut H) {
    harness.key_press_modifiers(Modifiers::COMMAND, Key::S);
    harness.run();
}

#[test]
fn a_number_being_typed_is_saved() {
    let theme = "settings.showdelay=200\ntheme.border.padding = [1, 2]\n";
    let (td, mut harness) = opened(theme, "settings");
    let path = shell(&td);
    focus(&mut harness, "showdelay value number");
    type_all(&mut harness, "showdelay value number", "350");
    save(&mut harness);
    let on_disk = |path: &Path| std::fs::read_to_string(path).unwrap();
    assert_eq!(on_disk(&path), theme.replace("200", "350"));
    // Leaving the field changes nothing more.
    harness.key_press(Key::Enter);
    harness.run();
    assert!(
        !harness
            .state()
            .workspace()
            .unwrap()
            .doc(&path)
            .unwrap()
            .is_dirty()
    );
    // Typing it is one undo step.
    harness
        .state_mut()
        .workspace_mut()
        .unwrap()
        .doc_mut(&path)
        .unwrap()
        .undo();
    assert_eq!(text_of(&harness, &path), theme);

    // Box sides, and a property's number.
    select_at(&mut harness, &path, "theme.border");
    focus(&mut harness, "border.padding value 1");
    type_all(&mut harness, "border.padding value 1", "12");
    assert!(text_of(&harness, &path).contains("= [12, 2]"));
    let (td, mut harness) = opened("item(title='a' pos=1)\n", "item");
    focus(&mut harness, "pos value number");
    type_all(&mut harness, "pos value number", "23");
    save(&mut harness);
    assert_eq!(on_disk(&shell(&td)), "item(title='a' pos=23)\n");
}

/// The arrow keys go by one in a field for whole numbers, with bounds or without; dragging stays
/// as fine as it was.
#[test]
fn the_arrow_keys_step_whole_numbers() {
    for (text, field) in [
        ("settings.showdelay=200\n", "showdelay value number"),
        ("settings.priority=200\n", "priority value"),
        ("item(title='a' pos=200)\n", "pos value number"),
    ] {
        let (td, mut harness) = opened(text, &text[..4]);
        focus(&mut harness, field);
        for (key, now) in [
            (Key::ArrowUp, "201"),
            (Key::ArrowUp, "202"),
            (Key::ArrowDown, "201"),
        ] {
            harness.key_press(key);
            harness.run();
            let wanted = text.replace("200", now);
            assert_eq!(text_of(&harness, &shell(&td)), wanted, "{field}");
        }
        harness.key_press(Key::Tab);
        harness.run();
        let at = harness.get_by_label(field).rect().center();
        harness.drag_at(at);
        harness.run();
        harness.hover_at(at + eframe::egui::vec2(20.0, 0.0));
        harness.run();
        harness.drop_at(at + eframe::egui::vec2(20.0, 0.0));
        harness.run();
        let now = text_of(&harness, &shell(&td));
        let digits: String = now.chars().filter(char::is_ascii_digit).collect();
        let by = digits.parse::<i32>().unwrap() - 201;
        assert!((1..=4).contains(&by), "{field}: {now}");
    }
}

#[test]
fn closing_while_a_number_is_typed_asks_to_save() {
    let (_td, mut harness) = opened("settings.showdelay=200\n", "settings");
    focus(&mut harness, "showdelay value number");
    type_all(&mut harness, "showdelay value number", "350");
    request_close(&mut harness);
    assert!(sent_commands(&harness).contains(&ViewportCommand::CancelClose));
}

#[test]
fn a_backslash_before_an_umlaut_is_shown() {
    let text = "item(title=\"D:\\Über\" cmd='c')\n";
    let (td, mut harness) = opened(text, "item(");
    settle(&mut harness);
    assert_eq!(value_of(&harness, "title value"), "D:\\Über");
    assert_eq!(text_of(&harness, &shell(&td)), text);
}

/// A comma is the decimal sign in half of Europe.
#[test]
fn a_number_takes_a_comma() {
    for typed in ["2,5", "2.5", " 2,5 "] {
        let theme = "theme.border.padding = [1, 2]\n";
        let (td, mut harness) = opened(theme, "theme");
        focus(&mut harness, "border.padding value 1");
        type_all(&mut harness, "border.padding value 1", typed);
        harness.key_press(Key::Enter);
        harness.run();
        let now = text_of(&harness, &shell(&td));
        assert_eq!(now, "theme.border.padding = [2.5, 2]\n", "{typed:?}");
    }
}

/// What can't be read is not cut off at the part that can: the number is the one before, and it is
/// said.
#[test]
fn what_is_no_number_is_refused_in_sight() {
    let cases = [
        (
            "theme.border.padding = [7, 2]\n",
            "border.padding value 1",
            "2x5",
            "not a number; it stays 7",
        ),
        (
            "theme.border.padding = [7, 2]\n",
            "border.padding value 1",
            "1.234,5",
            "not a number; it stays 7",
        ),
        (
            "theme.border.padding = [7, 2]\n",
            "border.padding value 1",
            "inf",
            "not a number; it stays 7",
        ),
        (
            "settings.showdelay=200\n",
            "showdelay value number",
            "12,5",
            "not a whole number; it stays 200",
        ),
        (
            "item(title='a' pos=3)\n",
            "pos value number",
            "12.5",
            "not a whole number; it stays 3",
        ),
    ];
    for (text, field, typed, why) in cases {
        let (td, mut harness) = opened(text, &text[..4]);
        focus(&mut harness, field);
        type_all(&mut harness, field, typed);
        let why = format!("'{typed}' is {why}");
        for left in [false, true] {
            if left {
                harness.key_press(Key::Tab);
                harness.run();
            }
            assert_eq!(
                text_of(&harness, &shell(&td)),
                text,
                "{typed}, left: {left}"
            );
            let status = status_text(&harness);
            assert!(status.contains(&why), "{typed}, left: {left}: {status}");
        }
        // Once it can be read there is nothing to say any more.
        focus(&mut harness, field);
        type_all(&mut harness, field, "9");
        assert_ne!(text_of(&harness, &shell(&td)), text);
        assert!(!status_text(&harness).contains("it stays"));
    }
}

/// A number that is only begun, or a field that is emptied, is no mistake yet.
#[test]
fn a_number_that_is_begun_is_no_mistake() {
    let text = "theme.border.padding = [7, 2]\n";
    let field = "border.padding value 1";
    for typed in ["-", "2,", "", ","] {
        let (td, mut harness) = opened(text, "theme");
        focus(&mut harness, field);
        type_all(&mut harness, field, "8");
        harness.key_press(Key::Backspace);
        harness.run();
        type_all(&mut harness, field, typed);
        assert!(!status_text(&harness).contains("it stays"), "{typed:?}");
        if typed.is_empty() {
            harness.key_press(Key::Tab);
            harness.run();
            assert_eq!(text_of(&harness, &shell(&td)), text);
        }
    }
}

/// Text in two directions is laid out in parts; the caret, a selection and what is copied still go
/// by the text.
#[test]
fn a_title_in_two_directions_is_edited_like_any_other() {
    let title = "פתח VS Code (כאן) 12";
    let text = format!("item(title='{title}' cmd='c')\n");
    let (td, mut harness) = opened(&text, "item(");
    let field = "title value";
    focus(&mut harness, field);
    harness.event(Event::Copy);
    harness.run_steps(1);
    let copied = |h: &H| {
        let commands = &h.output().platform_output.commands;
        commands.iter().find_map(|c| match c {
            OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        })
    };
    assert_eq!(copied(&harness).as_deref(), Some(title));
    // Each step of the caret is one letter of the text, over the changes of direction too.
    harness.key_press(Key::Home);
    harness.run();
    for (at, letter) in title.chars().enumerate() {
        harness.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
        harness.run();
        harness.event(Event::Copy);
        harness.run_steps(1);
        assert_eq!(copied(&harness), Some(letter.to_string()), "{at}");
        harness.key_press(Key::ArrowRight);
        harness.run();
    }
    // Typing goes where the caret is.
    harness.key_press(Key::Home);
    for _ in 0..4 {
        harness.key_press(Key::ArrowRight);
    }
    harness.run();
    type_all(&mut harness, field, "MS ");
    let now = text.replace("VS Code", "MS VS Code");
    assert_eq!(text_of(&harness, &shell(&td)), now);
}

/// Text from right to left moves no caret in the lines below it.
#[test]
fn the_caret_below_a_right_to_left_title_is_at_its_letter() {
    let caret = |title: &str| {
        let text = format!("item(title='{title}' cmd='c')\nitem(title='b' cmd='d')\n");
        let (_td, mut harness) = opened(&text, "item(");
        open_tab(&mut harness, Tab::Text);
        type_in_editor(&mut harness, "");
        harness
            .state_mut()
            .set_cursor_byte(text.find("='b'").unwrap());
        harness.run_steps(4);
        let ime = harness.output().platform_output.ime;
        ime.expect("the editor has the focus").cursor_rect
    };
    assert_eq!(caret("פתח את זה VS Code"), caret("Open"));
}
