//! Undo, Redo and Save act on the last change, wherever it was made, and a change made outside the
//! text is one step.

mod common;

use std::collections::BTreeMap;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Tab};

const CTRL: Modifiers = Modifiers::COMMAND;

struct P {
    td: tempfile::TempDir,
    h: H,
}

type Texts = BTreeMap<String, String>;

fn open(files: &[(&str, &str)], tab: Tab) -> P {
    let td = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let path = td.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let mut h = harness_as_started(App::new(Some(td.path().to_path_buf()), None));
    h.set_size(vec2(1280.0, 1400.0));
    h.run();
    open_tab(&mut h, tab);
    P { td, h }
}

impl P {
    /// The texts of all files as they are in the editor.
    fn texts(&self) -> Texts {
        let ws = self.h.state().workspace().unwrap();
        let name = |p: &std::path::Path| {
            let rel = p.strip_prefix(ws.root()).unwrap();
            rel.to_string_lossy().replace('\\', "/")
        };
        let of = |p| ws.doc(p).unwrap().text().to_string();
        ws.files().map(|p| (name(p), of(p))).collect()
    }

    fn text(&self, name: &str) -> String {
        self.texts()[name].clone()
    }

    fn on_disk(&self, name: &str) -> String {
        std::fs::read_to_string(self.td.path().join(name)).unwrap()
    }

    fn press(&mut self, modifiers: Modifiers, key: Key) {
        self.h.key_press_modifiers(modifiers, key);
        self.h.run();
        settle(&mut self.h);
    }

    fn undo(&mut self) {
        self.press(CTRL, Key::Z);
    }

    /// Clicks what is called `name` in the details.
    fn click(&mut self, name: &str) {
        let node = |p: &P, act: &dyn Fn(&egui_kittest::Node)| {
            act(&p.h.get_by_label("Details panel").get_by_label(name));
        };
        node(self, &|n| n.scroll_to_me());
        self.h.run();
        node(self, &|n| n.click());
        self.h.run();
        settle(&mut self.h);
    }

    /// Clicks a button anywhere.
    fn button(&mut self, name: &str) {
        self.h.get_by_role_and_label(Role::Button, name).click();
        self.h.run();
        settle(&mut self.h);
    }

    /// Clicks row `i` of the list `name`.
    fn list_row(&mut self, name: &str, i: usize) {
        let list = self.h.get_by_role_and_label(Role::ListBox, name);
        let rows: Vec<_> = list.query_all_by_role(Role::ListBoxOption).collect();
        rows[i].click();
        drop(rows);
        self.h.run();
        settle(&mut self.h);
    }

    /// Clicks the entry `name` in the columns.
    fn entry(&mut self, name: &str) {
        column_row(&self.h, name).click();
        self.h.run();
        settle(&mut self.h);
    }

    fn type_into(&mut self, field: &str, text: &str) {
        let node = |p: &P, act: &dyn Fn(&egui_kittest::Node)| {
            act(&p.h.get_by_label("Details panel").get_by_label(field));
        };
        node(self, &|n| n.focus());
        self.h.run();
        node(self, &|n| n.type_text(text));
        self.h.run();
        settle(&mut self.h);
    }

    /// Drags the row `from` of the columns to the upper or lower part of `to`.
    fn drag(&mut self, from: &str, to: &str, lower: bool) {
        let from = column_row(&self.h, from).rect().center();
        let to = column_row(&self.h, to).rect();
        let to = Pos2::new(
            to.center().x,
            to.top() + to.height() * if lower { 0.75 } else { 0.25 },
        );
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for event in [
            Event::PointerMoved(from),
            button(from, true),
            Event::PointerMoved(from + vec2(12.0, 0.0)),
            Event::PointerMoved(to),
            button(to, false),
        ] {
            self.h.event(event);
            self.h.step();
            self.h.step();
        }
        settle(&mut self.h);
    }

    fn status(&self) -> String {
        status_text(&self.h)
    }

