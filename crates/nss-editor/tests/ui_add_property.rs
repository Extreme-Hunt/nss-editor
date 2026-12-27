//! The forms show what is set; everything else is in the list of "Add property".

mod common;

use std::path::PathBuf;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Event, Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::Selection;
use nss_model::locate::entry_at;
use rowan::TextSize;

struct Form {
    _td: tempfile::TempDir,
    root: PathBuf,
    h: H,
}

const SEARCH: &str = "Search properties";

fn entry(text: &str) -> Form {
    let (td, h) = project(&[("shell.nss", text.as_bytes())]);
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
    h.state_mut().show_key_form(section);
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

    /// The properties the open list offers, in order.
    fn offered(&self) -> Vec<String> {
        let list = self.h.get_by_label("Properties to add");
        list.children_recursive()
            .filter(|n| n.accesskit_node().role() == Role::Button)
            .filter_map(|n| n.accesskit_node().label())
            .collect()
    }

    /// What the list offers for `query`.
    fn search(&mut self, query: &str) -> Vec<String> {
        self.click("Add property");
        self.type_text(query);
        let found = self.offered();
        self.press(Key::Escape);
        found
    }
}

const ITEM: &str = "item(title='x' cmd='y')\n";
/// Its form has groups, and is without the fixed fields of an item's.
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
    // A rule has "Set" for what it changes most.
    let f = entry("modify(find='x' where=1)\n");
    for shown in ["find value", "where value", "Set Title", "Set Image"] {
        assert!(f.has(shown), "{shown}");
    }
    for hidden in ["Set Tip", "Set Keys", "Placement", "State"] {
        assert!(!f.has(hidden), "{hidden}");
    }
}

#[test]
fn command_shows_until_there_is_one() {
    assert!(entry("item(title='x')\n").has("cmd value"));
    assert!(!entry("item(title='x' cmd-line='dir')\n").has("cmd value"));
    assert!(!entry("item(title='x') { cmd='a' args='b', cmd='c' }\n").has("cmd value"));
    assert!(!entry("menu(title='x')\n{\n}\n").has("cmd value"));
}

#[test]
fn search_finds_label_name_alias_and_explanation() {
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
    let tip = f.h.get_by_label("Tip, Basic");
    let about = tip.accesskit_node().description().unwrap();
    assert!(about.contains("pops up"), "{about}");
    assert!(f.offered().len() > 20);
}

#[test]
fn keyboard_adds_a_property_with_its_editor_focused() {
    let mut f = entry(ITEM);
    f.h.get_by_label("Add property").focus();
    f.h.run();
    f.press(Key::Enter);
    assert_eq!(f.focused(), SEARCH);
    f.type_text("tip");
    f.press(Key::Enter);
    assert_eq!(f.focused(), "tip value");
    assert_eq!(f.text(), ITEM);
    f.type_text("Hi");
    assert_eq!(f.text(), "item(title='x' cmd='y' tip='Hi')\n");

    // Down goes through the list, Up from the first back to the search.
    f.h.get_by_label("Add property").focus();
    f.h.run();
    f.press(Key::Enter);
    f.press(Key::ArrowDown);
    let first = f.focused();
    f.press(Key::ArrowDown);
    let second = f.focused();
    assert_ne!(first, second);
    assert_eq!(f.offered()[..2], [first.clone(), second]);
    f.press(Key::ArrowUp);
    assert_eq!(f.focused(), first);
    f.press(Key::ArrowUp);
    assert_eq!(f.focused(), SEARCH);
    // Esc gives the focus back and adds nothing.
    f.press(Key::Escape);
    assert_eq!(f.focused(), "Add property");
    assert_eq!(f.text(), "item(title='x' cmd='y' tip='Hi')\n");
}

#[test]
fn each_kind_of_property_opens_its_editor() {
    let mut f = entry(RULE);
    add_property(&mut f.h, "Where, Conditions");
    assert_eq!(f.focused(), "where value");
    assert_eq!(f.text(), RULE);
    let mut f = entry(ITEM);
    add_property(&mut f.h, "Run as admin, Command");
    assert_eq!(f.text(), "item(title='x' cmd='y' admin=true)\n");
    assert_eq!(f.focused(), "admin value");
}

