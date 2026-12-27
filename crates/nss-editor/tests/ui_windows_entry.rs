//! The details of one of Windows' own entries: hiding, renaming and moving it with a rule.

mod common;

use std::path::PathBuf;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Event, Key, Modifiers, vec2};
use egui_kittest::Node;
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Tab};

struct Entry {
    td: tempfile::TempDir,
    h: H,
}

/// A project of one `shell.nss`, with Windows' entry `row` selected in the columns.
fn entry(text: &str, row: &str) -> Entry {
    entry_of(&[("shell.nss", text)], row)
}

fn entry_of(files: &[(&str, &str)], row: &str) -> Entry {
    let td = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let path = td.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let mut h = harness_as_started(App::new(Some(td.path().to_path_buf()), None));
    h.set_size(vec2(1280.0, 1200.0));
    h.run();
    let mut e = Entry { td, h };
    e.choose(row);
    e
}

impl Entry {
    fn choose(&mut self, row: &str) {
        column_row(&self.h, row).click();
        self.h.run();
    }

    fn path(&self, name: &str) -> PathBuf {
        self.td.path().join(name)
    }

    fn text_of(&self, name: &str) -> String {
        let ws = self.h.state().workspace().unwrap();
        ws.doc(&self.path(name)).unwrap().text().to_string()
    }

    fn text(&self) -> String {
        self.text_of("shell.nss")
    }

    fn details(&self) -> Node<'_> {
        self.h.get_by_label("Inspector")
    }

    fn button<'a>(&'a self, name: &'a str) -> Node<'a> {
        self.details().get_by_role_and_label(Role::Button, name)
    }

    fn has_button(&self, name: &str) -> bool {
        let mut found = self.details().query_all_by_role(Role::Button);
        found.any(|n| n.accesskit_node().label().as_deref() == Some(name))
    }

    /// Clicks a button of the details, and waits for the menu that gives.
    fn press(&mut self, name: &str) {
        self.button(name).click();
        self.h.run();
        settle(&mut self.h);
    }

    fn key(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run();
    }

    fn title(&self) -> Node<'_> {
        self.details()
            .get_by_role_and_label(Role::TextInput, "Title")
    }

    /// Types over what is selected in the title field.
    fn type_title(&mut self, text: &str) {
        self.h.event(Event::Text(text.to_string()));
        self.h.run();
    }

    fn rename(&mut self, to: &str) {
        self.press("Rename it");
        self.type_title(to);
        self.key(Key::Enter);
        settle(&mut self.h);
    }

    /// Picks `choice` in the list `name` of the details.
    fn pick(&mut self, name: &str, choice: &str) {
        self.details()
            .get_by_role_and_label(Role::ComboBox, name)
            .click();
        self.h.run();
        self.h.get_by_role_and_label(Role::Button, choice).click();
        self.h.run();
    }

    /// The choices of the list `name`.
    fn choices(&mut self, name: &str) -> Vec<String> {
        let before = self.buttons();
        self.details()
            .get_by_role_and_label(Role::ComboBox, name)
            .click();
        self.h.run();
        let now = self.buttons();
        self.key(Key::Escape);
        now.into_iter().filter(|b| !before.contains(b)).collect()
    }

    fn buttons(&self) -> Vec<String> {
        let all = self.h.query_all_by_role(Role::Button);
        all.filter_map(|n| n.accesskit_node().label()).collect()
    }

    /// Whether a line of the details has `part`.
    fn says(&self, part: &str) -> bool {
        self.lines().iter().any(|l| l.contains(part))
    }

    fn lines(&self) -> Vec<String> {
        let nodes = self.details().children_recursive();
        nodes
            .filter_map(|n| {
                let n = n.accesskit_node();
                n.value().or_else(|| n.label())
            })
            .collect()
    }

    /// The rows of the menu `name`, without the marks.
    fn rows(&self, name: &str) -> Vec<String> {
        let label = format!("Entries of {name}");
        let list = self.h.get_by_label(&label);
        let rows = list.query_all_by_role(Role::ListBoxOption);
        rows.filter_map(|r| r.accesskit_node().label()).collect()
    }

    fn is_selected(&self, row: &str) -> bool {
        let row = column_row(&self.h, row);
        row.accesskit_node().is_selected() == Some(true)
    }

    fn undo(&mut self) {
        self.h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        self.h.run();
        settle(&mut self.h);
    }

    fn has_focus(&self, name: &str) -> bool {
        self.button(name).accesskit_node().is_focused()
    }
}