    /// Whether More > Edit offers Undo and Redo, and what More > File calls Save.
    fn offers(&mut self) -> (bool, bool, String) {
        open_more(&mut self.h, &["Edit"]);
        let is_on = |name: &str| {
            let button = self.h.get_by_label(name);
            !button.accesskit_node().is_disabled()
        };
        let (undo, redo) = (is_on("Undo Ctrl+Z"), is_on("Redo Ctrl+Y"));
        close_menus(&mut self.h);
        open_more(&mut self.h, &["File"]);
        let buttons = self.h.query_all_by_role(Role::Button);
        let names = buttons.filter_map(|n| n.accesskit_node().label());
        let save = names.filter(|n| n.starts_with("Save") && n.ends_with(" Ctrl+S"));
        let save = save.collect::<Vec<_>>().join(", ");
        close_menus(&mut self.h);
        (undo, redo, save)
    }
}

/// The lists of the Rules tab: a rule, a variable or an image in each of two files.
const LISTS: [(&str, &str, &str); 3] = [
    (
        "Rules",
        "modify(find='cut' pos=bottom)\n",
        "modify(find='copy' pos=bottom)\n",
    ),
    ("Variables", "$one = 1\n", "$two = 2\n"),
    ("Images", "@one = \\uE115\n", "@two = \\uE116\n"),
];

fn two_lists(kind: &str, a: &str, b: &str) -> P {
    let shell = "import 'a.nss'\nimport 'b.nss'\n";
    let files = [("shell.nss", shell), ("a.nss", a), ("b.nss", b)];
    let mut p = open(&files, Tab::Rules);
    open_kind(&mut p.h, kind);
    settle(&mut p.h);
    p
}

/// The next row is selected after a delete, also when it is in another file.
#[test]
fn a_delete_is_undone_when_the_next_row_is_in_another_file() {
    for cut in [false, true] {
        for (kind, a, b) in LISTS {
            let mut p = two_lists(kind, a, b);
            p.list_row(kind, 1);
            p.press(CTRL, Key::D);
            let copied = p.text("b.nss");
            assert_ne!(copied, b, "{kind}");
            p.list_row(kind, 0);
            match cut {
                true => {
                    p.h.event(Event::Cut);
                    p.h.run();
                    settle(&mut p.h);
                }
                false => p.press(Modifiers::NONE, Key::Delete),
            }
            assert_eq!(p.text("a.nss"), "", "{kind}");
            let next = p.h.state().selection().unwrap();
            assert!(next.file.ends_with("b.nss"), "{kind}");

            p.undo();
            assert_eq!(p.text("a.nss"), a, "{kind}");
            assert_eq!(p.text("b.nss"), copied, "{kind}");
            assert!(p.status().contains("a.nss"), "{}", p.status());
            p.press(CTRL, Key::Y);
            assert_eq!(p.text("a.nss"), "", "{kind}");
            assert_eq!(p.text("b.nss"), copied, "{kind}");

            p.press(CTRL, Key::S);
            assert_eq!(p.on_disk("a.nss"), "", "{kind}");
            assert_eq!(p.on_disk("b.nss"), b, "{kind}");
            p.h.get_by_label("Save 1 unsaved file");
        }
    }
}

#[test]
fn more_offers_what_there_is_to_undo_and_save() {
    let (kind, a, b) = LISTS[0];
    let mut p = two_lists(kind, a, b);
    p.list_row(kind, 1);
    p.press(CTRL, Key::D);
    assert_eq!(p.offers(), (true, false, "Save b.nss Ctrl+S".into()));
    p.list_row(kind, 0);
    assert_eq!(p.offers(), (false, false, "Save a.nss Ctrl+S".into()));
    p.press(Modifiers::NONE, Key::Delete);
    assert_eq!(p.offers(), (true, false, "Save a.nss Ctrl+S".into()));
    p.undo();
    assert_eq!(p.offers(), (false, true, "Save a.nss Ctrl+S".into()));
    p.press(CTRL, Key::Y);
    open_more(&mut p.h, &["Edit", "Undo"]);
    settle(&mut p.h);
    assert_eq!(p.text("a.nss"), a);
    open_more(&mut p.h, &["File", "Save a.nss"]);
    settle(&mut p.h);
    p.list_row(kind, 1);
    open_more(&mut p.h, &["File", "Save b.nss"]);
    assert_eq!(p.on_disk("b.nss"), p.text("b.nss"));
}

