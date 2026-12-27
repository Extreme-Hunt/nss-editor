//! The forms show what is set; everything else is on the page of "Add property".

mod common;

use std::path::PathBuf;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Event, Key, Modifiers, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{Selection, Tab};
use nss_model::locate::entry_at;
use rowan::TextSize;

struct Form {
    _td: tempfile::TempDir,
    root: PathBuf,
    h: H,
}

const SEARCH: &str = "Search properties";
/// A window with room for all the columns, and one with room for one.
const WIDE: eframe::egui::Vec2 = vec2(1280.0, 800.0);
const NARROW: eframe::egui::Vec2 = vec2(640.0, 400.0);

fn entry(text: &str) -> Form {
    let (td, mut h) = project(&[("shell.nss", text.as_bytes())]);
    h.set_size(WIDE);
    let root = td.path().to_path_buf();
    let mut f = Form { _td: td, root, h };
    let file = f.file();
    let app = f.h.state_mut();
    let doc = app.workspace_mut().unwrap().doc_mut(&file).unwrap();
    let range = entry_at(&doc.parsed().root, TextSize::new(0))
        .unwrap()
        .syntax()
        .text_range();
    app.select(Selection { file, range });
    f.h.run();
    f
}

fn keys(files: &[(&str, &[u8])], section: &'static str) -> Form {
    let (td, mut h) = project(files);
    h.set_size(WIDE);
    open_section(&mut h, section);
    settle(&mut h);
    let root = td.path().to_path_buf();
    Form { _td: td, root, h }
}

impl Form {
    fn file(&self) -> PathBuf {
        self.root.join("shell.nss")
    }

    fn text(&self) -> String {
        let ws = self.h.state().workspace().unwrap();
        ws.doc(&self.file()).unwrap().text().to_string()
    }

    fn has(&self, label: &str) -> bool {
        self.h.query_all_by_label(label).next().is_some()
    }

    fn on_page(&self) -> bool {
        add_page(&self.h).is_some()
    }

    fn click(&mut self, label: &str) {
        self.h.get_by_label(label).click();
        self.h.run();
    }

    fn press(&mut self, key: Key) {
        self.h.key_press(key);
        self.h.run();
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.h.event(Event::Text(c.to_string()));
            self.h.run();
        }
    }

    fn focused(&self) -> String {
        let nodes = self.h.root().children_recursive();
        let label = |n: egui_kittest::Node| {
            let n = n.accesskit_node();
            n.is_focused().then(|| n.label().unwrap_or_default())
        };
        nodes.filter_map(label).last().unwrap_or_default()
    }

    /// The rows of a list on the page, in order.
    fn rows(&self, list: &str) -> Vec<String> {
        let list = self.h.get_by_label(list);
        list.children_recursive()
            .filter(|n| n.accesskit_node().role() == Role::ListBoxOption)
            .filter_map(|n| n.accesskit_node().label())
            .collect()
    }

    /// The properties the open page offers in the chosen group, or for the search.
    fn offered(&self) -> Vec<String> {
        self.rows("Properties to add")
    }

    /// All it offers, group by group.
    fn all_offered(&mut self) -> Vec<String> {
        let mut all = Vec::new();
        for group in self.rows("Groups") {
            self.row(&group).click();
            self.h.run();
            all.extend(self.offered());
        }
        all
    }

    fn row<'a>(&'a self, name: &'a str) -> egui_kittest::Node<'a> {
        self.h.get_by_role_and_label(Role::ListBoxOption, name)
    }

    /// What the page offers for `query`.
    fn search(&mut self, query: &str) -> Vec<String> {
        self.click("Add property");
        self.type_text(query);
        let found = self.offered();
        // The first empties the search, the second closes the page.
        self.press(Key::Escape);
        assert!(self.on_page());
        self.press(Key::Escape);
        assert!(!self.on_page());
        found
    }

    fn focus(&mut self, label: &str) {
        self.h.get_by_label(label).focus();
        self.h.run();
    }

    fn enabled(&self, label: &str) -> bool {
        !self.h.get_by_label(label).accesskit_node().is_disabled()
    }

    fn can_undo(&self) -> bool {
        let ws = self.h.state().workspace().unwrap();
        ws.doc(&self.file()).unwrap().can_undo()
    }

    /// Everything the page says.
    fn said(&self) -> Vec<String> {
        let nodes = add_page(&self.h).unwrap().children_recursive();
        nodes
            .filter(|n| n.accesskit_node().role() == Role::Label)
            .filter_map(|n| n.accesskit_node().value())
            .collect()
    }

    fn says(&self, line: &str) -> bool {
        self.said().iter().any(|l| l == line)
    }
}