const ROOT: &str = "Right-click menu";

#[test]
fn hide_writes_a_rule_and_the_entry_shows_as_hidden() {
    let mut e = entry("item(title='a')\n", "Cut, Windows");
    let details = e.lines();
    assert_eq!(details[0], "Cut", "{details:?}");
    assert!(
        e.says("Windows puts this here. You can hide, rename or move it with a rule in shell.nss")
    );
    e.press("Hide it");
    assert_eq!(
        e.text(),
        "item(title='a')\nmodify(where=this.id==id.cut vis=hidden)\n"
    );
    let hidden = "Cut, Windows, not shown here";
    assert!(e.is_selected(hidden));
    assert!(e.says("Not shown here: hidden by modify (shell.nss:2)"));
    assert!(e.says("Hides it"));
    assert!(!e.has_button("Hide it"));
    for name in ["Rename it", "Move it"] {
        assert!(e.button(name).accesskit_node().is_disabled(), "{name}");
    }
    e.press("Show it again");
    assert_eq!(e.text(), "item(title='a')\n");
    assert!(e.is_selected("Cut, Windows") && e.has_button("Hide it"));
    // One step each.
    e.undo();
    assert!(e.text().contains("vis=hidden"));
    assert!(e.is_selected(hidden));
    e.undo();
    assert_eq!(e.text(), "item(title='a')\n");
}

#[test]
fn what_hides_more_is_named_and_not_undone() {
    let hidden = "Cut, Windows, not shown here";
    let e = entry("modify(find='cut' vis=hidden)\n", hidden);
    assert!(!e.has_button("Show it again") && !e.has_button("Hide it"));
    assert!(e.says("The rule at line 1 in shell.nss hides it, and can find other entries too"));
    assert!(e.says("Hides it"));
}

#[test]
fn rename_edits_the_rule_that_renames_it() {
    let mut e = entry("item(title='a')\n", "Cut, Windows");
    e.press("Rename it");
    assert!(e.title().accesskit_node().is_focused());
    assert_eq!(e.title().accesskit_node().value().as_deref(), Some("Cut"));
    e.type_title("Rock & 'roll'");
    assert_eq!(e.text(), "item(title='a')\n", "only when it is done");
    e.key(Key::Enter);
    settle(&mut e.h);
    let first = e.text();
    assert!(first.contains("title=`Rock && 'roll'`"), "{first}");
    assert!(e.is_selected("Rock & 'roll', Windows"));
    assert!(e.says("Windows calls it 'Cut'"));
    assert!(e.says("Renames it to 'Rock & 'roll''"));
    assert!(e.has_focus("Rename it"));
    e.rename("Snip");
    assert_eq!(e.text().matches("modify").count(), 1, "{}", e.text());
    assert!(e.is_selected("Snip, Windows"));
    e.undo();
    assert_eq!(e.text(), first);
}

#[test]
fn leaving_the_title_writes_it_and_escape_does_not() {
    let before = "item(title='a')\n";
    let mut e = entry(before, "Cut, Windows");
    e.press("Rename it");
    e.type_title("Snip");
    e.key(Key::Escape);
    assert_eq!(e.text(), before);
    assert!(e.has_focus("Rename it"));
    assert!(
        e.details()
            .query_by_role_and_label(Role::TextInput, "Title")
            .is_none()
    );
    // Another row, which has other details.
    for other in ["a", "Delete, Windows"] {
        e.choose("Cut, Windows");
        e.press("Rename it");
        e.type_title("Snip");
        e.choose(other);
        settle(&mut e.h);
        assert!(e.text().contains("title='Snip'"), "{other}: {}", e.text());
        assert!(e.is_selected(other));
        e.undo();
        assert_eq!(e.text(), before);
    }
    // Another tab.
    for tab in [Tab::Preview, Tab::Rules, Tab::Text] {
        open_tab(&mut e.h, Tab::Menu);
        e.choose("Cut, Windows");
        e.press("Rename it");
        e.type_title("Snip");
        open_tab(&mut e.h, tab);
        settle(&mut e.h);
        assert!(e.text().contains("title='Snip'"), "{tab:?}: {}", e.text());
        open_tab(&mut e.h, Tab::Menu);
        e.undo();
        assert_eq!(e.text(), before);
    }
    // Unchanged, there is nothing to write or to say.
    e.choose("Cut, Windows");
    e.press("Rename it");
    e.key(Key::Enter);
    assert_eq!((e.text().as_str(), status_note(&e)), (before, false));
}

