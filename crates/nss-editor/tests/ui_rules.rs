//! The Rules tab: its three kinds, their lists and the form beside them.

mod common;

use common::*;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{Key, Modifiers, Pos2, Rect, vec2};
use egui_kittest::Node;
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::Tab;

const THREE: &str =
    "modify(find='pin*' menu='T' pos=top)\nremove(find='cut')\nmodify(find='copy' title='X')\n";

/// The files opened in Rules.
fn rules(files: &[(&str, &str)]) -> (tempfile::TempDir, H) {
    let bytes: Vec<(&str, &[u8])> = files.iter().map(|(f, t)| (*f, t.as_bytes())).collect();
    let (td, mut h) = project(&bytes);
    h.state_mut().set_scenario("File");
    open_tab(&mut h, Tab::Rules);
    (td, h)
}

fn one(text: &str) -> (tempfile::TempDir, H) {
    rules(&[("shell.nss", text)])
}

fn list<'h>(h: &'h H, name: &'h str) -> Node<'h> {
    h.get_by_role_and_label(Role::ListBox, name)
}

fn rows_of<'h>(h: &'h H, name: &'h str) -> Vec<Node<'h>> {
    let all = list(h, name).children_recursive();
    all.filter(|n| n.accesskit_node().role() == Role::ListBoxOption)
        .collect()
}

/// The rows of a list: the name and what is said of it.
fn rows(h: &H, name: &str) -> Vec<(String, String)> {
    let texts = |n: Node| {
        let n = n.accesskit_node();
        (
            n.label().unwrap_or_default(),
            n.description().unwrap_or_default(),
        )
    };
    rows_of(h, name).into_iter().map(texts).collect()
}

fn names(h: &H, name: &str) -> Vec<String> {
    rows(h, name).into_iter().map(|(n, _)| n).collect()
}

fn row<'h>(h: &'h H, name: &'h str) -> Node<'h> {
    let all = h.query_all_by_role_and_label(Role::ListBoxOption, name);
    all.last().unwrap_or_else(|| panic!("no row {name}"))
}

fn click_row(h: &mut H, name: &str) {
    row(h, name).click();
    h.run();
}

fn is_selected(h: &H, name: &str) -> bool {
    row(h, name).accesskit_node().is_selected() == Some(true)
}

fn button(h: &mut H, name: &str) {
    h.get_by_role_and_label(Role::Button, name).click();
    h.run();
}

fn press(h: &mut H, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run();
}

fn text_of(h: &H, file: &str) -> String {
    let ws = h.state().workspace().unwrap();
    ws.doc(&ws.root().join(file)).unwrap().text().to_string()
}

fn text(h: &H) -> String {
    text_of(h, "shell.nss")
}

fn selected(h: &H) -> String {
    let Some(sel) = h.state().selection() else {
        return String::new();
    };
    let ws = h.state().workspace().unwrap();
    ws.doc(&sel.file).unwrap().text()[sel.range].to_string()
}

fn has(h: &H, text: &str) -> bool {
    h.query_by_label_contains(text).is_some()
}

fn focused_field(h: &H) -> Option<String> {
    let mut all = h.root().children_recursive();
    all.find(|n| n.is_focused())
        .and_then(|n| n.accesskit_node().label())
}

fn about(h: &H, list: &str, name: &str) -> String {
    let all = rows(h, list);
    let found = all.iter().find(|(n, _)| n == name);
    found
        .unwrap_or_else(|| panic!("{name} in {all:?}"))
        .1
        .clone()
}

#[test]
fn a_row_says_which_entries_and_what_happens_to_them() {
    let (_td, h) = one("$greet = 'Hello'\nmodify(find='copy' title=greet)\n\
         modify(find='cut' title=this.title+'!')\n\
         modify(where=this.id(id.send_to, id.share, id.cut, id.copy, id.edit) menu=title.more_options)\n\
         remove(find='edit')\n");
    let said: Vec<(String, String)> = rows(&h, "Rules");
    let which: Vec<&str> = said.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        which,
        ["copy", "cut", "Send to, Share, Cut and 2 more", "edit"]
    );
    for (i, what) in [
        "Rename to 'Hello'",
        "Give another title",
        "Move to More options",
        "Hide",
    ]
    .into_iter()
    .enumerate()
    {
        assert!(said[i].1.starts_with(what), "{:?}", said[i]);
    }
}

