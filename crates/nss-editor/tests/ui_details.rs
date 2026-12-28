//! The details of a menu entry: its fields, "Shows on", "Only when" and what can be done with it.

mod common;

use std::path::PathBuf;

use common::*;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{Key, Modifiers, vec2};
use egui_kittest::Node;
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Selection, Tab};
use nss_eval::{FakeSystem, Rgba, builtin_scenarios};
use nss_model::locate::entry_at;
use nss_model::project::Project;
use nss_preview::{MenuNode, PreviewEnv, build_menu_with_budget};
use rowan::TextSize;

struct Details {
    td: tempfile::TempDir,
    h: H,
    /// The file the last selected entry is in.
    path: PathBuf,
}

/// A project of one `shell.nss` in the Menu tab, its entry at `needle` selected.
fn details(text: &str, needle: &str) -> Details {
    details_of(&[("shell.nss", text)], "shell.nss", needle)
}

fn details_of(files: &[(&str, &str)], file: &str, needle: &str) -> Details {
    let td = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let path = td.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let mut h = harness_as_started(App::new(Some(td.path().to_path_buf()), None));
    h.set_size(vec2(1280.0, 1200.0));
    h.run();
    let path = td.path().join(file);
    let mut details = Details { td, h, path };
    details.select(needle);
    details
}

impl Details {
    fn select(&mut self, needle: &str) {
        let at = u32::try_from(self.text().find(needle).unwrap()).unwrap();
        let app = self.h.state_mut();
        let doc = app.workspace_mut().unwrap().doc_mut(&self.path).unwrap();
        let entry = entry_at(&doc.parsed().root, TextSize::new(at)).unwrap();
        let range = entry.syntax().text_range();
        app.select(Selection {
            file: self.path.clone(),
            range,
        });
        self.h.run();
    }

    fn text(&self) -> String {
        let ws = self.h.state().workspace().unwrap();
        ws.doc(&self.path).unwrap().text().to_string()
    }

    fn node<'a>(&'a self, label: &'a str) -> Node<'a> {
        self.h.get_by_label("Details panel").get_by_label(label)
    }

    fn has(&self, label: &str) -> bool {
        let form = self.h.get_by_label("Details panel");
        form.query_by_label(label).is_some()
    }

    fn click(&mut self, label: &str) {
        self.node(label).scroll_to_me();
        self.h.run();
        self.node(label).click();
        self.h.run();
    }

    fn undo(&mut self) {
        self.h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        self.h.run();
    }

    fn type_into(&mut self, label: &str, text: &str) {
        self.node(label).focus();
        self.h.run();
        for c in text.chars() {
            let field = self.h.get_by_label("Details panel").get_by_label(label);
            field.type_text(&c.to_string());
            self.h.run();
        }
    }

    /// Everything the details say, a line each, from the top.
    fn said(&self) -> Vec<String> {
        let form = self.h.get_by_label("Details panel");
        let nodes = form.children_recursive().filter_map(|n| {
            let n = n.accesskit_node();
            let text = (n.role() == Role::Label).then(|| n.value()).flatten()?;
            let at = n.raw_bounds()?;
            Some((at.y0, at.x0, text))
        });
        let mut nodes: Vec<_> = nodes.collect();
        nodes.sort_by(|a, b| a.partial_cmp(b).unwrap());
        nodes.into_iter().map(|(_, _, t)| t).collect()
    }

    fn says(&self, line: &str) -> bool {
        self.said().iter().any(|l| l == line)
    }

    /// The names of the place buttons.
    fn places(&self) -> Vec<String> {
        let form = self.h.get_by_label("Details panel");
        let all = form.query_all_by_role(Role::Button);
        let names = all.filter_map(|n| n.accesskit_node().label());
        let places = ["File", "Folder", "Drive", "Desktop", "Taskbar"];
        names
            .filter(|n| places.iter().any(|p| n.starts_with(&format!("{p}, "))))
            .collect()
    }