/// Ctrl+S is for the file of the last change. With nothing to save there it says so, and what is
/// left to save.
#[test]
fn save_says_when_what_is_unsaved_is_in_another_file() {
    let (kind, a, b) = LISTS[0];
    let mut p = two_lists(kind, a, b);
    p.press(CTRL, Key::S);
    assert!(
        !p.status().contains("Nothing"),
        "nothing is unsaved anywhere"
    );
    p.list_row(kind, 1);
    p.press(CTRL, Key::D);
    p.list_row(kind, 0);
    p.press(Modifiers::NONE, Key::Delete);
    p.undo();
    p.press(CTRL, Key::S);
    let said = "Nothing to save in a.nss. 1 other file is unsaved: Save all (Ctrl+Shift+S)";
    assert!(p.status().contains(said), "{}", p.status());
    assert_eq!(p.on_disk("b.nss"), b);
    p.press(Modifiers::COMMAND | Modifiers::SHIFT, Key::S);
    assert_eq!(p.on_disk("b.nss"), p.text("b.nss"));
    assert!(!p.status().contains("Nothing"), "{}", p.status());
    // More than one.
    let files = [
        (
            "shell.nss",
            "import 'a.nss'\nimport 'sub/b.nss'\nimport 'sub/c.nss'\n",
        ),
        ("a.nss", a),
        ("sub/b.nss", b),
        ("sub/c.nss", "modify(find='paste' pos=bottom)\n"),
    ];
    let mut p = open(&files, Tab::Rules);
    open_kind(&mut p.h, kind);
    // The copy of b.nss's rule is above that of c.nss.
    for row in [1, 3] {
        p.list_row(kind, row);
        p.press(CTRL, Key::D);
    }
    p.list_row(kind, 0);
    p.press(CTRL, Key::S);
    let said = "Nothing to save in a.nss. 2 other files are unsaved: Save all (Ctrl+Shift+S)";
    assert!(p.status().contains(said), "{}", p.status());
    assert_eq!(p.on_disk("sub/b.nss"), b);
}

/// Undo goes on in the file of the last change until another one is chosen: by its entry, by its
/// tab or by typing in it.
#[test]
fn undo_follows_to_another_file_when_that_is_chosen() {
    let (kind, a, b) = LISTS[0];
    let changed = || {
        let mut p = two_lists(kind, a, b);
        p.list_row(kind, 1);
        p.press(CTRL, Key::D);
        p.list_row(kind, 0);
        p.press(Modifiers::NONE, Key::Delete);
        p
    };
    // A look at another tab is not a choice.
    let mut p = changed();
    open_tab(&mut p.h, Tab::Menu);
    p.undo();
    assert_eq!((p.text("a.nss").as_str(), p.text("b.nss") != b), (a, true));
    assert!(p.status().contains("a.nss"), "{}", p.status());
    // An entry.
    let mut p = changed();
    p.list_row(kind, 1);
    p.undo();
    assert_eq!((p.text("a.nss"), p.text("b.nss")), ("".into(), b.into()));
    // The one that is selected since the delete.
    let mut p = changed();
    p.list_row(kind, 0);
    p.undo();
    assert_eq!((p.text("a.nss"), p.text("b.nss")), ("".into(), b.into()));
    // The caret goes into its text.
    let mut p = changed();
    open_tab(&mut p.h, Tab::Text);
    assert!(p.h.state().active().unwrap().ends_with("b.nss"));
    p.h.get_by_role(Role::MultilineTextInput).focus();
    p.h.run();
    p.press(Modifiers::NONE, Key::ArrowDown);
    p.undo();
    assert_eq!((p.text("a.nss"), p.text("b.nss")), ("".into(), b.into()));
    // A file.
    let mut p = changed();
    open_in_tree(&mut p.h, "b.nss ●");
    p.undo();
    assert_eq!((p.text("a.nss"), p.text("b.nss")), ("".into(), b.into()));
    assert!(!p.status().contains("b.nss"), "it is in sight");
    // Its tab above the text.
    let mut p = changed();
    open_in_tree(&mut p.h, "a.nss ●");
    p.h.get_by_label("Tabs").get_by_label("b.nss ●").click();
    p.h.run();
    p.undo();
    assert_eq!((p.text("a.nss"), p.text("b.nss")), ("".into(), b.into()));
}