const ITEM: &str = "item(title='x' cmd='y')\n";
/// Its form is without the fixed fields of an item's.
const RULE: &str = "modify(find='y' title='x')\n";

#[test]
fn only_set_fields_and_the_fixed_ones_show() {
    let f = entry("item(title='x' cmd='y' where=1)\n");
    for shown in ["title value", "cmd value", "args value", "Only when value"] {
        assert!(f.has(shown), "{shown}");
    }
    for hidden in [
        "tip value",
        "Set Tip",
        "keys value",
        "image value",
        "Placement",
    ] {
        assert!(!f.has(hidden), "{hidden}");
    }
    // Even without a title: it is what an entry is known by.
    let f = entry("item(image=\\uE001 cmd='y')\n");
    assert!(f.has("title value"));
    // A separator has no title.
    let f = entry("separator\n");
    assert!(!f.has("title value") && f.has("Add property"));
    // A rule needs what it finds its entries by.
    let f = entry("modify(find='x' where=1)\n");
    for shown in ["find value", "where value"] {
        assert!(f.has(shown), "{shown}");
    }
    for hidden in ["title value", "image value", "tip value", "menu value"] {
        assert!(!f.has(hidden), "{hidden}");
    }
    assert!(entry("modify(title='x')\n").has("find value"));
    assert!(!entry("modify(where=1 title='x')\n").has("find value"));
}

#[test]
fn command_shows_until_there_is_one() {
    assert!(entry("item(title='x')\n").has("cmd value"));
    assert!(!entry("item(title='x' cmd-line='dir')\n").has("cmd value"));
    assert!(!entry("item(title='x') { cmd='a' args='b', cmd='c' }\n").has("cmd value"));
    assert!(!entry("menu(title='x')\n{\n}\n").has("cmd value"));
}

// ---- the page ----

#[test]
fn search_finds_labels_names_aliases_and_explanations() {
    let mut f = entry(ITEM);
    // The label, the name in the text, another spelling, and words of the explanation.
    assert_eq!(f.search("run as")[0], "Run as admin, Command");
    assert_eq!(f.search("cmd-pwsh"), ["PowerShell Core, Command"]);
    let mut rule = entry(RULE);
    assert_eq!(rule.search("condition")[0], "Where, Conditions");
    assert_eq!(f.search("pops pointed"), ["Tip, Basic"]);
    assert!(f.search("nothing like this").is_empty());
    // What starts with the words comes first.
    assert_eq!(f.search("se")[0], "Separator, Placement");
}

#[test]
fn every_choice_says_what_it_does() {
    let mut f = entry(ITEM);
    f.click("Add property");
    let group = f.row("Basic").accesskit_node().description().unwrap();
    assert_eq!(group, format!("{} properties", f.offered().len()));
    let tip = f.row("Tip, Basic");
    let about = tip.accesskit_node().description().unwrap();
    assert!(about.contains("pops up"), "{about}");
    assert!(f.all_offered().len() > 20);
}

#[test]
fn the_page_names_what_it_adds_to() {
    for (text, heading) in [
        (ITEM, "Add to 'x'"),
        ("modify(find='y' title='x')\n", "Add to 'Rename y'"),
        ("separator\n", "Add to 'separator'"),
    ] {
        let mut f = entry(text);
        f.click("Add property");
        assert!(f.says(heading), "{heading}: {:?}", f.said());
        // The tab is behind it, and the bar is not.
        assert!(!f.has("Inspector") && f.has("Top bar"));
    }
    let mut f = keys(&[("shell.nss", b"theme.font.size = 12\n")], "theme");
    f.click("Add property");
    assert!(f.says("Add to 'theme'"), "{:?}", f.said());
}

#[test]
fn esc_and_back_return_to_the_tab_and_focus() {
    for back in [false, true] {
        let mut f = entry(ITEM);
        f.focus("Add property");
        f.press(Key::Enter);
        assert!(f.on_page() && !f.has("Inspector"));
        assert_eq!(f.focused(), SEARCH);
        if back {
            f.click("Back");
        } else {
            f.press(Key::Escape);
        }
        assert!(!f.on_page() && f.has("Inspector"), "back: {back}");
        assert_eq!(f.focused(), "Add property", "back: {back}");
        assert_eq!(f.text(), ITEM);
    }
    // Opened with the mouse, and left with the keys on Back and Cancel.
    for label in ["Back", "Cancel"] {
        let mut f = entry(ITEM);
        choose_property(&mut f.h, "Run as admin, Command");
        f.focus(label);
        f.press(Key::Enter);
        assert!(!f.on_page(), "{label}");
        assert_eq!(f.focused(), "Add property", "{label}");
        assert_eq!(f.text(), ITEM);
    }
}