    /// The place button of `place`.
    fn place(&self, place: &str) -> Node<'_> {
        let name = self.places().into_iter().find(|n| n.starts_with(place));
        let form = self.h.get_by_label("Details panel");
        let mut all = form.query_all_by_role(Role::Button);
        all.find(|n| n.accesskit_node().label() == name).unwrap()
    }

    fn click_place(&mut self, place: &str) {
        self.place(place).click();
        self.h.run();
    }

    /// Picks the glyph with this code through "Change icon".
    fn pick_glyph(&mut self, code: &str) {
        self.choose_glyph(code);
        assert!(!icon_page(&self.h).is_some());
    }

    fn choose_glyph(&mut self, code: &str) {
        self.click("Change icon");
        for step in ["Glyphs", "glyph code", "Use this icon"] {
            let picker = icon_page(&self.h).unwrap();
            let node = picker.get_by_label(step);
            if step == "glyph code" {
                node.focus();
                self.h.run();
                let picker = icon_page(&self.h).unwrap();
                picker.get_by_label(step).type_text(code);
            } else {
                node.click();
            }
            self.h.run();
        }
    }

    fn is_on(&self, label: &str) -> bool {
        let node = self.node(label);
        node.accesskit_node().toggled() == Some(Toggled::True)
    }

    /// Whether the entry titled `title` is in the menu for these files.
    fn shows_for(&self, title: &str, files: &[&str]) -> bool {
        let td = tempfile::tempdir().unwrap();
        std::fs::write(td.path().join("shell.nss"), self.text()).unwrap();
        let mut scenario = builtin_scenarios().remove(0);
        scenario.paths = files.iter().map(|f| f.to_string()).collect();
        let grey = Rgba {
            r: 100,
            g: 100,
            b: 100,
            a: 255,
        };
        let env = PreviewEnv {
            scenario: &scenario,
            system: &FakeSystem::new(),
            theme_dark: false,
            image_colors: [grey; 3],
        };
        let project = Project::open(td.path()).unwrap();
        let tree = build_menu_with_budget(&project, &env, None);
        fn has(nodes: &[MenuNode], title: &str) -> bool {
            let is = |n: &MenuNode| n.title == title || has(&n.children, title);
            nodes.iter().any(is)
        }
        has(&tree.root, title)
    }
}

const ONE: &str = r"C:\Users\example\a.txt";
const TWO: &str = r"C:\Users\example\b.txt";

// ---- what is there ----

#[test]
fn the_order_is_the_specs() {
    let d = details(
        "item(title='a' cmd='b' args='c' tip='d' where=key.shift() type='file' image=\\uE17C)\n",
        "item",
    );
    let parts = [
        "title value",
        "cmd value",
        "args value",
        "Shows on",
        "Only when value",
        "Shift held",
        "image value",
        "tip value",
        "In the preview",
        "Change icon",
        "Move up",
        "shell.nss",
    ];
    let tops: Vec<f32> = parts.iter().map(|p| d.node(p).rect().min.y).collect();
    let mut sorted = tops.clone();
    sorted.sort_by(f32::total_cmp);
    assert_eq!(tops, sorted, "{parts:?}");
    let left = |l: &str| d.node(l).rect().min.x;
    for (a, b) in [
        ("Change icon", "Add property"),
        ("Move up", "Move down"),
        ("Move down", "Add below"),
        ("Add below", "Delete"),
    ] {
        assert!(left(a) < left(b), "{a}, {b}");
    }
    for gone in ["Details", "Basic", "Conditions", "Command as expression "] {
        assert!(!d.has(gone), "{gone}");
    }
    // Each only once: the rows for `type` and `where` are these two.
    for label in ["Shows on", "Only when"] {
        let said = d.said().iter().filter(|l| *l == label).count();
        assert_eq!(said, 1, "{label}");
    }
}

#[test]
fn the_fields_are_there_when_nothing_is_set() {
    let mut d = details("item(title='a')\n", "item");
    for label in ["title value", "cmd value", "args value", "Only when value"] {
        assert!(d.has(label), "{label}");
    }
    // Going through them writes nothing.
    for label in ["cmd value", "args value", "Only when value", "title value"] {
        d.node(label).focus();
        d.h.run();
    }
    assert_eq!(d.text(), "item(title='a')\n");
    d.type_into("args value", "x y");
    assert_eq!(d.text(), "item(title='a' args='x y')\n");
    d.undo();
    assert_eq!(d.text(), "item(title='a')\n");
}