/// The last change is in one file, the text that is typed in is another.
#[test]
fn undo_after_typing_is_for_the_text() {
    let files = [
        ("shell.nss", "import 'rules.nss'\nitem(title='one')\n"),
        ("rules.nss", "modify(find='print' tip='p')\n"),
    ];
    let mut p = open(&files, Tab::Text);
    open_in_tree(&mut p.h, "shell.nss");
    open_tab(&mut p.h, Tab::Menu);
    p.entry("Cut, Windows");
    p.click("Hide it");
    let hidden = p.texts();
    assert_ne!(hidden["rules.nss"], files[1].1);
    open_tab(&mut p.h, Tab::Text);
    assert!(p.h.state().active().unwrap().ends_with("shell.nss"));
    type_in_editor(&mut p.h, "x");
    settle(&mut p.h);
    assert_ne!(p.texts(), hidden);
    p.undo();
    assert_eq!(p.texts(), hidden);
    p.press(CTRL, Key::Y);
    assert_eq!(p.text("rules.nss"), hidden["rules.nss"]);
    assert_ne!(p.texts(), hidden);
    p.press(CTRL, Key::S);
    assert_eq!(p.on_disk("shell.nss"), p.text("shell.nss"));
    assert_eq!(p.on_disk("rules.nss"), files[1].1);
}

/// The button is in the form of the entry, what it changes is around it.
#[test]
fn a_submenu_in_another_file_is_undone_from_its_entry() {
    let shell = "menu(title='Tools')\n{\n\timport 'items.nss'\n}\n";
    let items = "item(title='one')\n";
    let files = [("shell.nss", shell), ("items.nss", items)];
    let mut p = open(&files, Tab::Menu);
    p.entry("Tools");
    p.entry("one");
    p.click("Several selected");
    let several = p.text("items.nss");
    assert_ne!(several, items);
    p.click("Show Tools for several too");
    let changed = p.text("shell.nss");
    assert!(changed.contains("mode"), "{changed}");
    let said = p.status();
    p.undo();
    assert_eq!(p.text("shell.nss"), shell);
    assert_eq!(p.text("items.nss"), several);
    assert!(said.contains("shell.nss"), "{said}");
    assert!(p.status().contains("shell.nss"), "{}", p.status());
    p.press(CTRL, Key::Y);
    p.press(CTRL, Key::S);
    assert_eq!(p.on_disk("shell.nss"), changed);
    assert_eq!(p.on_disk("items.nss"), items);
}

/// The rule goes to an import while another text is on screen, and stays there.
#[test]
fn a_windows_entry_changed_from_text_is_undone() {
    let shell = "import 'rules.nss'\nitem(title='one')\n";
    let rules = "modify(find='print' tip='p')\n";
    let files = [("shell.nss", shell), ("rules.nss", rules)];
    let mut p = open(&files, Tab::Menu);
    p.entry("one");
    p.press(CTRL, Key::D);
    // The text has been looked at.
    open_tab(&mut p.h, Tab::Text);
    settle(&mut p.h);
    open_tab(&mut p.h, Tab::Menu);
    let earlier = p.text("shell.nss");
    p.entry("Cut, Windows");
    open_tab(&mut p.h, Tab::Text);
    settle(&mut p.h);
    p.click("Hide it");
    let changed = p.text("rules.nss");
    assert!(changed.contains("vis=hidden"), "{changed}");
    assert!(p.h.state().active().unwrap().ends_with("shell.nss"));
    let said = p.status();
    p.undo();
    assert_eq!(p.text("rules.nss"), rules);
    assert!(said.contains("rules.nss"), "{said}");
    assert_eq!(p.text("shell.nss"), earlier);
    assert!(p.status().contains("rules.nss"), "{}", p.status());
    p.press(CTRL, Key::Y);
    p.press(CTRL, Key::S);
    assert_eq!(p.on_disk("rules.nss"), changed);
    assert_eq!(p.on_disk("shell.nss"), shell);
}