fn status_note(e: &Entry) -> bool {
    status_text(&e.h).contains("Can't")
}

#[test]
fn an_empty_title_is_refused() {
    let mut e = entry("item(title='a')\n", "Cut, Windows");
    e.press("Rename it");
    e.key(Key::Backspace);
    e.key(Key::Enter);
    settle(&mut e.h);
    let why = "Can't rename it: a title can't be empty";
    assert!(e.says(why), "{:?}", e.lines());
    assert!(status_text(&e.h).contains(why));
    assert!(e.title().accesskit_node().is_focused(), "to go on typing");
    assert_eq!(e.text(), "item(title='a')\n");
    e.type_title("Snip");
    assert!(!e.says(why));
    e.key(Key::Enter);
    settle(&mut e.h);
    assert!(e.text().contains("title='Snip'"));
}

#[test]
fn renaming_and_hiding_a_moved_entry_keeps_its_place() {
    let text = "menu(title='Mine') { item(title='x') }\nmodify(find='\"cut\"' menu='Mine')\nmodify(find='\"copy\"' pos=top)\n";
    let mut e = entry(text, "Mine");
    e.choose("Cut, Windows");
    let before = e.rows("Mine");
    e.rename("Snip");
    let now: Vec<String> = e.rows("Mine");
    let renamed = |r: &String| r.replace("Cut,", "Snip,");
    assert_eq!(now, before.iter().map(renamed).collect::<Vec<_>>());
    assert!(e.is_selected("Snip, Windows"));
    // Hidden, it is where Windows has it, and the columns go there.
    e.press("Hide it");
    let hidden = "Cut, Windows, not shown here";
    assert!(e.is_selected(hidden) && e.rows(ROOT).contains(&hidden.to_string()));

    e.choose("Copy, Windows");
    let first = e.rows(ROOT)[0].clone();
    assert_eq!(first, "Copy, Windows");
    e.rename("Duplicate");
    assert_eq!(e.rows(ROOT)[0], "Duplicate, Windows");
}

#[test]
fn a_change_that_would_break_another_rule_is_refused() {
    let text = "modify(find='cut' pos=indexof('Copy as path'))\n";
    let mut e = entry(text, "Copy as path, Windows");
    e.rename("Path");
    let why = "Can't rename it: the rule at line 1 in shell.nss looks for 'Copy as path' to place";
    assert!(e.says(why), "{:?}", e.lines());
    assert!(status_text(&e.h).contains(why));
    assert_eq!(e.text(), text);
}

#[test]
fn move_offers_the_submenus_and_places() {
    let text = "menu(title='Mine') { item(title='x') item(title='y') menu(title='In it') { item(title='z') } }\n";
    let mut e = entry(text, "Open with, Windows");
    e.press("Move it");
    let menus = e.choices("Submenu");
    for menu in [ROOT, "Mine", "Mine / In it", "Send to"] {
        assert!(menus.contains(&menu.to_string()), "{menu}: {menus:?}");
    }
    assert!(!menus.contains(&"Open with".to_string()), "not into itself");
    assert_eq!(e.choices("Place"), ["First", "Last", "Before…", "After…"]);
    e.pick("Submenu", "Mine");
    e.pick("Place", "After…");
    assert_eq!(e.choices("Entry"), ["x", "y", "In it"]);
    e.pick("Entry", "x");
    assert_eq!(e.text(), text, "nothing before Move");
    e.press("Move");
    assert_eq!(e.rows("Mine"), ["x", "Open with, Windows", "y", "In it"]);
    assert!(e.is_selected("Open with, Windows"));
    assert!(e.says("Moves it to 'Mine'"), "{:?}", e.lines());
    assert!(!e.has_button("Move") && e.has_focus("Move it"));
    e.undo();
    assert_eq!(e.text(), text);

    // Cancel and Escape change nothing.
    e.press("Move it");
    e.press("Cancel");
    assert!(!e.has_button("Cancel") && e.has_focus("Move it"));
    e.press("Move it");
    e.key(Key::Escape);
    assert!(!e.has_button("Cancel") && e.has_focus("Move it"));
    assert_eq!(e.text(), text);
}