#[test]
fn a_condition_that_is_typed_and_deleted_again_is_gone() {
    let mut d = details("item(title='a')\n", "item");
    d.type_into("Only when value", "1");
    assert_eq!(d.text(), "item(title='a' where=1)\n");
    d.h.key_press(Key::Backspace);
    d.h.run();
    assert_eq!(d.text(), "item(title='a')\n");
    assert!(!d.said().iter().any(|l| l.contains("not applied")));
}

#[test]
fn clearing_a_field_keeps_it_and_the_focus() {
    let mut d = details("item(title='a' args='b')\n", "item");
    d.click("Clear Arguments");
    assert_eq!(d.text(), "item(title='a')\n");
    assert!(d.node("args value").accesskit_node().is_focused());
}

#[test]
fn a_submenu_has_no_command() {
    let d = details("menu(title='m') { item(title='a') }\n", "menu");
    assert!(d.has("title value") && d.has("Only when value") && d.has("Change icon"));
    for label in ["cmd value", "args value"] {
        assert!(!d.has(label), "{label}");
    }
    assert_eq!(d.places().len(), 5);
}

#[test]
fn a_separator_has_where_it_shows() {
    let d = details("separator(type='file')\n", "separator");
    for label in ["title value", "cmd value", "args value", "Change icon"] {
        assert!(!d.has(label), "{label}");
    }
    assert!(d.has("Only when value"));
    assert_eq!(d.places().len(), 5);
}

#[test]
fn a_command_written_another_way_is_in_its_place() {
    let d = details("item(title='a' cmd-ps='b' args='c')\n", "item");
    assert!(!d.has("cmd value"));
    let y = |l: &str| d.node(l).rect().min.y;
    assert!(y("title value") < y("cmd-ps value") && y("cmd-ps value") < y("args value"));
    assert!(d.says("PowerShell"));

    // Several of them: the first is there, the others are among the rest.
    let d = details("item(title='a' cmd='x' cmd-line='y')\n", "item");
    let y = |l: &str| d.node(l).rect().min.y;
    assert!(y("cmd value") < y("args value") && y("Only when value") < y("cmd-line value"));

    let d = details("item(title='a') { cmd='x' args='y', cmd='z' }\n", "item");
    assert!(!d.has("cmd value"));
    assert!(
        d.says("cmd='x' args='y'") && d.says("cmd='z'"),
        "{:?}",
        d.said()
    );
}

#[test]
fn other_set_properties_follow() {
    let mut d = details("item(title='a' tip='t' pos=top)\n", "item");
    assert!(d.has("tip value") && d.has("pos value"));
    assert!(!d.has("keys value"));
    add_property(&mut d.h, "Keys, Basic", "k");
    assert!(d.has("keys value"));
    // Those with a place of their own are not offered.
    d.click("Add property");
    for (group, name) in [
        ("Conditions", "Only when, Conditions"),
        ("Conditions", "Shows on, Conditions"),
        ("Basic", "Title, Basic"),
    ] {
        d.h.get_by_role_and_label(Role::ListBoxOption, group)
            .click();
        d.h.run();
        assert!(d.h.query_by_label("Properties to add").is_some());
        assert!(d.h.query_by_label(name).is_none(), "{name}");
    }
}

// ---- Shows on ----