/// Its file was closed in Text, so another one is the open one.
#[test]
fn a_rule_of_a_closed_file_is_undone() {
    for (kind, a, b) in LISTS {
        let field = match kind {
            "Rules" => "find value",
            _ => "name value",
        };
        let mut p = two_lists(kind, a, b);
        p.list_row(kind, 1);
        p.press(CTRL, Key::D);
        let copied = p.text("b.nss");
        p.list_row(kind, 0);
        open_tab(&mut p.h, Tab::Text);
        p.h.get_by_label("Close a.nss").click();
        p.h.run();
        open_tab(&mut p.h, Tab::Rules);
        settle(&mut p.h);
        p.type_into(field, "x");
        let changed = p.text("a.nss");
        assert_ne!(changed, a, "{kind}");
        p.undo();
        assert_eq!(p.text("a.nss"), a, "{kind}");
        assert_eq!(p.text("b.nss"), copied, "{kind}");
        p.press(CTRL, Key::Y);
        p.press(CTRL, Key::S);
        assert_eq!(p.on_disk("a.nss"), changed, "{kind}");
        assert_eq!(p.on_disk("b.nss"), b, "{kind}");
    }
}

/// A move between files is one step in both; Save writes both.
#[test]
fn a_move_between_files_is_undone_redone_and_saved_in_both() {
    let files = [
        ("shell.nss", "item(title='a')\nimport 'b.nss'\n"),
        ("b.nss", "item(title='b')\n"),
    ];
    let mut p = open(&files, Tab::Menu);
    let before = p.texts();
    p.drag("b", "a", false);
    let moved = p.texts();
    assert_eq!(moved["b.nss"], "");
    let said = p.status();
    p.undo();
    assert_eq!(p.texts(), before);
    p.press(CTRL, Key::Y);
    assert_eq!(p.texts(), moved);
    p.press(CTRL, Key::S);
    for (name, text) in &moved {
        assert_eq!(&p.on_disk(name), text);
    }
    assert!(
        said.contains("b.nss") && said.contains("shell.nss"),
        "{said}"
    );
}

/// A new file and its import are saved together: Shell would miss the file else.
#[test]
fn save_writes_a_new_file_and_its_import() {
    let mut p = open(&[("shell.nss", "item(title='a')\n")], Tab::Files);
    new_file(&mut p);
    p.press(CTRL, Key::S);
    assert_eq!(
        p.on_disk("shell.nss"),
        "import 'new.nss'\nitem(title='a')\n"
    );
    assert_eq!(p.on_disk("new.nss"), "");
}

fn new_file(p: &mut P) {
    p.button("Add to the project");
    p.button("New file…");
    p.h.key_press_modifiers(CTRL, Key::A);
    p.h.run();
    p.h.event(Event::Text("new".into()));
    p.h.run();
    p.press(Modifiers::NONE, Key::Enter);
    assert!(p.texts().contains_key("new.nss"));
}

const SHELL: &str = "import 'early.nss'\nimport 'rules.nss'\nimport 'theme.nss'\nimport 'other.nss'\n\
// import 'off.nss'\nitem(title='one' cmd='a.exe')\nitem(title='two')\n\
menu(title='Tools')\n{\n\timport 'items.nss'\n}\n";

/// `loose.nss` is one that nothing imports.
const FILES: [(&str, &str); 9] = [
    ("shell.nss", SHELL),
    (
        "rules.nss",
        "modify(find='print' tip='p')\nmodify(find='edit' tip='e')\n$v = 1\n$w = 2\n\
         @i = \\uE115\n@j = \\uE116\n",
    ),
    (
        "theme.nss",
        "theme\n{\n\tname = 'modern'\n\tfont.size = 12\n\tborder.size = 2\n}\nsettings\n{\n\tshowdelay = 100\n}\n",
    ),
    ("other.nss", "// other\n"),
    ("off.nss", "// off\n"),
    ("loose.nss", "// loose\n"),
    ("early.nss", "theme.border.size = 1\n"),
    (
        "items.nss",
        "item(title='in1' where=sel.count>1)\nitem(title='in2')\nitem(titel='wrong')\n",
    ),
    ("empty.nss", ""),
];