/// What an expression comes to at the shown right-click is not what the rule does.
#[test]
fn only_what_is_always_so_is_said() {
    let (_td, mut h) = one("$many = sel.count > 0\n$here = sel.name\n$name = 'Fixed'\n\
         modify(find='a' vis=key.shift())\nmodify(find='b' vis=if(sel.count>0, 'hidden', 'normal'))\n\
         modify(find='c' vis=many)\nmodify(find='d' title=sel.name)\nmodify(find='e' title=here)\n\
         modify(find='f' menu=sel.name)\nmodify(find='g' pos=sel.count)\n\
         modify(find=sel.name tip='t')\nmodify(find='i' in=sel.name tip='t')\n\
         modify(find='j' title='@sel.name')\nmodify(find='k' title=name)\n\
         modify(find='l' menu=title.more_options)\nmodify(find='m' sep=if(sel.count>0, none, both))\n");
    h.set_size(vec2(1280.0, 1200.0));
    h.run();
    let condition = "Hide or show, by a condition";
    for (which, what) in [
        ("a", condition),
        ("b", condition),
        ("c", condition),
        ("d", "Give another title"),
        ("e", "Give another title"),
        ("f", "Move to another menu"),
        ("g", "Put at a set place"),
        ("sel.name", "Change the tooltip"),
        ("i in sel.name", "Change the tooltip"),
        ("j", "Give another title"),
        ("k", "Rename to 'Fixed'"),
        ("l", "Move to More options"),
        ("m", "Set the lines beside it"),
    ] {
        let said = about(&h, "Rules", which);
        assert!(said.starts_with(what), "{which}: {said}");
    }
    // The heading, too.
    click_row(&mut h, "a");
    assert!(has(&h, "Hide or show a"));
}

/// Worked out once per build, and only for what is in sight.
#[test]
fn a_long_list_draws_what_is_in_sight_once() {
    let text: String = (0..3000)
        .map(|i| format!("modify(find='x{i}' title='a'+'{i}')\n"))
        .collect();
    let (_td, mut h) = one(&text);
    assert!(rows(&h, "Rules").len() < 40);
    let count = h.state().preview().field_evaluations();
    assert!(count < 80, "{count}");
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(h.state().preview().field_evaluations(), count);
    // The keyboard gets to the others.
    click_row(&mut h, "x1");
    press(&mut h, Modifiers::NONE, Key::End);
    assert!(is_selected(&h, "x2999"));
    assert_eq!(focused_field(&h).as_deref(), Some("x2999"));
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    assert!(selected(&h).contains("'x2998'"));
}

#[test]
fn the_numbers_match_the_lists() {
    let (_td, mut h) = fixture();
    open_tab(&mut h, Tab::Rules);
    for (kind, about) in [
        ("Rules", "Change Windows' entries"),
        ("Variables", "Names you can reuse"),
        ("Images", "Icons with a name"),
    ] {
        let kinds = rows(&h, "Rules and names");
        let (_, said) = kinds.iter().find(|(n, _)| n == kind).unwrap();
        let count: usize = said
            .strip_prefix(about)
            .unwrap()
            .trim_start_matches(", ")
            .parse()
            .unwrap();
        list(&h, "Rules and names").get_by_label(kind).click();
        h.run();
        // Each row once, with the keyboard: a long list draws only what is in sight.
        let first = names(&h, kind)[0].clone();
        click_row(&mut h, &first);
        let mut seen = 1;
        let mut last = h.state().selection().cloned();
        loop {
            press(&mut h, Modifiers::NONE, Key::ArrowDown);
            let now = h.state().selection().cloned();
            if now == last {
                break;
            }
            (seen, last) = (seen + 1, now);
        }
        assert_eq!(seen, count, "{kind}");
    }
}