#[test]
fn a_filled_search_and_an_open_list_take_the_first_esc() {
    let mut f = entry(ITEM);
    f.click("Add property");
    f.type_text("window");
    f.press(Key::Escape);
    assert!(f.on_page());
    assert_eq!(f.focused(), SEARCH);
    assert_eq!(f.rows("Groups").len(), 5);
    f.press(Key::Escape);
    assert!(!f.on_page());

    choose_property(&mut f.h, "Window, Command");
    f.click("window value");
    assert!(eframe::egui::Popup::is_any_open(&f.h.ctx));
    f.press(Key::Escape);
    assert!(f.on_page() && !eframe::egui::Popup::is_any_open(&f.h.ctx));
    f.press(Key::Escape);
    assert!(!f.on_page());
    assert_eq!(f.text(), ITEM);
}

#[test]
fn choosing_a_tab_closes_the_page() {
    for tab in ["Rules", "Text"] {
        let mut f = entry(ITEM);
        choose_property(&mut f.h, "Run as admin, Command");
        f.h.get_by_label("Top bar").get_by_label(tab).click();
        f.h.run();
        assert!(!f.on_page(), "{tab}");
        assert_eq!(f.text(), ITEM);
        assert!(!f.can_undo());
    }
}

#[test]
fn no_key_reaches_the_entry_or_text_behind_a_page() {
    let mut f = entry(ITEM);
    // Something to undo, and unsaved.
    f.click("Clear Command");
    settle(&mut f.h);
    let text = f.text();
    assert_ne!(text, ITEM);
    f.click("Add property");
    let command = Modifiers::COMMAND;
    // From the search field, from a row, and with the focus nowhere.
    for place in [SEARCH, "Tip, Basic", ""] {
        match place {
            "" => f.h.ctx.memory_mut(|m| {
                let id = m.focused().unwrap();
                m.surrender_focus(id);
            }),
            place => f.focus(place),
        }
        for (modifiers, key) in [
            (Modifiers::NONE, Key::Delete),
            (command, Key::Z),
            (command, Key::Y),
            (command, Key::D),
            (command, Key::E),
            (command, Key::Num3),
            (Modifiers::ALT, Key::ArrowDown),
            (Modifiers::ALT, Key::ArrowUp),
            (Modifiers::SHIFT.plus(Modifiers::ALT), Key::F),
        ] {
            f.h.key_press_modifiers(modifiers, key);
            f.h.run();
            assert_eq!(f.text(), text, "{key:?} in {place}");
            assert!(f.on_page(), "{key:?} in {place}");
        }
        for event in [Event::Copy, Event::Cut, Event::Paste("separator".into())] {
            f.h.event(event);
            f.h.run();
            assert_eq!(f.text(), text, "the clipboard in {place}");
        }
    }
    // Saving is not about what is behind it.
    f.h.key_press_modifiers(command, Key::S);
    f.h.run();
    assert_eq!(std::fs::read_to_string(f.file()).unwrap(), text);
    assert!(f.on_page());
}

#[test]
fn nothing_is_written_before_add() {
    let mut f = entry(ITEM);
    // Looked at, one after the other, with their values changed.
    choose_property(&mut f.h, "Tip, Basic");
    f.click("tip value");
    f.type_text("Hello");
    assert!(f.enabled("Add"));
    f.row("Keys, Basic").click();
    f.h.run();
    // Another one starts afresh.
    assert!(!f.enabled("Add"));
    f.row("Command").click();
    f.h.run();
    f.row("Run as admin, Command").click();
    f.h.run();
    f.click("admin value");
    assert_eq!(f.text(), ITEM);
    assert!(!f.can_undo());
    f.press(Key::Escape);
    assert_eq!(f.text(), ITEM);
    assert!(!f.has("tip value") && !f.has("admin value"));

    add_property(&mut f.h, "Tip, Basic", "Hé");
    let added = "item(title='x' cmd='y' tip='Hé')\n";
    assert_eq!(f.text(), added);
    assert!(!f.on_page());
    assert_eq!(f.focused(), "tip value");
    f.h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    f.h.run();
    assert_eq!(f.text(), ITEM);
    assert!(!f.can_undo(), "one step");
}

