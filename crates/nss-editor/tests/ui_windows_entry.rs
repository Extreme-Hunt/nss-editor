//! The details of one of Windows' own entries: hiding, renaming and moving it with a rule.

mod common;

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Event, Key, Modifiers, ViewportCommand, vec2};
use egui_kittest::Node;
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Tab};
use nss_editor::document::EditKind;
use nss_editor::install::{FoundBy, Install};
use nss_eval::{System, Value};
use nss_model::edit::TextEdit;
use rowan::TextRange;

struct Entry {
    td: tempfile::TempDir,
    h: H,
}

fn entry_of(files: &[(&str, &str)], row: &str) -> Entry {
    entry_in(files, row, |app| app)
}

/// A project of one `shell.nss`, with Windows' entry `row` selected in the columns.
fn entry(text: &str, row: &str) -> Entry {
    entry_of(&[("shell.nss", text)], row)
}

fn entry_in(files: &[(&str, &str)], row: &str, setup: impl FnOnce(App) -> App) -> Entry {
    let td = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let path = td.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let mut h = harness_as_started(setup(App::new(Some(td.path().to_path_buf()), None)));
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
        // Until it is known where its rules go.
        settle(&mut self.h);
    }

    /// Changes how long the selection has to rest.
    fn rest_for(&mut self, delay: Duration) {
        let ws = self.h.state_mut().workspace_mut().unwrap();
        ws.set_refresh_delay(delay);
    }

    fn open_row_menu(&mut self, row: &str) {
        column_row(&self.h, row).click_secondary();
        self.h.run();
    }

    /// Opens the title field of the selected entry and types `text`, no more.
    fn half_rename(&mut self, text: &str) {
        self.press("Rename it");
        self.type_title(text);
    }

    fn has_title_field(&self) -> bool {
        let details = self.details();
        let mut fields = details.query_all_by_role_and_label(Role::TextInput, "Title");
        fields.next().is_some()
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
        self.h.get_by_label("Details panel")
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
    assert!(e.says("Not shown here: hidden by a rule (shell.nss:2)"));
    assert!(e.says("Hide"));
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

/// Hiding is everywhere, which is said, and one more choice keeps it to the place looked at.
#[test]
fn a_rule_says_where_it_applies_and_can_keep_to_this_place() {
    let mut e = entry("item(title='a')\n", "Cut, Windows");
    let hidden = "Cut, Windows, not shown here";
    let all = "item(title='a')\nmodify(where=this.id==id.cut vis=hidden)\n";
    e.press("Hide it");
    assert_eq!(e.text(), all);
    assert!(e.says("A rule in shell.nss hides it everywhere but on the taskbar."));
    assert!(e.says("Applies everywhere but on the taskbar"));
    e.button("Only on files").focus();
    e.key(Key::Enter);
    settle(&mut e.h);
    let here = "item(title='a')\nmodify(type='file' where=this.id==id.cut vis=hidden)\n";
    let text = e.text();
    let sorted = |s: &str| {
        let mut words: Vec<_> = s.split([' ', '(', ')']).map(str::to_string).collect();
        words.sort();
        words
    };
    assert_eq!(sorted(&text), sorted(here), "{text}");
    assert!(e.says("A rule in shell.nss hides it only on files."));
    assert!(e.is_selected(hidden) && !e.has_button("Only on files"));
    // The keyboard goes on with the way back.
    assert!(e.has_focus("Everywhere but on the taskbar"));
    // One step each.
    e.undo();
    assert_eq!(e.text(), all);
    assert!(e.says("hides it everywhere but on the taskbar."));
    e.undo();
    assert_eq!(e.text(), "item(title='a')\n");

    // The same of a new title and a new place.
    e.rename("Snip");
    assert!(e.says("Applies everywhere but on the taskbar"));
    e.press("Only on files");
    assert!(e.text().contains("type='file'") && e.text().contains("title='Snip'"));
    assert!(e.says("Applies only on files"));
    // The rule's own form says the same.
    e.details().get_by_label("Rename to 'Snip'").click();
    e.h.run();
    settle(&mut e.h);
    assert_eq!(e.h.state().tab(), Tab::Rules);
    assert!(e.says("Applies on"));
}

#[test]
fn what_hides_more_is_named_and_not_undone() {
    let hidden = "Cut, Windows, not shown here";
    let e = entry("modify(find='cut' vis=hidden)\n", hidden);
    assert!(!e.has_button("Show it again") && !e.has_button("Hide it"));
    assert!(e.says("The rule at line 1 in shell.nss hides it, and can find other entries too"));
    assert!(e.says("Hide"));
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
    assert!(e.says("Rename to 'Rock & 'roll''"));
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
    assert!(e.says("Move to Mine"), "{:?}", e.lines());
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
    let renames = at("Rename to 'Snip', change the icon");
    let moves = at("Move to Mine, first");
    assert!(at("Rules that change it") < renames && renames < moves);
    at("shell.nss:2");
    at("shell.nss:3");
    e.details().get_by_label("Move to Mine, first").click();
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

/// Going through the rows tries nothing; the actions are there all the same.
#[test]
fn walking_past_plans_nothing() {
    let mut e = entry("item(title='a')\n", "Cut, Windows");
    let looked = e.h.state().windows_lookups();
    e.rest_for(Duration::MAX);
    for _ in 0..4 {
        e.key(Key::ArrowDown);
        let is_line = e.says("Windows puts this line here");
        let says = e.says("with a rule in your files.");
        assert!(is_line || says, "{:?}", e.lines());
    }
    assert_eq!(e.h.state().windows_lookups(), looked);
    column_row(&e.h, "Copy, Windows").click();
    e.h.run();
    e.press("Hide it");
    assert!(e.text().contains("id.copy vis=hidden"), "{}", e.text());
}

#[test]
fn the_file_is_named_once_the_selection_rests() {
    let mut e = entry("item(title='a')\n", "Cut, Windows");
    let delay = Duration::from_millis(150);
    for size in [vec2(1280.0, 800.0), vec2(900.0, 700.0)] {
        e.h.set_size(size);
        e.rest_for(Duration::MAX);
        column_row(&e.h, "Edit, Windows").click();
        e.h.run();
        assert!(e.says("in your files."));
        let before = e.button("Hide it").rect();
        e.rest_for(delay);
        settle(&mut e.h);
        assert!(e.says("in shell.nss."), "{:?}", e.lines());
        assert_eq!(e.button("Hide it").rect(), before, "nothing jumps");
        e.choose("Cut, Windows");
    }
}

/// What the rules say themselves needs no rest: no button that goes away again.
#[test]
fn what_hides_more_is_said_at_once() {
    let mut e = entry("modify(find='cut' vis=hidden)\n", "Copy, Windows");
    e.rest_for(Duration::MAX);
    column_row(&e.h, "Cut, Windows, not shown here").click();
    e.h.run();
    assert!(!e.has_button("Show it again"));
    assert!(e.says("can find other entries too"));
}

#[test]
fn the_row_menu_shows_again_in_a_narrow_window() {
    let rules =
        "modify(where=this.id==id.edit vis=hidden)\nmodify(find='\"open\"|\"cut\"' vis=hidden)\n";
    let mut e = entry(rules, "Copy, Windows");
    // Its details were never shown.
    e.rest_for(Duration::MAX);
    e.h.set_size(vec2(640.0, 400.0));
    e.h.run();
    e.open_row_menu("Open, Windows, not shown here");
    let show = e.h.get_by_label("Show it again");
    assert!(show.accesskit_node().is_disabled());
    show.hover();
    e.h.run();
    let says = |e: &Entry, what: &str| e.h.query_all_by_label_contains(what).count();
    assert_eq!(says(&e, "No rule hides it"), 0);
    assert_eq!(says(&e, "can find other entries too"), 1);
    e.key(Key::Escape);

    let looked = e.h.state().windows_lookups();
    e.open_row_menu("Edit, Windows, not shown here");
    e.h.run();
    assert_eq!(e.h.state().windows_lookups(), looked + 1, "once");
    let show = e.h.get_by_label("Show it again");
    assert!(!show.accesskit_node().is_disabled());
    show.click();
    e.h.run();
    assert!(!e.text().contains("id.edit"), "{}", e.text());
}

/// Notes the questions.
struct Asked(Rc<RefCell<Vec<String>>>);

impl Asked {
    fn note(&self, what: &str, of: &str) {
        self.0.borrow_mut().push(format!("{what} {of}"));
    }
}

impl System for Asked {
    fn path_exists(&self, p: &str) -> bool {
        self.note("path_exists", p);
        false
    }
    fn is_dir(&self, p: &str) -> bool {
        self.note("is_dir", p);
        false
    }
    fn attributes(&self, p: &str) -> Option<u32> {
        self.note("attributes", p);
        None
    }
    fn package_path(&self, p: &str) -> Option<String> {
        self.note("package_path", p);
        None
    }
    fn reg_get(&self, key: &str, value: &str) -> Option<Value> {
        self.note("reg_get", &format!("{key} {value}"));
        None
    }
    fn font_exists(&self, _: &str) -> bool {
        false
    }
    fn env(&self, _: &str) -> Option<String> {
        None
    }
    fn known_folder(&self, _: &str) -> Option<String> {
        None
    }
    fn which(&self, _: &str) -> Option<String> {
        None
    }
}

/// The registry and the disk are asked once for all that is tried on an entry.
#[test]
fn each_question_is_asked_once() {
    let text = "item(title='a' vis=reg.exists('HKCU\\Software\\Example'))\n";
    let mut e = entry(text, "Cut, Windows");
    let log = Rc::new(RefCell::new(Vec::new()));
    e.h.state_mut().set_system(Box::new(Asked(log.clone())));
    e.h.run();
    settle(&mut e.h);
    let asked = || {
        let calls = std::mem::take(&mut *log.borrow_mut());
        calls.iter().filter(|c| c.contains("Example")).count()
    };
    asked();
    let looked = e.h.state().windows_lookups();
    e.choose("Copy, Windows");
    assert_eq!(e.h.state().windows_lookups(), looked + 1);
    assert_eq!(asked(), 1, "for the details");
    hold_refresh(&mut e.h);
    e.button("Hide it").click();
    e.h.run();
    assert!(e.text().contains("vis=hidden"));
    assert_eq!(asked(), 1, "for the action");
}

#[test]
fn files_of_one_name_are_told_apart() {
    let rules = "modify(find='print' tip='p')\nmodify(find='edit' tip='e')\n";
    let files = [
        (
            "shell.nss",
            "import 'one/modify.nss'\nimport 'two/modify.nss'\n",
        ),
        ("one/modify.nss", "modify(find='copy' tip='c')\n"),
        ("two/modify.nss", rules),
    ];
    let e = entry_of(&files, "Cut, Windows");
    assert!(e.says("with a rule in two/modify.nss."), "{:?}", e.lines());
}

/// Its entries are drawn in the menu around it.
#[test]
fn an_expanded_submenu_is_part_of_the_menu_around_it() {
    let text = "menu(title='E' expanded=true) { item(title='a') item(title='b') menu(title='In it') { item(title='s') } }\nmodify(find='\"copy\"' menu='E/In it')\n";
    let mut e = entry(text, "Cut, Windows");
    e.press("Move it");
    let menus = e.choices("Submenu");
    assert!(menus.contains(&"In it".to_string()), "{menus:?}");
    assert!(!menus.contains(&"E".to_string()), "{menus:?}");
    e.pick("Place", "After…");
    let beside = e.choices("Entry");
    for title in ["a", "b", "In it", "Share"] {
        assert!(beside.contains(&title.to_string()), "{title}: {beside:?}");
    }
    assert!(!beside.contains(&"E".to_string()), "{beside:?}");
    e.pick("Entry", "a");
    e.press("Move");
    assert!(e.text().contains("id.cut pos="), "{:?}", e.lines());
    // The menu it is in is the one that is offered first.
    e.choose("E");
    e.choose("In it");
    e.choose("Copy, Windows");
    e.press("Move it");
    let list = e.details();
    let list = list.get_by_role_and_label(Role::ComboBox, "Submenu");
    assert_eq!(list.accesskit_node().value().as_deref(), Some("In it"));
}

/// The button of another action leaves the title, too.
#[test]
fn another_action_writes_the_title_first() {
    let mut e = entry(PLAIN, "Cut, Windows");
    e.half_rename("Snip");
    e.press("Hide it");
    let text = e.text();
    assert!(
        text.contains("title='Snip'") && text.contains("vis=hidden"),
        "{text}"
    );
}

/// Leaving the title writes it into the rule, which is longer then: what is clicked to leave it
/// still means that rule.
#[test]
fn what_is_clicked_while_a_title_is_typed_happens_too() {
    let rule = "modify(where=this.id==id.cut title='Snip')\n";
    let start = || {
        let mut e = entry(rule, "Snip, Windows");
        e.half_rename("New name");
        e
    };
    let mut e = start();
    e.press("Only on files");
    let text = e.text();
    assert!(
        text.contains("title='New name'") && text.contains("type='file'"),
        "{text}"
    );
    assert!(e.says("Applies only on files") && !status_note(&e));

    let mut e = start();
    e.press("Hide it");
    let text = e.text();
    assert!(
        text.contains("title='New name'") && text.contains("vis=hidden"),
        "{text}"
    );

    let mut e = start();
    e.press("Move it");
    assert!(e.text().contains("title='New name'"));
    e.details().get_by_role_and_label(Role::ComboBox, "Place");

    let mut e = start();
    e.details().get_by_label("Rename to 'Snip'").click();
    e.h.run();
    settle(&mut e.h);
    assert!(e.text().contains("title='New name'"));
    assert_eq!(e.h.state().tab(), Tab::Rules);
    let opened = e.h.state().selection().map(|s| s.range);
    let len = u32::try_from(e.text().trim_end().len()).unwrap();
    assert_eq!(opened, Some(TextRange::new(0.into(), len.into())));
}

/// The same with a rule before it that the title is written into, which moves the other.
#[test]
fn the_rule_clicked_is_the_one_changed() {
    let rules = "modify(where=this.id==id.cut title='Snip')\n\
                 modify(where=this.id==id.cut image=icon.cut)\n";
    let mut e = entry(rules, "Snip, Windows");
    e.half_rename("New name");
    let buttons = e.details().query_all_by_label("Only on files").count();
    assert_eq!(buttons, 2);
    let last = e.details().query_all_by_label("Only on files").last();
    last.unwrap().click();
    e.h.run();
    settle(&mut e.h);
    let text = e.text();
    let (first, second) = text.split_once('\n').unwrap();
    assert!(first.contains("title='New name'"), "{text}");
    assert!(
        !first.contains("type") && second.contains("type='file'"),
        "{text}"
    );
}

/// Tab out of a new title goes on where Enter does: that the rule is written leaves nothing else
/// at its place. Back it goes to the button before it.
#[test]
fn tab_out_of_a_title_stays_in_the_details() {
    for (modifiers, new, to) in [
        (Modifiers::NONE, true, "Rename it"),
        (Modifiers::SHIFT, true, "Move it"),
        (Modifiers::NONE, false, "Rename it"),
    ] {
        let mut e = entry(
            "modify(where=this.id==id.cut title='Snip')\n",
            "Snip, Windows",
        );
        e.press("Rename it");
        if new {
            e.type_title("New name");
        }
        e.h.key_press_modifiers(modifiers, Key::Tab);
        e.h.run();
        settle(&mut e.h);
        assert_eq!(e.text().contains("title='New name'"), new);
        let focus = e.h.root().children_recursive().find(|n| n.is_focused());
        let focus = focus.and_then(|n| n.accesskit_node().label());
        assert_eq!(focus.as_deref(), Some(to), "{modifiers:?}, new: {new}");
    }

    // One that is refused is to be corrected; the next Tab leaves it as it is.
    let mut e = entry(PLAIN, "Cut, Windows");
    e.press("Rename it");
    e.key(Key::Backspace);
    e.key(Key::Tab);
    assert!(e.says("a title can't be empty"));
    assert!(e.title().is_focused());
    e.key(Key::Tab);
    assert!(e.has_title_field() && !e.title().is_focused());
}

/// In the smallest window the title field is below what there is room for.
#[test]
fn the_title_field_is_in_sight() {
    let mut e = entry(
        "modify(where=this.id==id.cut title='Snip')\n",
        "Snip, Windows",
    );
    for size in [vec2(480.0, 320.0), vec2(640.0, 400.0)] {
        e.h.set_size(size);
        e.h.run();
        if e.h.query_by_label("Details panel").is_none() {
            e.key(Key::Enter);
        }
        e.button("Rename it").scroll_to_me();
        e.h.run();
        e.press("Rename it");
        let bar = status_top(&e.h);
        let field = e.title().rect();
        assert!(
            field.bottom() <= bar && field.top() >= 40.0,
            "{size:?}: {field:?}, bar at {bar}"
        );
        // So is why it is refused.
        e.key(Key::Backspace);
        e.key(Key::Enter);
        let why = e
            .details()
            .get_by_label_contains("a title can't be empty")
            .rect();
        assert!(
            why.bottom() <= bar && why.top() >= 40.0,
            "{size:?}: {why:?}, bar at {bar}"
        );
        e.key(Key::Escape);
    }
}

const PLAIN: &str = "item(title='a')\n";

fn on_disk(e: &Entry) -> String {
    std::fs::read_to_string(e.path("shell.nss")).unwrap()
}

#[test]
fn saving_writes_the_title_first() {
    for all in [false, true] {
        let mut e = entry(PLAIN, "Cut, Windows");
        e.half_rename("Snip");
        let keys = match all {
            true => Modifiers::COMMAND | Modifiers::SHIFT,
            false => Modifiers::COMMAND,
        };
        e.h.key_press_modifiers(keys, Key::S);
        e.h.run();
        assert!(on_disk(&e).contains("title='Snip'"), "{}", on_disk(&e));
        assert!(!e.has_title_field());
    }
}

/// One that is refused stays to be corrected, as a value that is refused does in the form.
#[test]
fn saving_keeps_a_title_that_is_refused() {
    let mut e = entry(PLAIN, "Cut, Windows");
    e.press("Hide it");
    e.choose("Copy, Windows");
    e.press("Rename it");
    e.key(Key::Backspace);
    e.h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    e.h.run();
    assert!(on_disk(&e).contains("vis=hidden"), "the rest is saved");
    let why = "Can't rename it: a title can't be empty";
    assert!(e.says(why) && e.has_title_field(), "{:?}", e.lines());
    assert!(status_text(&e.h).contains(why), "{}", status_text(&e.h));
}

#[test]
fn closing_the_window_asks_about_the_title() {
    let mut e = entry(PLAIN, "Cut, Windows");
    e.half_rename("Snip");
    request_close(&mut e.h);
    assert!(sent_commands(&e.h).contains(&ViewportCommand::CancelClose));
    assert!(e.text().contains("title='Snip'"));
    e.h.run();
    e.h.get_by_label("Save before closing?");
    // Refused, the window stays open once, to say so.
    let mut e = entry(PLAIN, "Cut, Windows");
    e.press("Rename it");
    e.key(Key::Backspace);
    request_close(&mut e.h);
    assert!(sent_commands(&e.h).contains(&ViewportCommand::CancelClose));
    e.h.run();
    assert!(e.has_title_field() && e.says("a title can't be empty"));
    request_close(&mut e.h);
    assert!(!sent_commands(&e.h).contains(&ViewportCommand::CancelClose));
}

#[test]
fn closing_the_minimised_window_asks_about_the_title() {
    let mut e = entry(PLAIN, "Cut, Windows");
    e.half_rename("Snip");
    close_minimised(&mut e.h);
    assert!(e.text().contains("title='Snip'"));
    e.h.run();
    e.h.get_by_label("Save before closing?");
    // Refused, it stays to be corrected, and the window comes up to say so.
    let mut e = entry(PLAIN, "Cut, Windows");
    e.press("Rename it");
    e.key(Key::Backspace);
    close_minimised(&mut e.h);
    e.h.run();
    assert!(e.has_title_field() && e.says("a title can't be empty"));
}

#[test]
fn opening_another_project_asks_about_the_title() {
    let other = tempfile::tempdir().unwrap();
    std::fs::write(other.path().join("shell.nss"), "").unwrap();
    let mut e = entry(PLAIN, "Cut, Windows");
    e.half_rename("Snip");
    common::open_project(&mut e.h, other.path());
    e.h.run();
    assert!(e.text().contains("title='Snip'"));
    e.h.get_by_label_contains("Save before opening");
}

fn install(dir: &Path) -> Install {
    std::fs::write(dir.join("shell.dll"), "dll").unwrap();
    std::fs::write(dir.join("shell.nss"), "").unwrap();
    Install {
        dir: dir.to_path_buf(),
        found_by: FoundBy::Registry,
        config_override: None,
    }
}

#[test]
fn applying_includes_the_title() {
    let inst = tempfile::tempdir().unwrap();
    let install = install(inst.path());
    let mut e = entry_in(&[("shell.nss", PLAIN)], "Cut, Windows", |app| {
        let found = install.clone();
        app.with_helper_detector(move || Some(found.clone()))
            .with_install(Some(install))
    });
    e.half_rename("Snip");
    e.h.get_by_label("Apply…").click();
    e.h.run();
    assert!(e.text().contains("title='Snip'"));
    e.h.get_by_label("Apply (administrator)");
    e.h.get_by_label_contains("unsaved");
}

#[test]
fn another_tab_keeps_a_title_that_is_refused() {
    let mut e = entry(PLAIN, "Cut, Windows");
    for tab in [Tab::Files, Tab::Rules, Tab::Text] {
        e.press("Rename it");
        e.key(Key::Backspace);
        open_tab(&mut e.h, tab);
        settle(&mut e.h);
        let why = "Can't rename it: a title can't be empty";
        assert!(status_text(&e.h).contains(why), "{tab:?}");
        open_tab(&mut e.h, Tab::Menu);
        assert!(e.has_title_field() && e.says(why), "{tab:?}");
        e.title().focus();
        e.h.run();
        e.key(Key::Escape);
        assert!(!e.has_title_field());
    }
}

/// In a low window what Move it asks doesn't open out of sight.
#[test]
fn the_move_button_is_in_sight() {
    let mut e = entry(PLAIN, "Cut, Windows");
    e.h.set_size(vec2(640.0, 400.0));
    e.h.run();
    e.choose("Edit, Windows");
    e.press("Move it");
    let top = e.h.get_by_label_contains("Back to").rect().bottom();
    let bar = e.h.get_by_label("Status bar");
    let bar = bar.children_recursive();
    let tops = bar.filter_map(|n| Some(n.accesskit_node().raw_bounds()?.y0 as f32));
    let bottom = tops.fold(f32::MAX, f32::min);
    let in_sight = |e: &Entry, node: Node| {
        let rect = node.rect();
        let sees = rect.top() >= top && rect.bottom() <= bottom;
        assert!(sees, "{rect:?} in {top}..{bottom}: {:?}", e.lines());
    };
    let list = |e: &Entry, name: &str| {
        let list = e.details();
        in_sight(e, list.get_by_role_and_label(Role::ComboBox, name));
    };
    in_sight(&e, e.button("Move"));
    list(&e, "Submenu");
    // One more list.
    e.pick("Place", "After…");
    let fits = {
        let first = e.details();
        let first = first
            .get_by_role_and_label(Role::ComboBox, "Submenu")
            .rect();
        e.button("Move").rect().bottom() - first.top() + 20.0 <= bottom - top
    };
    list(&e, "Submenu");
    if fits {
        in_sight(&e, e.button("Move"));
    }
    // Too low for all of it: from the top.
    e.press("Cancel");
    e.h.set_size(vec2(640.0, 260.0));
    e.h.run();
    e.press("Move it");
    list(&e, "Submenu");
}

/// Left as it was, the field has nothing to say.
#[test]
fn an_unchanged_title_field_closes_with_its_tab() {
    let mut e = entry(PLAIN, "Cut, Windows");
    e.press("Rename it");
    open_tab(&mut e.h, Tab::Files);
    open_tab(&mut e.h, Tab::Menu);
    assert!(!e.has_title_field());
    assert_eq!(e.text(), PLAIN);
}

/// `e` with a rule written and then a title refused, in a tab without the details.
fn refused_out_of_sight() -> Entry {
    let mut e = entry(PLAIN, "Cut, Windows");
    e.press("Hide it");
    e.choose("Copy, Windows");
    e.press("Rename it");
    e.key(Key::Backspace);
    open_tab(&mut e.h, Tab::Files);
    settle(&mut e.h);
    e
}

#[test]
fn undo_is_not_for_a_title_out_of_sight() {
    let mut e = refused_out_of_sight();
    assert!(e.text().contains("vis=hidden"));
    e.undo();
    assert_eq!(e.text(), PLAIN);
    // In sight it is, focused or not.
    open_tab(&mut e.h, Tab::Menu);
    assert!(e.has_title_field());
    e.undo();
    assert!(!e.has_title_field());
    assert_eq!(e.text(), PLAIN);
}

#[test]
fn a_refused_title_is_not_tried_again_out_of_sight() {
    let rule = "modify(find='cut' pos=indexof('Copy as path'))\n";
    let mut e = entry(&format!("{PLAIN}{rule}"), "Copy as path, Windows");
    e.half_rename("Path");
    open_tab(&mut e.h, Tab::Files);
    settle(&mut e.h);
    // What it was refused for is gone.
    let file = e.path("shell.nss");
    change_on_disk(&mut e.h, &file, PLAIN);
    settle(&mut e.h);
    let save = |e: &mut Entry| {
        e.h.key_press_modifiers(Modifiers::COMMAND, Key::S);
        e.h.run();
    };
    save(&mut e);
    assert_eq!(e.text(), PLAIN);
    open_tab(&mut e.h, Tab::Menu);
    assert!(e.has_title_field());
    assert_eq!(e.text(), PLAIN);
    save(&mut e);
    assert!(on_disk(&e).contains("title='Path'"), "{}", on_disk(&e));
}

/// The title goes to the file with the rules, which is then the active one.
#[test]
fn saving_with_a_title_saves_the_file_that_was_active() {
    let files = [
        (
            "shell.nss",
            "import 'imports/modify.nss'\nitem(title='a')\n",
        ),
        ("imports/modify.nss", "modify(find='print' tip='p')\n"),
    ];
    let mut e = entry_of(&files, "Cut, Windows");
    let shell = e.path("shell.nss");
    let app = e.h.state_mut();
    app.open_file(&shell);
    app.edit_file(&shell, EditKind::Other, |_| {
        vec![TextEdit {
            range: TextRange::empty(0.into()),
            insert: "// Mine\n".into(),
        }]
    })
    .unwrap();
    settle(&mut e.h);
    e.half_rename("Snip");
    assert_eq!(e.h.state().active(), Some(shell.as_path()));
    e.h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    e.h.run();
    let rules = std::fs::read_to_string(e.path("imports/modify.nss")).unwrap();
    assert!(rules.contains("title='Snip'"), "{rules}");
    assert!(on_disk(&e).starts_with("// Mine\n"), "{}", on_disk(&e));
}

#[test]
fn a_refused_title_stops_apply_once() {
    let inst = tempfile::tempdir().unwrap();
    let install = install(inst.path());
    let mut e = entry_in(&[("shell.nss", PLAIN)], "Cut, Windows", |app| {
        let found = install.clone();
        app.with_helper_detector(move || Some(found.clone()))
            .with_install(Some(install))
    });
    e.press("Rename it");
    e.key(Key::Backspace);
    let mut apply = || {
        e.h.get_by_label("Apply…").click();
        e.h.run();
        let opened = e.h.query_by_label("Apply (administrator)").is_some();
        (opened, status_text(&e.h))
    };
    let (opened, status) = apply();
    assert!(!opened);
    assert!(status.contains("a title can't be empty"), "{status}");
    assert!(apply().0);
    assert_eq!(e.text(), PLAIN);
}