#[test]
fn rules_and_variables_inside_a_submenu_are_listed_with_its_name() {
    let (_td, mut h) = rules(&[
        (
            "shell.nss",
            "modify(find='a' tip='t')\nmenu(title='&Tools') {\n $inner = 1\n modify(find='b' tip='t')\n \
             menu(title='Git') { remove(find='c') }\n}\nimport 'more.nss'\nmodify(find='e' tip='t')\n",
        ),
        ("more.nss", "remove(find='d')\n"),
        ("loose.nss", "remove(find='never read')\n"),
    ]);
    assert_eq!(names(&h, "Rules"), ["a", "b", "c", "d", "e"]);
    assert!(about(&h, "Rules", "b").contains("in Tools"));
    assert!(about(&h, "Rules", "c").contains("in Tools / Git"));
    assert!(about(&h, "Rules", "d").contains("more.nss"));
    assert!(!about(&h, "Rules", "a").contains("shell.nss"));
    // Its form is here, too, and so is the row when it is asked for from another tab.
    click_row(&mut h, "c");
    assert_eq!(h.state().tab(), Tab::Rules);
    let sel = h.state().selection().cloned().unwrap();
    open_tab(&mut h, Tab::Menu);
    h.state_mut().select(sel);
    h.run();
    assert_eq!(h.state().tab(), Tab::Rules);
    assert!(is_selected(&h, "c"));
    click_row(&mut h, "Variables");
    assert_eq!(names(&h, "Variables"), ["$inner"]);
    assert!(about(&h, "Variables", "$inner").contains("1 · in Tools"));
}

/// What Shell doesn't read is in no list: its text opens.
#[test]
fn a_rule_of_a_file_that_is_not_read_opens_in_text() {
    let (td, mut h) = rules(&[("shell.nss", THREE), ("loose.nss", "remove(find='q')\n")]);
    h.state_mut().select(nss_editor::app::Selection {
        file: td.path().join("loose.nss"),
        range: rowan::TextRange::new(0.into(), 16.into()),
    });
    h.run();
    assert_eq!(h.state().tab(), Tab::Text);
    assert!(selected(&h).starts_with("remove"));
}

#[test]
fn a_rule_that_does_nothing_here_says_so() {
    let (_td, mut h) = one(
        "modify(find='\"cut\"' tip='t')\nmodify(find='no such entry' tip='t')\n\
         modify(type='dir' find='copy' tip='t')\nmodify(find='\"edit\"' where=false tip='t')\n",
    );
    let first = about(&h, "Rules", "\"cut\"");
    assert_eq!(first, "Change the tooltip");
    let none = about(&h, "Rules", "no such entry");
    assert!(none.contains("Changes nothing here"), "{none}");
    assert!(
        none.contains("No entry of this menu has such a name"),
        "{none}"
    );
    assert!(about(&h, "Rules", "copy").contains("Only applies on folders"));
    assert!(about(&h, "Rules", "\"edit\", where false").contains("Left out by Only when"));
    // The form says it, too, or what it changes.
    click_row(&mut h, "\"cut\"");
    assert!(has(&h, "Changes now: Cut"));
    click_row(&mut h, "no such entry");
    assert!(has(&h, "Changes nothing here"));
    // It is about this right-click.
    h.state_mut().set_scenario("Folder");
    h.run();
    assert!(!about(&h, "Rules", "copy").contains("Only applies"));
}

#[test]
fn what_it_changes_is_cut_to_a_few() {
    let (_td, mut h) = one("modify(find='*' tip='t')\n");
    click_row(&mut h, "All entries");
    let said = h.get_by_label_contains("Changes now: ");
    let said = said.accesskit_node().label().or(said.value()).unwrap();
    assert!(said.contains(" more"), "{said}");
    assert!(said.matches(", ").count() <= 6, "{said}");
}