#[test]
fn written_as_shows_the_text() {
    let mut f = entry(ITEM);
    choose_property(&mut f.h, "Run as admin, Command");
    assert!(
        f.says("Written as") && f.says("admin=true"),
        "{:?}",
        f.said()
    );
    f.click("admin value");
    assert!(f.says("admin=false"), "{:?}", f.said());
    f.click("Other ways to write Value");
    f.click("The word admin");
    assert!(f.says("admin"), "{:?}", f.said());
    f.click("Add");
    assert_eq!(f.text(), "item(title='x' cmd='y' admin)\n");

    // As the rest of the file is written.
    let mut f = entry("item(title=\"x\")\nitem(title=\"y\" tip=\"a\")\n");
    choose_property(&mut f.h, "Tip, Basic");
    f.click("tip value");
    f.type_text("it's");
    assert!(f.says("tip=\"it's\""), "{:?}", f.said());
    f.click("Add");
    assert!(f.text().starts_with("item(title=\"x\" tip=\"it's\")\n"));

    // A key with the section it needs.
    let mut f = keys(&[("shell.nss", b"item(title='a')\n")], "theme");
    choose_property(&mut f.h, "Size, Font");
    let written = f.said().into_iter().find(|l| l.contains("font.size"));
    let written = written.expect("the key's text");
    f.click("Add");
    assert!(f.text().ends_with(&format!("{written}\n")), "{}", f.text());
    assert!(written.starts_with("theme"), "{written}");
}

#[test]
fn a_value_that_is_not_valid_yet_says_why() {
    let mut f = entry(ITEM);
    choose_property(&mut f.h, "Tip, Basic");
    assert!(!f.enabled("Add"));
    assert!(f.says("There is no value yet."), "{:?}", f.said());
    f.row("Command").click();
    f.h.run();
    // ƒx is there as on a row, and Enter adds nothing while it is wrong.
    f.row("Run as admin, Command").click();
    f.h.run();
    f.click("Value as expression");
    f.h.run();
    f.click("admin value");
    f.type_text(" ==");
    assert!(!f.enabled("Add"));
    let why = |l: &String| l.starts_with("Not valid yet: ");
    assert!(f.said().iter().any(why), "{:?}", f.said());
    f.press(Key::Enter);
    assert!(f.on_page());
    assert_eq!(f.focused(), "admin value");
    f.type_text(" 1");
    assert!(f.says("admin=true == 1"), "{:?}", f.said());
    f.press(Key::Enter);
    assert_eq!(f.text(), "item(title='x' cmd='y' admin=true == 1)\n");
}

/// There is no last good version of the file: what is in it is not written over.
#[test]
fn a_file_with_errors_says_so_before_add() {
    let mut f = entry(ITEM);
    let broken = format!("{ITEM}item(title=\n");
    let file = f.file();
    change_on_disk(&mut f.h, &file, &broken);
    settle(&mut f.h);
    choose_property(&mut f.h, "Run as admin, Command");
    assert!(!f.enabled("Add"));
    assert!(f.said().iter().any(|l| l.contains("shell.nss has errors")));
}

#[test]
fn arrows_and_enter_add_without_the_mouse() {
    let mut f = entry(ITEM);
    f.focus("Add property");
    f.press(Key::Enter);
    assert_eq!(f.focused(), SEARCH);
    // Tab goes from column to column, the arrows go through a list.
    f.press(Key::Tab);
    assert_eq!(f.focused(), "Basic");
    f.press(Key::ArrowDown);
    f.press(Key::ArrowDown);
    assert_eq!(f.focused(), "Conditions");
    f.press(Key::End);
    let last = f.focused();
    assert_eq!(f.rows("Groups").last(), Some(&last));
    f.press(Key::ArrowUp);
    assert_eq!(f.focused(), "Command");
    f.press(Key::Tab);
    let offered = f.offered();
    assert_eq!(f.focused(), offered[0]);
    f.press(Key::ArrowDown);
    assert_eq!(f.focused(), offered[1]);
    f.press(Key::ArrowUp);
    let admin = offered.iter().position(|n| n == "Run as admin, Command");
    for _ in 0..admin.unwrap() {
        f.press(Key::ArrowDown);
    }
    assert_eq!(f.focused(), "Run as admin, Command");
    assert!(f.says("admin=true"), "{:?}", f.said());
    f.press(Key::Enter);
    assert_eq!(f.focused(), "admin value");
    f.press(Key::Space);
    assert!(f.says("admin=false"));
    f.press(Key::Enter);
    assert_eq!(f.text(), "item(title='x' cmd='y' admin=false)\n");
    assert_eq!(f.focused(), "admin value");

    // From the search: Enter goes to what it finds first.
    f.focus("Add property");
    f.press(Key::Enter);
    f.type_text("tip");
    f.press(Key::Enter);
    assert_eq!(f.focused(), "Tip, Basic");
    f.press(Key::Enter);
    assert_eq!(f.focused(), "tip value");
    f.type_text("Hi");
    f.press(Key::Enter);
    assert_eq!(f.text(), "item(title='x' cmd='y' admin=false tip='Hi')\n");
    assert_eq!(f.focused(), "tip value");
}