#[test]
fn the_rule_goes_where_dragging_puts_it() {
    let files = [
        (
            "shell.nss",
            "import 'imports/modify.nss'\nmodify(find='\"copy\"' pos=top)\n",
        ),
        (
            "imports/modify.nss",
            "modify(find='print' tip='p')\nmodify(find='\"edit\"' tip='e')\n",
        ),
    ];
    let mut e = entry_of(&files, "Cut, Windows");
    assert!(e.says("with a rule in modify.nss"), "{:?}", e.lines());
    e.press("Hide it");
    assert!(e.text_of("imports/modify.nss").contains("id.cut"));
    // Undo is for that file, whatever was open before.
    e.undo();
    assert_eq!(e.text_of("imports/modify.nss"), files[1].1);
    // Its own rule is edited to move it.
    e.choose("Copy, Windows");
    assert!(
        e.says("with a rule in modify.nss or shell.nss"),
        "{:?}",
        e.lines()
    );
    e.press("Move it");
    e.pick("Place", "Last");
    e.press("Move");
    assert!(e.text().contains("pos=bottom"), "{}", e.text());
}

#[test]
fn rules_that_change_it_are_listed_and_open_in_rules() {
    let text = "menu(title='Mine') { item(title='x') }\nmodify(find='\"cut\"' title='Snip' image=\\uE17C)\nmodify(find='cut' menu='Mine' pos=0)\n";
    let mut e = entry(text, "Mine");
    e.choose("Snip, Windows");
    let lines = e.lines();
    let at = |line: &str| {
        let i = lines.iter().position(|l| l == line);
        i.unwrap_or_else(|| panic!("{line}: {lines:?}"))
    };
    let renames = at("Renames it to 'Snip', changes its icon");
    let moves = at("Moves it to 'Mine', puts it first");
    assert!(at("Rules that change it") < renames && renames < moves);
    at("shell.nss, line 2");
    at("shell.nss, line 3");
    e.details()
        .get_by_label("Moves it to 'Mine', puts it first")
        .click();
    e.h.run();
    let app = e.h.state();
    assert_eq!(app.tab(), Tab::Rules);
    let sel = app.selection().unwrap();
    let start = usize::from(sel.range.start());
    assert!(text[start..].starts_with("modify(find='cut' menu="));
    // Back in Menu the entry still is the selected one.
    open_tab(&mut e.h, Tab::Menu);
    assert!(e.is_selected("Snip, Windows"));
}

#[test]
fn an_entry_without_an_id_is_found_by_its_title() {
    let mut e = entry("item(title='a')\n", "Send to, Windows");
    e.choose("Compressed zipped folder, Windows");
    e.rename("Zip");
    let text = e.text();
    assert!(
        text.contains("find='\"compressed zipped folder\"'"),
        "{text}"
    );
    assert!(e.is_selected("Zip, Windows"));
}

#[test]
fn the_row_menu_does_the_same() {
    let mut e = entry("item(title='a')\n", "Cut, Windows");
    let open = |e: &mut Entry, row: &str| {
        column_row(&e.h, row).click_secondary();
        e.h.run();
    };
    open(&mut e, "Delete, Windows");
    assert!(e.is_selected("Delete, Windows"));
    e.h.get_by_label("Rename it…").click();
    e.h.run();
    assert!(e.title().accesskit_node().is_focused());
    e.type_title("Bin");
    e.key(Key::Enter);
    settle(&mut e.h);
    assert!(e.text().contains("title='Bin'"));
    open(&mut e, "Bin, Windows");
    e.h.get_by_label("Move it…").click();
    e.h.run();
    assert!(e.has_button("Cancel"));
    e.press("Cancel");
    open(&mut e, "Bin, Windows");
    let hide = |e: &Entry| -> Vec<String> {
        let all = e.buttons();
        all.into_iter().filter(|b| b == "Hide it").collect()
    };
    assert_eq!(hide(&e).len(), 2, "in the menu and the details");
    let details = e.button("Hide it").rect();
    let both: Vec<_> = e.h.query_all_by_label("Hide it").collect();
    let in_menu = both.iter().find(|n| n.rect() != details);
    in_menu.unwrap().click();
    e.h.run();
    settle(&mut e.h);
    assert!(e.text().contains("vis=hidden"));
    let hidden = "Delete, Windows, not shown here";
    open(&mut e, hidden);
    assert_eq!(e.h.query_all_by_label("Show it again").count(), 2);
}