#[test]
fn a_place_button_writes_type() {
    let mut d = details("item(title='a' type='file|dir')\nitem(title='b')\n", "item");
    assert_eq!(
        d.places(),
        [
            "File, shows",
            "Folder, shows",
            "Drive, doesn't show",
            "Desktop, doesn't show",
            "Taskbar, doesn't show"
        ]
    );
    d.click_place("Taskbar");
    assert_eq!(
        d.text(),
        "item(title='a' type='file|dir|taskbar')\nitem(title='b')\n"
    );
    assert!(d.places().contains(&"Taskbar, shows".to_string()));
    d.undo();
    d.place("File").focus();
    d.h.run();
    d.h.key_press(Key::Space);
    d.h.run();
    assert!(d.text().starts_with("item(title='a' type='dir')"));
    settle(&mut d.h);
    assert!(d.place("File").accesskit_node().is_focused());
    d.undo();
    assert!(d.text().starts_with("item(title='a' type='file|dir')"));

    // Without a `type`; and the one that says what goes without goes.
    d.select("item(title='b'");
    d.click_place("Taskbar");
    assert!(d.text().contains("item(title='b' type="), "{}", d.text());
    d.click_place("Taskbar");
    assert!(d.text().ends_with("item(title='b')\n"), "{}", d.text());
}

#[test]
fn a_place_keeps_the_quotes() {
    let mut d = details("item(title='a' type=\"file\")\n", "item");
    d.click_place("Folder");
    assert_eq!(d.text(), "item(title='a' type=\"file|dir\")\n");
}

#[test]
fn a_place_that_shows_sometimes_says_why() {
    let d = details("item(title='a' type='file|usb')\n", "item");
    assert!(
        d.places()
            .contains(&"Drive, sometimes: only on USB drives".to_string()),
        "{:?}",
        d.places()
    );
}

#[test]
fn a_place_its_menu_leaves_out_says_which() {
    let mut d = details(
        "menu(title='&Tools' type='file') { item(title='a' type='*') }\n",
        "item",
    );
    let node = d.place("Folder");
    assert!(node.accesskit_node().is_disabled());
    assert_eq!(
        node.accesskit_node().description().as_deref(),
        Some("The submenu 'Tools' doesn't show on folders.")
    );
    node.hover();
    d.h.run();
    let tip = "The submenu 'Tools' doesn't show on folders.";
    assert!(d.h.query_by_label(tip).is_some());
    let before = d.text();
    d.click_place("Folder");
    assert_eq!(d.text(), before);
}

#[test]
fn a_type_that_shell_ignores_can_be_put_right() {
    let mut d = details("item(title='a' type=if(key.shift(), 'file'))\n", "item");
    assert_eq!(d.places().len(), 5);
    for place in ["File", "Folder", "Drive", "Desktop", "Taskbar"] {
        assert!(d.place(place).accesskit_node().is_disabled(), "{place}");
    }
    assert!(
        d.said()
            .iter()
            .any(|l| l.starts_with("Its `type` is an expression, which Shell ignores.")),
    );
    assert!(d.has("type value"));
    d.click("Clear Shows on");
    assert_eq!(d.text(), "item(title='a')\n");
    assert!(!d.place("File").accesskit_node().is_disabled());
}

#[test]
fn the_other_places_are_a_click_away() {
    let mut d = details("item(title='a' type='file')\n", "item");
    assert!(!d.has("recyclebin"));
    d.click("Other places");
    d.click("recyclebin");
    assert_eq!(d.text(), "item(title='a' type='file|recyclebin')\n");
    d.click("Other places");
    assert!(!d.has("recyclebin"));
}

#[test]
fn where_else_it_shows_is_said_when_no_place_is_on() {
    let mut d = details("item(title='a' type='recyclebin|titlebar')\n", "item");
    let line = "Shows only on the recycle bin and title bars.";
    assert!(d.says(line), "{:?}", d.said());
    let group = |d: &Details| {
        let node = d.node("Places");
        node.accesskit_node().description()
    };
    assert_eq!(group(&d).as_deref(), Some(line));
    d.click_place("File");
    assert!(!d.said().iter().any(|l| l.starts_with("Shows only on")));
    assert_eq!(group(&d), None);
}

#[test]
fn the_places_know_the_menus_of_an_import_and_of_a_move() {
    let files = [
        (
            "shell.nss",
            "menu(title='In' type='file') {\n import 'b.nss'\n}\nmenu(title='To' type='dir') {}\n",
        ),
        ("b.nss", "item(title='a')\nitem(title='b' menu='To')\n"),
    ];
    let mut d = details_of(&files, "b.nss", "item(title='a'");
    assert_eq!(d.places()[0], "File, shows");
    assert_eq!(d.places()[1], "Folder, doesn't show");
    // The columns have both; while a build is owed, they still count.
    hold_refresh(&mut d.h);
    d.type_into("title value", "x");
    assert_eq!(d.places()[1], "Folder, doesn't show");
}