#[test]
fn a_double_click_goes_to_the_value() {
    let mut f = entry(ITEM);
    f.click("Add property");
    let at = f.row("Tip, Basic").rect().center();
    double_click(&mut f.h, at);
    assert_eq!(f.focused(), "tip value");
}

#[test]
fn a_changed_file_closes_the_page_with_a_note() {
    // The item is gone in the first, and with it what opened the page.
    let changes = [
        ("separator\nitem(title='x')\n", ""),
        ("item(title='x' cmd='y')\nseparator\n", "Add property"),
    ];
    for (changed, focused) in changes {
        let mut f = entry(ITEM);
        choose_property(&mut f.h, "Run as admin, Command");
        // The value has the focus, and goes.
        f.row("Run as admin, Command").focus();
        f.press(Key::Enter);
        assert_eq!(f.focused(), "admin value");
        let file = f.file();
        change_on_disk(&mut f.h, &file, changed);
        settle(&mut f.h);
        assert!(!f.on_page());
        assert_eq!(f.focused(), focused);
        let note = "The file changed, so \"Add to 'x'\" closed; nothing was written";
        assert!(status_text(&f.h).contains(note), "{}", status_text(&f.h));
        assert_eq!(f.text(), changed);
    }
}

#[test]
fn a_narrow_window_has_one_column_at_a_time() {
    let mut f = entry(ITEM);
    f.click("Add property");
    f.h.set_size(NARROW);
    f.h.run();
    let shown = |f: &Form| ["Groups", "Properties to add", "Add"].map(|l| f.has(l));
    assert_eq!(shown(&f), [true, false, false]);
    f.row("Command").click();
    f.h.run();
    assert_eq!(shown(&f), [false, true, false]);
    // Only the rows in sight are there.
    let first = f.offered()[0].clone();
    f.focus(&first);
    while f.focused() != "Run as admin, Command" {
        f.press(Key::ArrowDown);
    }
    f.row("Run as admin, Command").click();
    f.h.run();
    assert_eq!(shown(&f), [false, false, true]);
    // A step back each, with the focus where one came from.
    f.press(Key::Escape);
    assert_eq!(shown(&f), [false, true, false]);
    assert_eq!(f.focused(), "Run as admin, Command");
    f.press(Key::Enter);
    assert_eq!(shown(&f), [false, false, true]);
    f.click("Back");
    f.click("Back");
    assert_eq!(shown(&f), [true, false, false]);
    assert_eq!(f.focused(), "Command");
    f.press(Key::Escape);
    assert!(!f.on_page());
    assert_eq!(f.text(), ITEM);

    // What the search finds is below it.
    f.h.get_by_label("Add property").scroll_to_me();
    f.h.run();
    f.click("Add property");
    f.type_text("run as");
    assert_eq!(f.offered()[0], "Run as admin, Command");
    f.press(Key::Enter);
    f.press(Key::Enter);
    assert_eq!(shown(&f), [false, false, true]);
    f.press(Key::Enter);
    assert_eq!(f.text(), "item(title='x' cmd='y' admin=true)\n");
}

/// A picture is picked on a page over this one, which then has it as its value.
#[test]
fn the_icon_picker_gives_the_value_to_the_page() {
    let mut f = entry("item(title='x' cmd='y')\n");
    choose_property(&mut f.h, "Image, Basic");
    f.click("pick image");
    assert!(icon_page(&f.h).is_some() && !f.on_page());
    f.press(Key::Escape);
    assert!(f.on_page() && !icon_page(&f.h).is_some());
    f.click("pick image");
    f.row("Swatch").click();
    f.h.run();
    f.click("Use this icon");
    assert!(f.on_page());
    assert_eq!(f.text(), ITEM);
    assert!(f.says("image=#808080"), "{:?}", f.said());
    f.click("Add");
    assert_eq!(f.text(), "item(title='x' cmd='y' image=#808080)\n");
}

// ---- what is added ----

#[test]
fn each_kind_of_property_opens_its_editor() {
    let mut f = entry(RULE);
    choose_property(&mut f.h, "Where, Conditions");
    assert!(f.has("where value") && !f.enabled("Add"));
    assert_eq!(f.text(), RULE);
    let mut f = entry(ITEM);
    add_property(&mut f.h, "Run as admin, Command", "");
    assert_eq!(f.text(), "item(title='x' cmd='y' admin=true)\n");
    assert_eq!(f.focused(), "admin value");
}

#[test]
fn an_added_key_is_shown_whatever_was() {
    let mut f = keys(&[("shell.nss", b"theme.font.size = 12\n")], "theme");
    show_key(&mut f.h, "border.enabled");
    add_property(&mut f.h, "Name, Font", "t");
    settle(&mut f.h);
    assert_eq!(f.focused(), "font.name value");
    assert!(!f.has("border.enabled value"));
}