#[test]
fn the_form_of_a_rule() {
    let (_td, mut h) = one(
        "remove(find='a')\nmodify(mode='multiple' type='file' find='pin*' menu='T' pos=top tip='x' where=1)\n",
    );
    click_row(&mut h, "pin*, where 1");
    let form = h.get_by_label("Details panel");
    for part in [
        "Move pin*, where 1",
        "Finds entries named",
        "To the submenu",
        "Applies on",
        "Only when",
        "Place",
        "Add property",
        "Move up",
        "Move down",
        "Delete rule",
        "shell.nss:2",
    ] {
        assert!(form.query_by_label(part).is_some(), "{part}");
    }
    for set in ["mode", "type", "find", "menu", "pos", "tip", "where"] {
        assert!(form.query_by_label(set).is_some(), "{set}");
    }
    for gone in ["Details", "Basic", "title", "image", "Shows on"] {
        assert!(form.query_by_label(gone).is_none(), "{gone}");
    }
    h.get_by_label("shell.nss:2").click_accesskit();
    h.run();
    assert_eq!(h.state().tab(), Tab::Text);
}

fn type_text(h: &mut H, text: &str) {
    for c in text.chars() {
        h.event(eframe::egui::Event::Text(c.to_string()));
        h.step();
    }
    h.run();
}

/// A new rule asks first what it is to find: nothing is written before.
#[test]
fn a_new_rule_is_written_with_its_first_word() {
    let (_td, mut h) = one(THREE);
    click_row(&mut h, "cut");
    button(&mut h, "Add to Rules");
    assert_eq!(text(&h), THREE);
    assert_eq!(focused_field(&h).as_deref(), Some("Finds entries named"));
    // Nothing is selected that a key could act on.
    press(&mut h, Modifiers::ALT, Key::ArrowUp);
    assert_eq!(text(&h), THREE);
    type_text(&mut h, "send to");
    let new = "remove(find='cut')\nmodify(find='send to' vis=normal)\nmodify(find='copy'";
    assert!(text(&h).contains(new), "{}", text(&h));
    assert_eq!(focused_field(&h).as_deref(), Some("find value"));
    settle(&mut h);
    assert!(is_selected(&h, "send to"));
    // One step back.
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(text(&h), THREE);
}

/// A pattern that fits everything is a start, not a rule.
#[test]
fn a_new_rule_does_not_find_everything_on_the_way() {
    let missing = "Type part of a title";
    for (typed, written) in [("*as path", "*a"), ("!\"x\"", "!\"x"), ("* | *b", "* | *b")] {
        let (_td, mut h) = one(THREE);
        button(&mut h, "Add to Rules");
        let mut so_far = String::new();
        for c in typed.chars() {
            so_far.push(c);
            type_text(&mut h, &c.to_string());
            let is_enough = so_far.len() >= written.len();
            assert_eq!(
                text(&h) != THREE,
                is_enough && typed != "* | *b",
                "{so_far}"
            );
            assert_eq!(has(&h, missing), text(&h) == THREE, "{so_far}");
            assert!(!text(&h).contains("find='*'"), "{so_far}");
        }
        if typed != "* | *b" {
            assert!(
                text(&h).contains(&format!("find='{typed}'")),
                "{}",
                text(&h)
            );
        }
    }
}

#[test]
fn a_new_rule_can_be_left() {
    let (_td, mut h) = one(THREE);
    button(&mut h, "Add to Rules");
    button(&mut h, "Cancel");
    assert_eq!(text(&h), THREE);
    assert!(h.query_by_label("Finds entries named").is_none());
    button(&mut h, "Add to Rules");
    click_row(&mut h, "cut");
    assert!(h.query_by_label("New rule").is_none());
    assert!(is_selected(&h, "cut"));
}