#[test]
fn a_property_opens_its_closed_group() {
    let mut f = entry(RULE);
    f.click("Basic");
    settle(&mut f.h);
    assert!(!f.has("title value"));
    add_property(&mut f.h, "Tip, Basic");
    settle(&mut f.h);
    assert_eq!(f.focused(), "tip value");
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
    for (mut f, focused) in [(f, "title value"), (entry(RULE), "Set Title")] {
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
    add_property(&mut f.h, "Where, Conditions");
    f.type_text("(1");
    assert_eq!(f.text(), RULE);
    f.h.get_by_label("title value").focus();
    f.h.run();
    settle(&mut f.h);
    let shown = f.h.get_by_label("where value").value();
    assert_eq!(shown.as_deref(), Some("(1"));
    f.click("Add property");
    assert!(!f.offered().contains(&"Where, Conditions".to_string()));
}

#[test]
fn an_alias_or_a_repeat_is_not_offered_again() {
    let mut f = entry("item(text='x' command='y' tip='a' tip='b')\n");
    assert!(f.has("title value") && f.has("cmd value") && f.has("tip value"));
    f.click("Add property");
    let offered = f.offered();
    for no in ["Title, Basic", "Command, Command", "Tip, Basic"] {
        assert!(!offered.contains(&no.to_string()), "{no}");
    }
}

#[test]
fn the_other_ways_stay_on_the_row() {
    let mut f = entry(ITEM);
    add_property(&mut f.h, "Run as admin, Command");
    f.click("Other ways to write Run as admin");
    f.click("The word admin");
    assert_eq!(f.text(), "item(title='x' cmd='y' admin)\n");
    f.click("admin value");
    f.click("Expression (ƒx)");
    assert_eq!(f.focused(), "admin value");
    // Tip has no bare word, so ƒx is enough.
    add_property(&mut f.h, "Tip, Basic");
    assert!(!f.has("Other ways to write Tip"));
}

#[test]
fn theme_and_settings_work_the_same() {
    let text = "theme{\n\tborder.enabled = true\n}\n";
    let mut f = keys(&[("shell.nss", text.as_bytes())], "theme");
    assert!(f.has("Clear Border") && !f.has("Set Opacity") && !f.has("Shadow"));
    add_property(&mut f.h, "Opacity, Background");
    let with = text.replace("}\n", "\tbackground.opacity = 0\n}\n");
    assert_eq!(f.text(), with);
    assert_eq!(f.focused(), "background.opacity value");
    settle(&mut f.h);
    f.click("Clear Opacity");
    settle(&mut f.h);
    assert_eq!(f.text(), text);
    assert_eq!(f.focused(), "Add property");

    let mut f = keys(&[("shell.nss", b"settings{\n}\n")], "settings");
    assert!(f.has("Nothing is set."));
    add_property(&mut f.h, "Windows, Exclude");
    assert_eq!(f.focused(), "exclude.window value");
}

#[test]
fn a_key_set_in_another_file_shows() {
    let files: [(&str, &[u8]); 2] = [
        ("shell.nss", b"import 'look.nss'\n"),
        ("look.nss", b"theme.font.size = 12\n"),
    ];
    let mut f = keys(&files, "theme");
    assert!(f.has("Clear Size") && f.has("look.nss:1"));
    f.click("Add property");
    assert!(!f.offered().contains(&"Size, Font".to_string()));
}

#[test]
fn a_long_form_keeps_add_property_in_view() {
    use std::fmt::Write as _;
    let mut text = String::from("theme{\n");
    for f in nss_model::keys::key_fields("theme").iter().take(40) {
        writeln!(text, "\t{} = 1", f.key).unwrap();
    }
    text.push_str("}\n");
    let mut f = keys(&[("shell.nss", text.as_bytes())], "theme");
    let button = |f: &Form| f.h.get_by_label("Add property").rect();
    let title = |f: &Form| f.h.get_by_label("name value").rect().min.y;
    assert!(button(&f).max.y < 300.0, "{:?}", button(&f));
    // Clearing a key does not scroll away from the others.
    let (before, was) = (title(&f), button(&f));
    f.click("Clear Dark mode");
    settle(&mut f.h);
    assert_eq!(f.focused(), "Add property");
    assert_eq!((title(&f), button(&f)), (before, was));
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
    f.h.state_mut().show_key_form("theme");
    settle(&mut f.h);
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
    f.h.state_mut().show_key_form("theme");
    settle(&mut f.h);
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
fn delete_in_the_list_leaves_the_entry() {
    let mut f = entry(ITEM);
    f.click("Add property");
    f.press(Key::ArrowDown);
    f.press(Key::Delete);
    f.h.key_press_modifiers(Modifiers::COMMAND, Key::D);
    f.h.run();
    assert_eq!(f.text(), ITEM);
}