#[test]
fn clearing_removes_the_row_and_focuses_add_property() {
    let mut f = entry("item(title='x' cmd='y' tip='t')\n");
    f.h.get_by_label("Clear Tip").focus();
    f.h.run();
    f.press(Key::Enter);
    assert_eq!(f.text(), ITEM);
    assert!(!f.has("tip value") && !f.has("Set Tip"));
    assert_eq!(f.focused(), "Add property");
    // A fixed one stays, and gets the focus itself.
    for (mut f, focused) in [(f, "title value"), (entry(RULE), "Add property")] {
        f.h.get_by_label("Clear Title").focus();
        f.h.run();
        f.press(Key::Enter);
        assert_eq!(f.focused(), focused);
    }
}

#[test]
fn undo_brings_it_back() {
    let text = "item(title='x' cmd='y' tip='t')\n";
    let mut f = entry(text);
    f.click("Clear Tip");
    f.h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    f.h.run();
    assert_eq!(f.text(), text);
    assert!(f.has("tip value"));
}

#[test]
fn an_unapplied_draft_keeps_its_row() {
    let mut f = entry(RULE);
    add_property(&mut f.h, "Where, Conditions", "1");
    let added = f.text();
    f.h.key_press(Key::Home);
    f.type_text("(");
    assert_eq!(f.text(), added);
    f.h.get_by_label("title value").focus();
    f.h.run();
    settle(&mut f.h);
    let shown = f.h.get_by_label("where value").value();
    assert_eq!(shown.as_deref(), Some("(1"));
    f.click("Add property");
    assert!(!f.all_offered().contains(&"Where, Conditions".to_string()));
}

#[test]
fn an_alias_or_a_repeat_is_not_offered_again() {
    let mut f = entry("item(text='x' command='y' tip='a' tip='b')\n");
    assert!(f.has("title value") && f.has("cmd value") && f.has("tip value"));
    f.click("Add property");
    let offered = f.all_offered();
    for no in ["Title, Basic", "Command, Command", "Tip, Basic"] {
        assert!(!offered.contains(&no.to_string()), "{no}");
    }
}

#[test]
fn the_other_ways_stay_on_the_row() {
    let mut f = entry(ITEM);
    add_property(&mut f.h, "Run as admin, Command", "");
    f.click("Other ways to write Run as admin");
    f.click("The word admin");
    assert_eq!(f.text(), "item(title='x' cmd='y' admin)\n");
    f.click("admin value");
    f.click("Expression (ƒx)");
    assert_eq!(f.focused(), "admin value");
    // Tip has no bare word, so ƒx is enough.
    add_property(&mut f.h, "Tip, Basic", "t");
    assert!(!f.has("Other ways to write Tip"));
}

#[test]
fn theme_and_settings_work_the_same() {
    let text = "theme{\n\tborder.enabled = true\n}\n";
    let mut f = keys(&[("shell.nss", text.as_bytes())], "theme");
    show_key(&mut f.h, "border.enabled");
    assert!(f.has("Clear Border") && !f.has("Set Opacity"));
    add_property(&mut f.h, "Opacity, Background", "");
    let with = text.replace("}\n", "\tbackground.opacity = 0\n}\n");
    assert_eq!(f.text(), with);
    assert_eq!(f.focused(), "background.opacity value");
    settle(&mut f.h);
    f.click("Clear Opacity");
    settle(&mut f.h);
    assert_eq!(f.text(), text);
    // The key is still there to be set again.
    assert!(f.has("Set Opacity"));
    assert_eq!(f.focused(), "background.opacity value");

    let mut f = keys(&[("shell.nss", b"settings{\n}\n")], "settings");
    add_property(&mut f.h, "Windows, Exclude", "x");
    assert_eq!(f.focused(), "exclude.window value");
}

#[test]
fn a_key_set_in_another_file_shows() {
    let files: [(&str, &[u8]); 2] = [
        ("shell.nss", b"import 'look.nss'\n"),
        ("look.nss", b"theme.font.size = 12\n"),
    ];
    let mut f = keys(&files, "theme");
    show_key(&mut f.h, "font.size");
    assert!(f.has("Clear Size") && f.has("look.nss:1"));
    f.click("Add property");
    assert!(!f.all_offered().contains(&"Size, Font".to_string()));
}