/// A kind of edit: its name, the tab it is made in, what is done before it, and the edit.
type Kind = (&'static str, Tab, fn(&mut P), fn(&mut P));

fn kinds() -> Vec<Kind> {
    fn tools(p: &mut P) {
        p.entry("Tools");
        p.entry("in2");
    }
    fn first(p: &mut P) {
        p.entry("one");
    }
    fn cut(p: &mut P) {
        p.entry("Cut, Windows");
    }
    fn nothing(_: &mut P) {}
    fn rule(p: &mut P) {
        open_kind(&mut p.h, "Rules");
        p.list_row("Rules", 0);
    }
    fn variable(p: &mut P) {
        open_kind(&mut p.h, "Variables");
        p.list_row("Variables", 0);
    }
    fn image(p: &mut P) {
        open_kind(&mut p.h, "Images");
        p.list_row("Images", 0);
    }
    fn duplicate(p: &mut P) {
        p.press(CTRL, Key::D);
    }
    fn delete(p: &mut P) {
        p.press(Modifiers::NONE, Key::Delete);
    }
    vec![
        ("a field", Tab::Menu, first, |p| {
            p.type_into("title value", "x")
        }),
        (
            "a field in an import",
            Tab::Preview,
            tools_in_preview,
            |p| p.type_into("title value", "x"),
        ),
        ("a field cleared", Tab::Menu, first, |p| {
            p.click("Clear Command")
        }),
        ("a place", Tab::Menu, tools, |p| {
            let name = place_button(p, "Desktop");
            p.click(&name);
        }),
        ("only when", Tab::Menu, tools, |p| p.click("Shift held")),
        ("only when, two properties", Tab::Menu, first, |p| {
            p.click("Several selected")
        }),
        (
            "the submenu for several",
            Tab::Menu,
            |p| {
                p.entry("Tools");
                p.entry("in1, only sometimes, not shown here");
            },
            |p| p.click("Show Tools for several too"),
        ),
        ("a property added", Tab::Menu, tools, |p| {
            add_property(&mut p.h, "Tip, Basic", "tip");
        }),
        ("Windows hidden", Tab::Menu, cut, |p| p.click("Hide it")),
        (
            "Windows hidden from Text",
            Tab::Menu,
            |p| {
                open_tab(&mut p.h, Tab::Text);
                open_in_tree(&mut p.h, "shell.nss");
                open_tab(&mut p.h, Tab::Menu);
                p.entry("Cut, Windows");
                open_tab(&mut p.h, Tab::Text);
                settle(&mut p.h);
            },
            |p| p.click("Hide it"),
        ),
        ("Windows renamed", Tab::Menu, cut, |p| {
            p.click("Rename it");
            p.h.event(Event::Text("Snip".into()));
            p.h.run();
            p.press(Modifiers::NONE, Key::Enter);
        }),
        ("Windows moved", Tab::Menu, cut, |p| {
            p.click("Move it");
            p.click("Move");
        }),
        ("Windows dragged", Tab::Menu, nothing, |p| {
            p.drag("Cut, Windows", "Copy, Windows", true)
        }),
        ("an entry added", Tab::Menu, tools, |p| {
            p.button("Add to Tools");
            p.button("Entry");
        }),
        ("an entry added at the end", Tab::Menu, nothing, |p| {
            p.button("Add to Right-click menu");
            p.button("Entry");
        }),
        ("an entry deleted", Tab::Menu, first, delete),
        ("the only shown one deleted", Tab::Menu, tools, delete),
        ("an entry duplicated", Tab::Menu, tools, duplicate),
        ("an entry cut", Tab::Menu, tools, |p| {
            p.h.event(Event::Cut);
            p.h.run();
        }),
        ("an entry pasted", Tab::Menu, tools, |p| {
            p.h.event(Event::Paste("item(title='new')\n$v = 3".into()));
            p.h.run();
        }),
        ("a paste with a Windows entry chosen", Tab::Menu, cut, |p| {
            p.h.event(Event::Paste("item(title='new')".into()));
            p.h.run();
        }),
        ("moved up", Tab::Menu, tools, |p| {
            p.press(Modifiers::ALT, Key::ArrowUp)
        }),
        ("dragged in a file", Tab::Menu, nothing, |p| {
            p.drag("two", "one", false)
        }),
        (
            "dragged to another file",
            Tab::Menu,
            |p| p.entry("Tools"),
            |p| p.drag("in2", "one", false),
        ),
        (
            "dragged into an import",
            Tab::Menu,
            |p| p.entry("Tools"),
            |p| p.drag("one", "in2", true),
        ),
        (
            "an import off",
            Tab::Files,
            |p| show_file(&mut p.h, "rules.nss"),
            |p| {
                p.h.get_by_label("Shell uses this file").click();
                p.h.run();
            },
        ),
        (
            "an import on",
            Tab::Files,
            |p| show_file(&mut p.h, "off.nss"),
            |p| {
                p.h.get_by_label("Shell uses this file").click();
                p.h.run();
            },
        ),
        (
            "a file imported",
            Tab::Files,
            |p| show_file(&mut p.h, "loose.nss"),
            |p| p.button("Import it in shell.nss"),
        ),
        (
            "a key set",
            Tab::Theme,
            |p| show_key(&mut p.h, "font.name"),
            |p| p.type_into("font.name value", "A"),
        ),
        (
            "a key cleared",
            Tab::Theme,
            |p| show_key(&mut p.h, "font.size"),
            |p| p.click("Clear Size"),
        ),
        (
            "a key cleared that another file sets too",
            Tab::Theme,
            |p| show_key(&mut p.h, "border.size"),
            |p| p.click("Clear Size"),
        ),
        (
            "a setting cleared",
            Tab::Settings,
            |p| show_key(&mut p.h, "showdelay"),
            |p| {
                let clear = clear_button(p);
                p.click(&clear);
            },
        ),
        ("a rule's field", Tab::Rules, rule, |p| {
            p.type_into("find value", "x")
        }),
        ("a rule added", Tab::Rules, rule, |p| {
            p.button("Add to Rules");
            p.h.event(Event::Text("send".into()));
            p.h.run();
        }),
        ("a rule duplicated", Tab::Rules, rule, duplicate),
        ("a rule deleted", Tab::Rules, rule, delete),
        ("a variable renamed", Tab::Rules, variable, |p| {
            p.type_into("name value", "x")
        }),
        ("a variable added", Tab::Rules, variable, |p| {
            p.button("Add to Variables")
        }),
        ("a variable deleted", Tab::Rules, variable, delete),
        ("an image renamed", Tab::Rules, image, |p| {
            p.type_into("name value", "x")
        }),
        ("an image added", Tab::Rules, image, |p| {
            p.button("Add to Images")
        }),
        ("an image deleted", Tab::Rules, image, delete),
        (
            "a problem fixed",
            Tab::Text,
            |p| open_in_tree(&mut p.h, "shell.nss"),
            |p| p.button("Change to “title”"),
        ),
    ]
}

fn tools_in_preview(p: &mut P) {
    open_tab(&mut p.h, Tab::Menu);
    p.entry("Tools");
    p.entry("in2");
    open_tab(&mut p.h, Tab::Preview);
}

fn place_button(p: &P, place: &str) -> String {
    let form = p.h.get_by_label("Details panel");
    let all = form.query_all_by_role(Role::Button);
    let mut names = all.filter_map(|n| n.accesskit_node().label());
    names.find(|n| n.starts_with(place)).unwrap()
}

fn clear_button(p: &P) -> String {
    place_button(p, "Clear ")
}

/// What goes wrong when `edit` is undone and redone.
fn one_step_back(tab: Tab, before: fn(&mut P), edit: fn(&mut P)) -> Option<String> {
    let mut p = open(&FILES, tab);
    before(&mut p);
    settle(&mut p.h);
    // Not of what is selected or open.
    let other = p.td.path().join("empty.nss");
    insert_at_start(&mut p.h, &other, "// earlier\n");
    settle(&mut p.h);
    let start = p.texts();
    assert_eq!(start["empty.nss"], "// earlier\n");
    edit(&mut p);
    settle(&mut p.h);
    let edited = p.texts();
    if edited == start {
        return Some(format!("nothing was changed: {}", p.status()));
    }
    assert_eq!(edited["empty.nss"], "// earlier\n");
    p.undo();
    if p.texts() != start {
        return Some(format!("undone: {:#?}", p.texts()));
    }
    p.press(CTRL, Key::Y);
    (p.texts() != edited).then(|| format!("redone: {:#?}", p.texts()))
}

/// Every kind of edit outside the text is taken back by one Ctrl+Z, byte for byte in all files; an
/// earlier edit in another file stays.
#[test]
fn every_edit_outside_the_text_is_one_step_back() {
    let mut failed = Vec::new();
    for (name, tab, before, edit) in kinds() {
        let ran = std::panic::catch_unwind(|| one_step_back(tab, before, edit));
        let why = ran.unwrap_or_else(|_| Some("panicked".into()));
        failed.extend(why.map(|why| format!("{name}: {why}")));
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));

    // A new file has no step of its own; its import does.
    let mut p = open(&FILES, Tab::Files);
    let start = p.text("shell.nss");
    new_file(&mut p);
    assert_ne!(p.text("shell.nss"), start);
    p.undo();
    assert_eq!(p.text("shell.nss"), start);
}