#[test]
fn adding_and_deleting_in_each_list() {
    let start = "modify(find='a' tip='t')\n$v = 1\n@pic = \\uE115\nitem(title='x')\n";
    for (kind, add, name, first, removes) in [
        (
            "Variables",
            "Add to Variables",
            "$new_var",
            "$v",
            "Delete variable",
        ),
        (
            "Images",
            "Add to Images",
            "@new_image",
            "@pic",
            "Delete image",
        ),
        ("Rules", "Add to Rules", "b", "a", "Delete rule"),
    ] {
        let (_td, mut h) = one(start);
        click_row(&mut h, kind);
        button(&mut h, add);
        if kind == "Rules" {
            type_text(&mut h, "b");
        } else {
            assert_eq!(focused_field(&h).as_deref(), Some("name value"), "{kind}");
        }
        settle(&mut h);
        assert_eq!(names(&h, kind), [first, name], "{kind}");
        assert!(is_selected(&h, name), "{kind}");
        // It is under the others, and the neighbour comes after it.
        button(&mut h, removes);
        settle(&mut h);
        assert_eq!(text(&h), start, "{kind}");
        assert!(is_selected(&h, first), "{kind}");
        assert_eq!(focused_field(&h).as_deref(), Some(first), "{kind}");
        press(&mut h, Modifiers::NONE, Key::Delete);
        settle(&mut h);
        assert!(h.query_by_role_and_label(Role::ListBox, kind).is_none());
        assert!(has(&h, "Add makes one"), "{kind}");
        assert!(h.state().selection().is_none(), "{kind}");
        assert!(
            list(&h, "Rules and names")
                .query_by_label(kind)
                .unwrap()
                .accesskit_node()
                .is_selected()
                == Some(true)
        );
        press(&mut h, Modifiers::COMMAND, Key::Z);
        settle(&mut h);
        assert_eq!(text(&h), start, "{kind}");
    }
}

/// What is typed first is the whole name.
#[test]
fn a_new_variable_gets_its_name() {
    let (_td, mut h) = one("$v = 1\n");
    click_row(&mut h, "Variables");
    button(&mut h, "Add to Variables");
    type_text(&mut h, "size");
    assert_eq!(text(&h), "$v = 1\n$size = ''\n");
    // What is no name stays in the field with the reason.
    type_text(&mut h, " 2");
    assert_eq!(text(&h), "$v = 1\n$size = ''\n");
    assert!(has(&h, "not applied: a name has letters"));
}

/// Of the rules only, also over what is between them, and on into the next file.
#[test]
fn after_deleting_the_next_of_its_kind_is_selected() {
    let (_td, mut h) = rules(&[
        (
            "shell.nss",
            "modify(find='a' tip='t')\nitem(title='x')\nremove(find='b')\nimport 'c.nss'\n",
        ),
        ("c.nss", "remove(find='c')\n"),
    ]);
    click_row(&mut h, "a");
    for next in ["b", "c"] {
        press(&mut h, Modifiers::NONE, Key::Delete);
        settle(&mut h);
        assert!(is_selected(&h, next), "{next}");
    }
}

/// As the list has them, not as the files do.
#[test]
fn after_deleting_the_next_row_is_selected_in_another_file_too() {
    let (_td, mut h) = rules(&[
        (
            "shell.nss",
            "remove(find='a')\nimport 'c.nss'\nremove(find='b')\n",
        ),
        ("c.nss", "remove(find='c')\n"),
    ]);
    click_row(&mut h, "a");
    for next in ["c", "b"] {
        press(&mut h, Modifiers::NONE, Key::Delete);
        settle(&mut h);
        assert!(is_selected(&h, next), "{next}");
    }
}

/// A file that is imported twice has its rules twice.
#[test]
fn the_keys_go_past_a_rule_that_is_there_twice() {
    let (_td, mut h) = rules(&[
        (
            "shell.nss",
            "remove(find='a')\nimport 'p.nss'\nimport 'p.nss'\nremove(find='z')\n",
        ),
        ("p.nss", "remove(find='p')\n"),
    ]);
    assert_eq!(names(&h, "Rules"), ["a", "p", "p", "z"]);
    let at = |h: &H| {
        let all = rows_of(h, "Rules");
        let mut all = all.iter().map(|r| r.accesskit_node().is_selected());
        all.position(|s| s == Some(true))
    };
    click_row(&mut h, "a");
    for (key, place) in [
        (Key::ArrowDown, 1),
        (Key::ArrowDown, 2),
        (Key::ArrowDown, 3),
        (Key::ArrowUp, 2),
        (Key::ArrowUp, 1),
        (Key::ArrowUp, 0),
    ] {
        press(&mut h, Modifiers::NONE, key);
        settle(&mut h);
        assert_eq!(at(&h), Some(place));
    }
    // It stays so over a build.
    rows_of(&h, "Rules")[2].click();
    h.run();
    h.state_mut().set_scenario("Folder");
    settle(&mut h);
    assert_eq!(at(&h), Some(2));
}