// ---- Only when ----

#[test]
fn quick_picks_write_and_clear_where() {
    let mut d = details(
        "menu(title='m') { item(title='a') }\nitem(title='b' mode=\"multiple\" where=Sel.count > 1)\n",
        "item(title='a'",
    );
    d.click("Shift held");
    assert!(d.text().contains("item(title='a' where=key.shift())"));
    assert!(d.is_on("Shift held") && !d.is_on("Has an extension"));
    assert!(d.says("Shows only when Shift is held."));
    // Another one takes its place, in one step.
    d.click("Has an extension");
    assert!(
        d.text()
            .contains("item(title='a' where=sel.file.ext.len>0)")
    );
    d.undo();
    assert!(d.text().contains("item(title='a' where=key.shift())"));
    d.click("Shift held");
    assert!(d.text().contains("{ item(title='a') }"), "{}", d.text());
    d.undo();
    assert!(d.text().contains("where=key.shift()"));

    // However it is written; and the mode it needs goes along.
    d.select("item(title='b'");
    assert!(d.is_on("Several selected"));
    d.click("Several selected");
    assert!(d.text().ends_with("item(title='b')\n"), "{}", d.text());
    d.undo();
    assert!(d.text().contains("mode=\"multiple\" where=Sel.count > 1"));
}

#[test]
fn a_pick_replaces_a_condition_and_says_so() {
    let mut d = details("item(title='a' where=sel.count==3)\n", "item");
    d.node("Shift held").hover();
    d.h.run();
    let tip = d.h.query_by_label_contains("replaces the condition");
    assert!(tip.is_some());
    d.click("Shift held");
    assert_eq!(d.text(), "item(title='a' where=key.shift())\n");
    d.undo();
    assert_eq!(d.text(), "item(title='a' where=sel.count==3)\n");
}

#[test]
fn a_mode_of_ones_own_stays() {
    let mut d = details("item(title='a' mode=multi_unique)\n", "item");
    d.click("Several selected");
    assert_eq!(
        d.text(),
        "item(title='a' mode=multi_unique where=sel.count>1)\n"
    );
    d.click("Several selected");
    assert_eq!(d.text(), "item(title='a' mode=multi_unique)\n");
}

#[test]
fn several_selected_shows_the_entry_for_two_files() {
    for (from, has_mode) in [
        ("item(title='a')\n", ""),
        ("item(title='a' mode=\"single\")\n", "mode=\"multiple\""),
        ("item(title='a' mode=single where=1)\n", "mode=multiple"),
        ("menu(title='m' mode='multiple') { item(title='a') }\n", ""),
    ] {
        let mut d = details(from, "item");
        d.click("Several selected");
        let text = d.text();
        assert!(d.is_on("Several selected"), "{text}");
        assert!(text.contains("where=sel.count>1") && text.contains(has_mode));
        assert!(d.shows_for("a", &[ONE, TWO]), "{text}");
        assert!(!d.shows_for("a", &[ONE]), "{text}");
        d.undo();
        assert_eq!(d.text(), from, "one step");
    }
}

#[test]
fn a_submenu_for_one_thing_offers_to_show_for_several() {
    let mut d = details("menu(title='&Tools') { item(title='a') }\n", "item");
    assert!(!d.has("Show Tools for several too"));
    d.click("Several selected");
    let text = "menu(title='&Tools') { item(title='a' where=sel.count>1) }\n";
    assert_eq!(d.text(), text, "nothing else is changed unasked");
    settle(&mut d.h);
    assert!(!d.shows_for("a", &[ONE, TWO]));
    let lost = d.node("Show Tools for several too");
    let lost = lost.accesskit_node().description().unwrap();
    assert!(
        lost.contains("nothing selected") && lost.contains("title bar"),
        "{lost}"
    );
    d.click("Show Tools for several too");
    assert!(d.shows_for("a", &[ONE, TWO]), "{}", d.text());
    settle(&mut d.h);
    assert!(!d.has("Show Tools for several too"));
    d.undo();
    assert_eq!(d.text(), text);
}