#[test]
fn a_long_list_keeps_add_property_in_view() {
    use std::fmt::Write as _;
    let mut text = String::from("theme{\n");
    for f in nss_model::keys::key_fields("theme").iter().take(40) {
        writeln!(text, "\t{} = 1", f.key).unwrap();
    }
    text.push_str("}\n");
    let mut f = keys(&[("shell.nss", text.as_bytes())], "theme");
    let button = |f: &Form| f.h.get_by_label("Add property").rect();
    let row = |f: &Form| list_row(&f.h, "Dark mode").rect();
    show_key(&mut f.h, "dark");
    // Clearing a key does not scroll away from the others.
    let (was, before) = (button(&f), row(&f));
    assert!(was.max.y < 300.0, "{was:?}");
    f.click("Clear Dark mode");
    settle(&mut f.h);
    assert_eq!((button(&f), row(&f)), (was, before));
}

/// The files start closed, as they do for a user.
fn started(files: &[(&str, &str)]) -> Form {
    let td = tempfile::tempdir().unwrap();
    for (name, text) in files {
        std::fs::write(td.path().join(name), text).unwrap();
    }
    let root = td.path().to_path_buf();
    let h = harness_as_started(nss_editor::app::App::new(Some(root.clone()), None));
    Form { _td: td, root, h }
}

const BORDER: &str = "theme{\n\tborder.enabled = true\n}\n";

#[test]
fn a_form_edit_is_undone_and_saved_with_no_file_open() {
    let mut f = started(&[("shell.nss", BORDER)]);
    open_section(&mut f.h, "theme");
    settle(&mut f.h);
    show_key(&mut f.h, "border.enabled");
    f.click("Clear Border");
    assert_ne!(f.text(), BORDER);
    f.h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    f.h.run();
    assert_eq!(f.text(), BORDER);
    settle(&mut f.h);
    f.click("Clear Border");
    f.h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    f.h.run();
    let saved = std::fs::read_to_string(f.file()).unwrap();
    assert!(!saved.contains("border"), "{saved}");
}

#[test]
fn undo_and_save_act_on_the_file_the_form_changed() {
    let shell = "import 'look.nss'\nitem(title='one')\n";
    let mut f = started(&[("shell.nss", shell), ("look.nss", BORDER)]);
    let (main, look) = (f.file(), f.root.join("look.nss"));
    f.h.state_mut().open_file(&main);
    open_section(&mut f.h, "theme");
    settle(&mut f.h);
    show_key(&mut f.h, "border.enabled");
    f.click("Clear Border");
    f.h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    f.h.run();
    let saved = std::fs::read_to_string(&look).unwrap();
    assert!(!saved.contains("border"), "{saved}");
    f.h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    f.h.run();
    let ws = f.h.state().workspace().unwrap();
    assert_eq!(ws.doc(&look).unwrap().text(), BORDER);
    assert_eq!(f.text(), shell);
}

#[test]
fn leaving_the_page_drops_what_was_typed() {
    type Leave = fn(&mut Form);
    let ways: [(&str, Leave); 4] = [
        ("Esc", |f| f.press(Key::Escape)),
        ("Back", |f| f.click("Back")),
        ("Cancel", |f| f.click("Cancel")),
        ("a tab", |f| {
            open_tab(&mut f.h, Tab::Preview);
            open_tab(&mut f.h, Tab::Menu);
        }),
    ];
    for (name, leave) in ways {
        let mut f = entry(ITEM);
        choose_property(&mut f.h, "Directory, Command");
        f.click("Value as expression");
        f.focus("dir value");
        f.type_text("(1 +");
        leave(&mut f);
        assert!(!f.on_page(), "{name}");
        assert!(f.has("Add property") && !f.has("dir value"), "{name}");
        assert_eq!(f.text(), ITEM, "{name}");
    }
    // From the icon picker that was opened for the value too.
    let mut f = entry(ITEM);
    choose_property(&mut f.h, "Image, Basic");
    f.click("Value as expression");
    f.focus("image value");
    f.type_text("(1 +");
    f.click("pick image");
    open_tab(&mut f.h, Tab::Preview);
    open_tab(&mut f.h, Tab::Menu);
    assert!(f.has("Add property") && !f.has("image value"));
}

/// Formatting changes what is above the item and the item itself.
const MESSY: &str = "separator\nitem( title='a'   cmd='b' )\n  item(title='x'   cmd='y' )\n";

fn messy() -> Form {
    let mut f = entry(MESSY);
    let file = f.file();
    f.h.state_mut().set_format_on_save(true);
    let app = f.h.state_mut();
    let doc = app.workspace_mut().unwrap().doc_mut(&file).unwrap();
    let at = TextSize::try_from(MESSY.find("item(title='x'").unwrap()).unwrap();
    let range = entry_at(&doc.parsed().root, at)
        .unwrap()
        .syntax()
        .text_range();
    app.select(Selection { file, range });
    settle(&mut f.h);
    f
}

fn save(f: &mut Form) {
    f.h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    f.h.run();
    settle(&mut f.h);
}