/// In words; Shell's own is in the tooltip and the text.
#[test]
fn the_place_is_in_words() {
    let (_td, mut h) = one("modify(find='a' pos=top)\nmodify(find='b' pos=2)\n");
    click_row(&mut h, "a");
    let value = |h: &H| h.get_by_label("pos value").accesskit_node().value();
    assert_eq!(value(&h).as_deref(), Some("First"));
    h.get_by_label("pos value").hover();
    for _ in 0..60 {
        h.step();
    }
    assert!(has(&h, "pos=top"));
    h.get_by_label("pos value").click();
    h.run();
    for word in ["Automatic", "In the middle", "Last", "At a number"] {
        assert!(h.query_by_label(word).is_some(), "{word}");
    }
    h.get_by_label("Last").click();
    h.run();
    assert!(text(&h).contains("find='a' pos=bottom"), "{}", text(&h));
    settle(&mut h);
    click_row(&mut h, "b");
    assert_eq!(value(&h).as_deref(), Some("At a number"));
}

/// Words the grid doesn't have are in it as long as they are set.
#[test]
fn every_type_that_is_set_shows_and_can_go() {
    let (_td, mut h) = one("modify(type='dir.back|~drive.back|file' find='a' tip='t')\n");
    h.set_size(vec2(1280.0, 1000.0));
    click_row(&mut h, "a");
    let said = |h: &H, name: &str| {
        let form = h.get_by_label("Details panel");
        let n = form.query_by_label(name)?;
        let n = n.accesskit_node();
        Some((
            n.toggled() == Some(Toggled::True),
            n.description().unwrap_or_default(),
        ))
    };
    assert_eq!(
        said(&h, "dir.back"),
        Some((true, "included: click to exclude".into()))
    );
    assert_eq!(
        said(&h, "drive.back"),
        Some((true, "excluded: click to remove".into()))
    );
    assert_eq!(
        said(&h, "file"),
        Some((true, "included: click to exclude".into()))
    );
    assert_eq!(
        said(&h, "dir"),
        Some((false, "not listed: click to include".into()))
    );
    h.get_by_label("drive.back").click();
    h.run();
    assert!(text(&h).contains("type='dir.back|file'"), "{}", text(&h));
    assert_eq!(said(&h, "drive.back"), None);
    for _ in 0..2 {
        settle(&mut h);
        h.get_by_label("dir.back").click();
        h.run();
    }
    assert!(text(&h).contains("type='file'"), "{}", text(&h));
}

#[test]
fn an_empty_list_says_what_it_is_for() {
    let (_td, mut h) = one("item(title='x')\n");
    assert!(has(
        &h,
        "A rule hides, moves, renames or changes entries of Windows"
    ));
    click_row(&mut h, "Variables");
    assert!(has(&h, "A variable is a value with a name"));
    click_row(&mut h, "Images");
    assert!(has(&h, "An image is an icon with a name"));
}

fn drag(h: &mut H, from: Pos2, to: Pos2) {
    h.drag_at(from);
    h.run();
    h.hover_at(from + vec2(0.0, 12.0));
    h.run();
    h.hover_at(to);
    h.run();
}

fn upper(r: Rect) -> Pos2 {
    r.center() - vec2(0.0, r.height() * 0.3)
}

fn lower(r: Rect) -> Pos2 {
    r.center() + vec2(0.0, r.height() * 0.3)
}

#[test]
fn dragging_a_rule_changes_the_order() {
    let (_td, mut h) = one(THREE);
    let (from, to) = (
        row(&h, "copy").rect().center(),
        upper(row(&h, "pin*").rect()),
    );
    drag(&mut h, from, to);
    h.drop_at(to);
    h.run();
    settle(&mut h);
    assert_eq!(names(&h, "Rules"), ["copy", "pin*", "cut"]);
    assert!(is_selected(&h, "copy"));
    assert!(text(&h).starts_with("modify(find='copy'"));
    // Below the last row is after it.
    let (from, to) = (
        row(&h, "copy").rect().center(),
        row(&h, "cut").rect().center_bottom(),
    );
    let to = to + vec2(0.0, 60.0);
    drag(&mut h, from, to);
    h.drop_at(to);
    h.run();
    settle(&mut h);
    assert_eq!(names(&h, "Rules"), ["pin*", "cut", "copy"]);
}