#[test]
fn the_sentence_says_what_the_situation_gives() {
    let mut d = details(
        "menu(title='&Tools' where=key.shift() find='.txt') {\n\titem(title='a' where=sel.count>1)\n}\n\
         item(title='b' where=sel.count==1)\nitem(title='c' mode=multiple)\nitem(title='d' vis=hidden)\n\
         item(title='e' find='.x')\n",
        "item(title='a'",
    );
    assert!(d.says("Shows only when more than one is selected."));
    assert!(d.says("Not true for the current right-click."));
    assert!(d.says("The submenu 'Tools' shows only when Shift is held."));
    assert!(d.says("The 'Find' of the submenu 'Tools' decides, too."));

    d.select("item(title='b'");
    assert!(d.says("Shows only when `sel.count==1` is true."));
    assert!(d.says("True for the current right-click."));
    d.select("item(title='c'");
    assert!(d.says("Always, where it shows."), "{:?}", d.said());
    d.select("item(title='d'");
    assert!(
        d.says("Its Visibility hides it everywhere."),
        "{:?}",
        d.said()
    );
    d.select("item(title='e'");
    assert!(d.says("Its 'Find' decides."), "{:?}", d.said());
}

#[test]
fn an_entry_for_one_thing_says_so() {
    let mine = "Not shown when more than one is selected.";
    let menus = "The submenu 'Tools' isn't shown when more than one is selected.";
    let always = "Always, where it shows.";
    let inside = |menu: &str, item: &str| {
        format!("menu(title='&Tools' {menu}) {{ item(title='a' {item}) }}\n")
    };
    for (text, expected) in [
        ("item(title='a')\n".to_string(), &[mine][..]),
        ("item(title='a' mode=single)\n".into(), &[mine]),
        ("item(title='a' mode=multiple)\n".into(), &[always]),
        (
            "item(title='a' where=key.shift())\n".into(),
            &["Shows only when Shift is held.", mine],
        ),
        (inside("", ""), &[menus]),
        (inside("mode=multiple", ""), &[always]),
        (inside("mode=multiple", "mode=single"), &[mine]),
        (inside("", "mode=single"), &[mine, menus]),
        (
            inside("mode=multiple where=key.shift()", ""),
            &["The submenu 'Tools' shows only when Shift is held."],
        ),
    ] {
        let d = details(&text, "item");
        let said = d.said();
        let about = |l: &&String| {
            l.starts_with("Always")
                || l.starts_with("Shows only")
                || l.contains("hown when")
                || l.starts_with("The submenu")
        };
        let said: Vec<&String> = said.iter().filter(about).collect();
        assert_eq!(said, expected, "{text}");
    }
}

#[test]
fn many_conditions_are_joined_like_a_sentence() {
    let d = details(
        "item(title='a' find='.x' mode=none vis=key.shift())\n",
        "item",
    );
    assert!(
        d.says("Its 'Find', 'Selection mode' and 'Visibility' decide."),
        "{:?}",
        d.said()
    );
}

#[test]
fn a_change_of_the_sentence_keeps_the_focus() {
    let mut d = details("item(title='a')\n", "item");
    d.type_into("Only when value", "key.shift()");
    assert_eq!(d.text(), "item(title='a' where=key.shift())\n");
    assert!(d.says("Shows only when Shift is held."));
    assert!(d.node("Only when value").accesskit_node().is_focused());
    settle(&mut d.h);
    assert!(d.node("Only when value").accesskit_node().is_focused());
    d.undo();
    assert_eq!(d.text(), "item(title='a')\n", "typing is one step");

    d.node("Shift held").focus();
    d.h.run();
    d.h.key_press(Key::Space);
    d.h.run();
    settle(&mut d.h);
    assert!(d.is_on("Shift held"));
    assert!(d.node("Shift held").accesskit_node().is_focused());
}