#[test]
fn saving_with_formatting_keeps_the_page_and_the_value() {
    let mut f = messy();
    choose_property(&mut f.h, "Directory, Command");
    f.row("Directory, Command").focus();
    f.press(Key::Enter);
    f.type_text("C:/a");
    save(&mut f);
    let formatted = f.text();
    assert!(formatted.contains("item(title='x' cmd='y')"), "{formatted}");
    assert_eq!(std::fs::read_to_string(f.file()).unwrap(), formatted);
    assert!(f.on_page(), "{}", status_text(&f.h));
    assert!(!status_text(&f.h).contains("closed"));
    assert_eq!(f.focused(), "dir value");
    assert!(f.says("dir='C:/a'"), "{:?}", f.said());
    // Typing goes on where it was.
    f.type_text("b");
    f.click("Add");
    let written = formatted.replace("cmd='y'", "cmd='y' dir='C:/ab'");
    assert_eq!(f.text(), written);
    assert_eq!(f.focused(), "dir value");
}

#[test]
fn saving_with_formatting_keeps_a_value_that_is_not_valid_yet() {
    let mut f = messy();
    choose_property(&mut f.h, "Directory, Command");
    f.click("Value as expression");
    f.focus("dir value");
    f.type_text("(1 +");
    save(&mut f);
    assert!(f.on_page());
    assert!(!f.enabled("Add"));
    f.type_text(" 2)");
    f.click("Add");
    assert!(f.text().contains("dir=(1 + 2)"), "{}", f.text());
    assert!(
        f.text().contains("item(title='x' cmd='y' dir="),
        "{}",
        f.text()
    );
}

#[test]
fn saving_with_formatting_keeps_the_page_of_a_theme() {
    let text = "theme\n{\nfont.size = 12\n      border.enabled = true\n}\n";
    let mut f = keys(&[("shell.nss", text.as_bytes())], "theme");
    f.h.state_mut().set_format_on_save(true);
    let file = f.file();
    let app = f.h.state_mut();
    app.open_file(&file);
    settle(&mut f.h);
    choose_property(&mut f.h, "Opacity, Background");
    // It says what will be written, the value it starts with.
    let written = f.said().iter().find(|l| l.contains("opacity")).cloned();
    save(&mut f);
    assert_ne!(f.text(), text);
    assert!(f.on_page(), "{}", status_text(&f.h));
    assert_eq!(
        f.said().iter().find(|l| l.contains("opacity")).cloned(),
        written
    );
    f.click("Add");
    assert!(f.text().contains("opacity"), "{}", f.text());
}

#[test]
fn a_key_that_another_file_gained_can_not_be_added() {
    let files: [(&str, &[u8]); 2] = [
        ("shell.nss", b"import 'imports/theme.nss'\n"),
        ("imports/theme.nss", b"theme\n{\n\tfont.size = 12\n}\n"),
    ];
    let mut f = keys(&files, "theme");
    choose_property(&mut f.h, "Opacity, Background");
    assert!(f.enabled("Add"));
    // New keys go to the theme's file.
    let file = f.file();
    let changed = "theme { background.opacity = 50 }\nimport 'imports/theme.nss'\n";
    change_on_disk(&mut f.h, &file, changed);
    settle(&mut f.h);
    assert!(f.on_page() && !f.enabled("Add"));
    let why = "background.opacity is set in shell.nss now";
    assert!(f.says(why), "{:?}", f.said());
}

#[test]
fn the_buttons_stay_in_a_low_window() {
    let mut f = entry(RULE);
    f.h.set_size(NARROW);
    f.h.run();
    choose_property(&mut f.h, "Type, Conditions");
    // The list of types is higher than the window.
    let bar = status_top(&f.h);
    for label in ["Add", "Cancel"] {
        let button = f.h.get_by_label(label).rect();
        assert!(button.bottom() <= bar, "{label}: {button} {bar}");
    }
}

#[test]
fn a_check_box_starts_where_its_label_does() {
    let left = |f: &Form, label: &str| f.h.get_by_label(label).rect().left();
    // Its place is as high as a field, with the box in the middle.
    let boxed = |f: &Form| f.h.get_by_label("admin value").rect().center().x - 8.0;
    let mut f = entry("item(title='x' cmd='y' admin=true)\n");
    f.h.get_by_label("admin value").scroll_to_me();
    f.h.run();
    let title = f.h.get_by_label("title value").rect().left();
    assert!((boxed(&f) - title).abs() < 1.0, "{} {title}", boxed(&f));
    let mut f = entry(ITEM);
    choose_property(&mut f.h, "Run as admin, Command");
    assert!((boxed(&f) - left(&f, "Value")).abs() < 1.0);
    assert_eq!(left(&f, "Written as"), left(&f, "Value"));
}