#[test]
fn a_rule_is_dragged_to_another_file() {
    let (_td, mut h) = rules(&[
        ("shell.nss", "remove(find='a')\nimport 'b.nss'\n"),
        ("b.nss", "remove(find='b')\n"),
    ]);
    let (from, to) = (row(&h, "a").rect().center(), lower(row(&h, "b").rect()));
    drag(&mut h, from, to);
    h.drop_at(to);
    h.run();
    settle(&mut h);
    assert_eq!(text_of(&h, "b.nss"), "remove(find='b')\nremove(find='a')\n");
    assert!(!text(&h).contains("remove"));
}

/// The keys act on the row with the focus, and the focus goes along with it.
#[test]
fn keys_move_the_focused_rule() {
    let (_td, mut h) = one(THREE);
    click_row(&mut h, "copy");
    for (key, order) in [
        (Key::ArrowUp, ["pin*", "copy", "cut"]),
        (Key::ArrowUp, ["copy", "pin*", "cut"]),
        (Key::ArrowDown, ["pin*", "copy", "cut"]),
    ] {
        press(&mut h, Modifiers::ALT, key);
        settle(&mut h);
        assert_eq!(names(&h, "Rules"), order);
        assert_eq!(focused_field(&h).as_deref(), Some("copy"));
        assert!(is_selected(&h, "copy"));
    }
    // One that got the focus without being selected.
    row(&h, "cut").focus();
    h.run();
    press(&mut h, Modifiers::NONE, Key::Delete);
    settle(&mut h);
    assert_eq!(names(&h, "Rules"), ["pin*", "copy"]);
}

/// Pressed twice before the list has the first change.
#[test]
fn a_rule_is_moved_twice_in_a_moment() {
    let (_td, mut h) = one(THREE);
    click_row(&mut h, "copy");
    hold_refresh(&mut h);
    for _ in 0..2 {
        h.key_press_modifiers(Modifiers::ALT, Key::ArrowUp);
        h.step();
    }
    assert!(text(&h).starts_with("modify(find='copy'"), "{}", text(&h));
}

#[test]
fn a_file_with_errors_refuses() {
    let (td, mut h) = one(THREE);
    click_row(&mut h, "cut");
    let broken = THREE.replace("remove(find='cut')", "remove(find='cut'");
    change_on_disk(&mut h, &td.path().join("shell.nss"), &broken);
    settle(&mut h);
    let note = "shell.nss has errors; the menu shows its last good version";
    click_row(&mut h, "pin*");
    assert!(status_text(&h).contains(note), "{}", status_text(&h));
    assert!(
        h.get_by_label("Details panel")
            .query_by_label(note)
            .is_some()
    );
    for key in [Key::Delete, Key::ArrowDown] {
        press(&mut h, Modifiers::NONE, key);
        assert_eq!(text(&h), broken);
        assert!(h.state().selection().is_none());
    }
    button(&mut h, "Add to Rules");
    type_text(&mut h, "x");
    assert_eq!(text(&h), broken);
    assert!(status_text(&h).contains(note));
}

/// The row that was clicked before is not selected any more once it can be.
#[test]
fn a_new_rule_stays_when_the_file_has_no_errors_any_more() {
    let (td, mut h) = one(THREE);
    let file = td.path().join("shell.nss");
    let broken = THREE.replace("remove(find='cut')", "remove(find='cut'");
    change_on_disk(&mut h, &file, &broken);
    settle(&mut h);
    click_row(&mut h, "pin*");
    button(&mut h, "Add to Rules");
    type_text(&mut h, "send");
    change_on_disk(&mut h, &file, THREE);
    settle(&mut h);
    assert_eq!(focused_field(&h).as_deref(), Some("Finds entries named"));
    let field = h.get_by_role_and_label(Role::TextInput, "Finds entries named");
    assert_eq!(field.value().as_deref(), Some("send"));
    assert!(h.state().selection().is_none());
    type_text(&mut h, " to");
    assert!(text(&h).contains("find='send to'"), "{}", text(&h));
}