#[test]
fn in_the_preview_says_what_it_says_now() {
    let d = details(
        "item(title='a' where=sel.count>1)\nitem(title='b')\n",
        "item",
    );
    assert!(d.says("In the preview"));
    let hidden = d.said().into_iter().find(|l| l.starts_with("Hidden: "));
    assert!(
        hidden.is_some_and(|l| l.contains("Only when")),
        "{:?}",
        d.said()
    );
    let d = details("item(title='b')\n", "item");
    assert!(d.says("Shown"));
}

// ---- a file with errors ----

#[test]
fn a_file_with_errors_is_not_written_to() {
    let broken = "item(title='a')\nitem(title='b')\nitem(title=\n";
    let note = "shell.nss has errors";
    type Act = fn(&mut Details);
    let actions: [(&str, Act); 8] = [
        ("Shift held", |d| d.click("Shift held")),
        ("Several selected", |d| d.click("Several selected")),
        ("Taskbar", |d| d.click_place("Taskbar")),
        ("args value", |d| d.type_into("args value", "x")),
        ("Change icon", |d| d.choose_glyph("E115")),
        ("Move up", |d| d.click("Move up")),
        ("Delete", |d| d.click("Delete")),
        ("Add below", |d| {
            d.click("Add below");
            d.h.get_by_role_and_label(Role::Button, "Separator").click();
            d.h.run();
        }),
    ];
    for (name, act) in actions {
        let mut d = details("item(title='a')\nitem(title='b')\n", "item(title='b'");
        let path = d.path.clone();
        change_on_disk(&mut d.h, &path, broken);
        settle(&mut d.h);
        d.select("item(title='b'");
        let told = |d: &Details| {
            let root = d.h.root();
            let says = |n: Node| n.accesskit_node().value().is_some_and(|l| l.contains(note));
            status_text(&d.h).contains(note) || root.children_recursive().any(says)
        };
        assert!(!told(&d), "{name}");
        act(&mut d);
        assert_eq!(d.text(), broken, "{name}");
        assert!(told(&d), "{name}: {}", status_text(&d.h));
    }
}

/// There is no last good version of it: what is shown is its text as it is.
#[test]
fn a_file_that_had_errors_when_opened_can_be_changed() {
    let broken = "item(title='a')\nitem(title='b')\nitem(title='c')\nitem(title=\n";
    let mut d = details(broken, "item(title='b'");
    d.type_into("args value", "x");
    let edited = broken.replace("title='b'", "title='b' args='x'");
    assert_eq!(d.text(), edited);
    settle(&mut d.h);
    d.click("Shift held");
    let edited = edited.replace("args='x'", "args='x' where=key.shift()");
    assert_eq!(d.text(), edited);
    settle(&mut d.h);
    d.click("Move up");
    let b = "item(title='b' args='x' where=key.shift())\n";
    let moved = format!("{b}item(title='a')\nitem(title='c')\nitem(title=\n");
    assert_eq!(d.text(), moved);
    settle(&mut d.h);
    d.click("Delete");
    assert_eq!(d.text(), broken.replace("item(title='b')\n", ""));
}

// ---- what can be done with it ----

#[test]
fn the_icon_can_be_changed() {
    let mut d = details("item(title='a')\n", "item");
    d.click("Change icon");
    assert!(icon_page(&d.h).is_some());
    icon_page(&d.h).unwrap().get_by_label("Cancel").click();
    d.h.run();
    assert_eq!(d.text(), "item(title='a')\n");
    assert!(!d.has("image value"), "no row before one is picked");
    d.pick_glyph("E115");
    assert_eq!(d.text(), "item(title='a' image=\\uE115)\n");
    assert!(d.has("image value"));
    d.undo();
    assert_eq!(d.text(), "item(title='a')\n", "one step");
}