/// A click into the text is a choice, also where the caret is already.
#[test]
fn undo_follows_a_click_into_the_text() {
    let (kind, a, b) = LISTS[0];
    let mut p = two_lists(kind, a, b);
    p.list_row(kind, 1);
    p.press(CTRL, Key::D);
    p.list_row(kind, 0);
    p.press(Modifiers::NONE, Key::Delete);
    open_tab(&mut p.h, Tab::Text);
    assert!(p.h.state().active().unwrap().ends_with("b.nss"));
    let text = p.h.get_by_role(Role::MultilineTextInput).rect();
    let at = text.min + vec2(5.0, 10.0);
    let click = |p: &mut P| {
        p.h.event(Event::PointerMoved(at));
        p.h.step();
        for pressed in [true, false] {
            p.h.event(Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
            p.h.step();
        }
    };
    click(&mut p);
    p.undo();
    assert_eq!((p.text("a.nss"), p.text("b.nss")), ("".into(), b.into()));
}

/// What is typed was before the drag: it is written first, and undone last.
#[test]
fn a_title_being_typed_is_written_before_a_drag() {
    let shell = "item(title='a')\nitem(title='b')\n";
    for (from, to) in [("b", "a"), ("Copy, Windows", "a")] {
        let mut p = open(&[("shell.nss", shell)], Tab::Menu);
        p.entry("Cut, Windows");
        p.click("Rename it");
        p.h.event(Event::Text("Snip".into()));
        p.h.run();
        p.drag(from, to, false);
        let text = p.text("shell.nss");
        assert!(text.contains("title='Snip'"), "{from}: {text}");
        p.undo();
        let before = p.text("shell.nss");
        assert!(before.contains("title='Snip'"), "{from}: {before}");
        assert!(before != text && before.contains(shell), "{from}: {before}");
        p.undo();
        assert_eq!(p.text("shell.nss"), shell, "{from}");
    }
}

/// Outside Text the open file is out of sight: Format is for the file that Save is for.
#[test]
fn format_is_for_the_file_save_is_for() {
    let (kind, a, b) = LISTS[0];
    let (a, b) = (format!("   {a}"), format!("   {b}"));
    let mut p = two_lists(kind, &a, &b);
    open_in_tree(&mut p.h, "a.nss");
    open_tab(&mut p.h, Tab::Rules);
    p.list_row(kind, 1);
    p.press(Modifiers::ALT | Modifiers::SHIFT, Key::F);
    assert_eq!((p.text("a.nss"), p.text("b.nss")), (a, LISTS[0].2.into()));
    p.list_row(kind, 0);
    open_more(&mut p.h, &["Edit", "Format a.nss"]);
    assert_eq!(p.text("a.nss"), LISTS[0].1);
    open_tab(&mut p.h, Tab::Text);
    open_more(&mut p.h, &["Edit", "Format document"]);
}