#[test]
fn enter_goes_to_the_fields_and_escape_back() {
    let (_td, mut h) = one(THREE);
    click_row(&mut h, "cut");
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(focused_field(&h).as_deref(), Some("find value"));
    press(&mut h, Modifiers::NONE, Key::Escape);
    assert_eq!(focused_field(&h).as_deref(), Some("cut"));
}

#[test]
fn a_row_has_the_menu_of_its_entry() {
    let (_td, mut h) = one(THREE);
    row(&h, "cut").click_secondary();
    h.run();
    assert!(is_selected(&h, "cut"));
    h.get_by_label("Duplicate Ctrl+D").click();
    h.run();
    assert_eq!(text(&h).matches("remove(find='cut')").count(), 2);
}

/// What it shows makes the form neither wider nor narrower.
#[test]
fn the_form_keeps_its_width() {
    let (_td, mut h) = one(THREE);
    h.set_size(vec2(1280.0, 800.0));
    open_tab(&mut h, Tab::Menu);
    open_tab(&mut h, Tab::Rules);
    // The heading's button is beside the form's edge.
    let edge = |h: &H| h.get_by_label("Add to Rules").rect().right();
    let before = edge(&h);
    assert!((1280.0 - before - 380.0).abs() < 40.0, "{before}");
    click_row(&mut h, "cut");
    assert_eq!(edge(&h), before);
    button(&mut h, "Add to Rules");
    assert_eq!(edge(&h), before);
}

#[test]
fn a_narrow_window_shows_one_column() {
    let (_td, mut h) = one(THREE);
    h.set_size(vec2(640.0, 400.0));
    h.run();
    let shown = |h: &H| {
        let lists = |n| h.query_by_role_and_label(Role::ListBox, n).is_some();
        let form = h.query_by_label("Details panel").is_some();
        (lists("Rules and names"), lists("Rules"), form)
    };
    assert_eq!(shown(&h), (true, false, false));
    click_row(&mut h, "Rules");
    assert_eq!(shown(&h), (false, true, false));
    click_row(&mut h, "cut");
    assert_eq!(shown(&h), (false, false, true));
    button(&mut h, "Back to Rules");
    assert_eq!(shown(&h), (false, true, false));
    assert_eq!(focused_field(&h).as_deref(), Some("cut"));
    // The arrows go on in the list, Enter opens.
    press(&mut h, Modifiers::NONE, Key::ArrowUp);
    assert_eq!(shown(&h), (false, true, false));
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(shown(&h), (false, false, true));
    button(&mut h, "Back to Rules");
    button(&mut h, "Back to Rules and names");
    assert_eq!(shown(&h), (true, false, false));
    assert_eq!(focused_field(&h).as_deref(), Some("Rules"));
    // What is asked for elsewhere shows at its row, and a new one its form.
    click_row(&mut h, "Rules");
    button(&mut h, "Add to Rules");
    assert_eq!(shown(&h), (false, false, true));
}

/// Each kind says what to choose, in the words the other lists use.
#[test]
fn a_list_with_nothing_chosen_says_what_to_choose() {
    let (_td, mut h) = one("$a=1\n@x=\\uE17C\nremove(find='cut')\n");
    for (kind, thing) in [
        ("Rules", "rule"),
        ("Variables", "variable"),
        ("Images", "image"),
    ] {
        open_kind(&mut h, kind);
        let said = format!(
            "Choose a{} {thing} to see and change it.",
            if thing == "image" { "n" } else { "" }
        );
        assert!(has(&h, &said), "{}", text_in(&h, "Details panel"));
    }
}

/// `pos` is called the same in a rule and in an entry of the menu.
#[test]
fn the_place_has_one_name() {
    let (_td, mut h) = one("modify(find='cut' pos=top)\nitem(title='a' pos=top cmd='a')\n");
    click_row(&mut h, "cut");
    assert!(text_in(&h, "Details panel").contains("Place"));
    menu_row(&mut h, "a").click();
    h.run();
    let said = text_in(&h, "Details panel");
    assert!(
        said.contains("Place") && !said.contains("Position"),
        "{said}"
    );
}