#[test]
fn delete_says_what_to_do_instead() {
    let mut e = entry("item(title='a')\n", "Cut, Windows");
    e.key(Key::Delete);
    assert_eq!(e.text(), "item(title='a')\n");
    assert!(
        status_text(&e.h).contains("Hide it"),
        "{}",
        status_text(&e.h)
    );
}

#[test]
fn a_file_with_errors_is_not_changed() {
    let mut e = entry("item(title='a')\n", "Cut, Windows");
    let broken = "item(title='a')\nitem(title='b\n";
    let path = e.path("shell.nss");
    change_on_disk(&mut e.h, &path, broken);
    settle(&mut e.h);
    e.press("Hide it");
    assert_eq!(e.text(), broken);
    let why = "shell.nss has errors; the menu shows its last good version";
    assert!(e.says(why), "{:?}", e.lines());
    assert!(status_text(&e.h).contains(why));
}

/// Right after another edit, before the menu has it: the change waits for nothing.
#[test]
fn two_changes_in_a_row_both_count() {
    let mut e = entry("item(title='a')\n", "Cut, Windows");
    hold_refresh(&mut e.h);
    e.button("Hide it").click();
    e.h.run();
    column_row(&e.h, "Copy, Windows").click();
    e.h.run();
    e.button("Hide it").click();
    e.h.run();
    let text = e.text();
    assert!(
        text.contains("id.cut") && text.contains("id.copy "),
        "{text}"
    );
}

#[test]
fn enter_goes_to_the_actions_and_escape_back() {
    let mut e = entry("item(title='a')\n", "Cut, Windows");
    e.key(Key::Enter);
    assert!(e.has_focus("Hide it"));
    e.key(Key::Escape);
    assert!(
        column_row(&e.h, "Cut, Windows")
            .accesskit_node()
            .is_focused()
    );
}

/// Without anything to do, Enter leaves the keyboard on the rows.
#[test]
fn enter_without_actions_stays_on_the_row() {
    let mut e = entry("remove(find='open|cut')\n", "Cut, Windows, not shown here");
    e.key(Key::Enter);
    e.key(Key::ArrowDown);
    settle(&mut e.h);
    assert!(e.is_selected("Copy, Windows"));
    let row = column_row(&e.h, "Copy, Windows");
    assert!(row.accesskit_node().is_focused());
}

#[test]
fn a_line_of_windows_has_no_actions() {
    let mut e = entry("item(title='a')\n", "Cut, Windows");
    let lines = e.h.get_by_label("Columns");
    let lines = lines.query_all_by_role_and_label(Role::ListBoxOption, "separator, Windows");
    lines.into_iter().next().unwrap().click();
    e.h.run();
    assert!(
        e.says("No rule can change a line of Windows"),
        "{:?}",
        e.lines()
    );
    assert!(!e.has_button("Hide it"));
}

/// What the details say is worked out once for a build.
#[test]
fn looking_does_not_plan_again() {
    let mut e = entry("item(title='a')\n", "Cut, Windows");
    let looked = e.h.state().windows_lookups();
    assert!(looked > 0);
    for _ in 0..5 {
        e.h.run();
    }
    e.press("Move it");
    assert_eq!(e.h.state().windows_lookups(), looked);
    e.press("Cancel");
    e.press("Hide it");
    assert_eq!(e.h.state().windows_lookups(), looked + 1);
}

#[test]
fn in_a_narrow_window_the_actions_are_in_the_details() {
    let mut e = entry("item(title='a')\n", "Cut, Windows");
    e.h.set_size(vec2(640.0, 400.0));
    e.h.run();
    e.choose("Edit, Windows");
    // Escape closes what is asked first, then the details.
    for name in ["Rename it", "Move it"] {
        e.press(name);
        e.key(Key::Escape);
        assert!(e.has_focus(name), "{name}");
    }
    e.press("Hide it");
    assert!(e.has_button("Show it again"));
    e.key(Key::Escape);
    assert!(e.is_selected("Edit, Windows, not shown here"));
}