#[test]
fn the_buttons_move_add_and_delete() {
    let mut d = details(
        "item(title='a')\nitem(title='b')\nitem(title='c')\n",
        "item(title='b'",
    );
    d.click("Move up");
    settle(&mut d.h);
    assert_eq!(
        d.text(),
        "item(title='b')\nitem(title='a')\nitem(title='c')\n"
    );
    // It can't go on up: the focus stays near.
    assert!(d.node("Move up").accesskit_node().is_disabled());
    d.node("Move down").focus();
    d.h.run();
    d.h.key_press(Key::Enter);
    d.h.run();
    settle(&mut d.h);
    d.h.key_press(Key::Enter);
    d.h.run();
    settle(&mut d.h);
    assert_eq!(
        d.text(),
        "item(title='a')\nitem(title='c')\nitem(title='b')\n"
    );
    assert!(d.node("Move down").accesskit_node().is_disabled());
    assert!(d.node("Move up").accesskit_node().is_focused());

    d.select("item(title='a'");
    d.click("Add below");
    d.h.get_by_role_and_label(Role::Button, "Separator").click();
    d.h.run();
    settle(&mut d.h);
    let text = d.text();
    let (a, c) = (text.find("'a'").unwrap(), text.find("'c'").unwrap());
    assert!(text[a..c].contains("separator"), "{text}");

    d.select("item(title='c'");
    d.click("Delete");
    assert!(!d.text().contains("'c'"));
    // The keyboard goes on in the column.
    settle(&mut d.h);
    let focused = d.h.ctx.memory(|m| m.focused());
    assert!(focused.is_some());
    assert!(!d.node("Delete").accesskit_node().is_focused());
}

#[test]
fn the_source_link_opens_the_text_there() {
    let files = [
        ("shell.nss", "import 'imports/x.nss'\n"),
        ("imports/x.nss", "item(title='a')\nitem(title='b')\n"),
    ];
    let mut d = details_of(&files, "imports/x.nss", "item(title='b'");
    d.click("imports/x.nss");
    let app = d.h.state();
    assert_eq!(app.tab(), Tab::Text);
    assert_eq!(app.active(), Some(d.path.as_path()));
    assert_eq!(app.cursor_byte(), Some("item(title='a')\n".len()));
    assert!(d.td.path().exists());
}

#[test]
fn nothing_is_cut_off_in_a_narrow_panel() {
    let mut d = details(
        "menu(title='A rather long name of a submenu') { item(title='a' where=sel.count>1 tip='x') }\n",
        "item",
    );
    for size in [vec2(640.0, 400.0), vec2(320.0, 800.0)] {
        d.h.set_size(size);
        d.h.run();
        if d.h.query_by_label("Details panel").is_none() {
            d.h.get_by_role_and_label(Role::ListBoxOption, "a, only sometimes, not shown here")
                .focus();
            d.h.run();
            d.h.key_press(Key::Enter);
            d.h.run();
        }
        let form = d.h.get_by_label("Details panel");
        for n in form.children_recursive() {
            let Some(r) = n.accesskit_node().raw_bounds() else {
                continue;
            };
            let name = n.accesskit_node().label();
            assert!(
                r.x1 <= f64::from(size.x) + 0.5 && r.x0 >= 0.0,
                "{size}: {name:?} {r:?}"
            );
        }
    }
}

/// Esc in the details of an entry that has no row goes to the column all the same.
#[test]
fn escape_goes_to_the_column_when_there_is_no_row() {
    let mut d = details("item(title='a')\nmodify(find='x' title='y')\n", "item");
    d.h.set_size(vec2(640.0, 600.0));
    d.h.run();
    d.h.get_by_role_and_label(Role::ListBoxOption, "a").focus();
    d.h.run();
    d.h.key_press(Key::Enter);
    d.h.run();
    // Another program takes the entry away.
    let path = d.path.clone();
    change_on_disk(&mut d.h, &path, "item(title='z')\n");
    settle(&mut d.h);
    if d.h.query_by_label("Columns").is_none() {
        d.h.key_press(Key::Escape);
        d.h.run();
    }
    assert!(d.h.query_by_label("Columns").is_some());
    let focused = d.h.ctx.memory(|m| m.focused());
    assert!(focused.is_some(), "a row has the keyboard focus");
}
