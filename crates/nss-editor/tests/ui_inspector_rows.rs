//! The rows of the forms: an unset field that shows is one line with "Set" (in the details of a menu
//! entry, an empty editor; see `ui_details`); a set one has its
//! editor, "ƒx" and "×". Where the focus goes, what is written and when, and that rows fit a narrow panel.

mod common;

use std::path::PathBuf;

use common::*;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{Key, Modifiers, pos2, vec2};
use egui_kittest::Node;
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::Selection;
use nss_model::locate::entry_at;
use rowan::TextSize;

struct Form {
    _td: tempfile::TempDir,
    path: PathBuf,
    h: H,
}

/// A project of one `shell.nss`, its entry at `needle` selected.
fn item(text: &str, needle: &str) -> Form {
    let (td, h) = project(&[("shell.nss", text.as_bytes())]);
    let path = td.path().join("shell.nss");
    let mut form = Form { _td: td, path, h };
    form.select(needle);
    form
}

/// The same with the form of `section` shown.
fn keys(text: &str, section: &'static str) -> Form {
    let (td, mut h) = project(&[("shell.nss", text.as_bytes())]);
    open_section(&mut h, section);
    h.run();
    let path = td.path().join("shell.nss");
    Form { _td: td, path, h }
}

impl Form {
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

    /// Clicks `label` in the row of `key`: several keys share a label ("Opacity").
    fn click_in(&mut self, key: &str, label: &str) {
        self.node(key).get_by_label(label).scroll_to_me();
        self.h.run();
        self.node(key).get_by_label(label).click();
        self.h.run();
    }

    /// Ctrl+Z; whether that changed the text.
    fn undo(&mut self) -> bool {
        let before = self.text();
        self.h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        self.h.run();
        self.text() != before
    }

    fn can_undo(&self) -> bool {
        let ws = self.h.state().workspace().unwrap();
        ws.doc(&self.path).unwrap().can_undo()
    }

    fn node<'a>(&'a self, label: &'a str) -> Node<'a> {
        self.h.get_by_label("Details panel").get_by_label(label)
    }

    fn has(&self, label: &str) -> bool {
        let inspector = self.h.get_by_label("Details panel");
        inspector.query_by_label(label).is_some()
    }

    fn click(&mut self, label: &str) {
        self.node(label).scroll_to_me();
        self.h.run();
        self.node(label).click();
        self.h.run();
    }

    /// Adds a property ("Tip, Basic") with `value` typed, or as it starts.
    fn add(&mut self, name: &str, value: &str) {
        add_property(&mut self.h, name, value);
    }

    /// Focuses `label` and presses Enter.
    fn press(&mut self, label: &str) {
        self.node(label).focus();
        self.h.run();
        self.h.key_press(Key::Enter);
        self.h.run();
    }

    /// Types into whatever has the focus, a character at a time.
    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.h.event(eframe::egui::Event::Text(c.to_string()));
            self.h.run();
        }
    }

    fn focused(&self) -> String {
        let nodes = self.h.root().children_recursive();
        nodes
            .filter_map(|n| {
                let n = n.accesskit_node();
                n.is_focused().then(|| n.label().unwrap_or_default())
            })
            .last()
            .unwrap_or_default()
    }
}

const ITEM: &str = "// ä\r\nitem(title='x' cmd='y')\r\n";
const FINDS: &str = "Finds entries named";
const RULE: &str = "// ä\r\nmodify(title='x' find='y')\r\n";
/// Without a `find`, whose field shows all the same.
const UNFOUND: &str = "// ä\r\nmodify(title='y')\r\n";

#[test]
fn an_unset_field_writes_what_is_typed() {
    let mut f = item(UNFOUND, "modify");
    assert!(!f.has(&format!("Clear {FINDS}")));
    f.node("find value").focus();
    f.h.run();
    assert_eq!(f.text(), UNFOUND);
    assert!(!f.can_undo());
    f.type_text("Hé");
    let typed = UNFOUND.replace("title='y'", "title='y' find='Hé'");
    assert_eq!(f.text(), typed);
    assert_eq!(f.focused(), "find value");
    // One undo step.
    assert!(f.undo());
    assert_eq!(f.text(), UNFOUND);
    assert!(!f.can_undo());
}

#[test]
fn typing_into_an_unset_field_and_emptying_it() {
    let mut f = item(UNFOUND, "modify");
    f.node("find value").focus();
    f.h.run();
    f.type_text("a");
    f.h.key_press(Key::Backspace);
    f.h.run();
    // It is a rule for no entries, and the field goes on.
    assert_eq!(f.text(), UNFOUND.replace("title='y'", "title='y' find=''"));
    assert_eq!(f.focused(), "find value");
    f.type_text("b");
    assert_eq!(f.text(), UNFOUND.replace("title='y'", "title='y' find='b'"));
    assert!(f.undo());
    assert_eq!(f.text(), UNFOUND);
    assert!(!f.can_undo());
}

#[test]
fn clear_is_one_undo_step_and_moves_the_focus_to_add_property() {
    let mut f = item(RULE, "modify");
    let without = RULE.replace("title='x' ", "");
    f.press("Clear Title");
    assert_eq!(f.text(), without);
    assert_eq!(f.focused(), "Add property");
    settle(&mut f.h);
    assert_eq!(f.focused(), "Add property");
    assert!(f.undo());
    assert_eq!(f.text(), RULE);
    assert!(!f.can_undo());
    // With the mouse too.
    f.h.run();
    f.click("Clear Title");
    assert_eq!(f.text(), without);
    assert_eq!(f.focused(), "Add property");
}

#[test]
fn the_other_widgets_start_with_a_value_and_the_focus() {
    let text = "item(title='x' cmd='y' type='file' pos=1 id=1)\n";
    for (field, name, written) in [
        ("sep", "Separator, Placement", " sep=none"),
        ("col", "Column, Placement", " col=0"),
        ("expanded", "Expanded, Placement", " expanded=true"),
        ("checked", "Checked, State", " checked=0"),
        ("admin", "Run as admin, Command", " admin=true"),
    ] {
        let menu = text.replace("item(", "menu(");
        let mut f = match field {
            "expanded" => item(&menu, "menu("),
            _ => item(text, "item("),
        };
        let before = f.text();
        f.add(name, "");
        assert_eq!(
            f.text(),
            before.replace(" id=1", &format!(" id=1{written}"))
        );
        assert_eq!(f.focused(), format!("{field} value"));
        assert!(f.undo());
        assert_eq!(f.text(), before);
    }
}

#[test]
fn a_number_is_typed_over_right_after_set() {
    let mut f = item("menu(title='x' pos=1)\n", "menu(");
    f.add("Column, Placement", "");
    f.type_text("12");
    assert_eq!(f.text(), "menu(title='x' pos=1 col=12)\n");
}

#[test]
fn a_type_list_starts_with_the_focus_on_a_type() {
    let mut f = item("modify(title='x' mode=single)\n", "modify(");
    f.add("Applies on, Conditions", "");
    assert_eq!(f.text(), "modify(title='x' mode=single type='file')\n");
    let focused = f.h.ctx.memory(|m| m.focused());
    assert!(focused.is_some());
    assert_ne!(f.focused(), "Add property");
}

#[test]
fn expression_only_fields_open_as_an_expression() {
    let mut f = item("modify(title='x' mode=single)\n", "modify(");
    f.add("Only when, Conditions", "sel.count>1");
    assert_eq!(f.focused(), "where value");
    assert_eq!(
        f.text(),
        "modify(title='x' mode=single where=sel.count>1)\n"
    );
    // It can't be anything else.
    assert!(!f.has("Only when as expression"));
}

#[test]
fn expression_and_back_keeps_the_text() {
    let mut f = item(ITEM, "item");
    f.press("Title as expression");
    assert_eq!(f.node("title value").value().as_deref(), Some("'x'"));
    // The toggle keeps the focus, so it can be pressed again.
    assert_eq!(f.focused(), "Title as expression");
    f.h.key_press(Key::Enter);
    f.h.run();
    assert_eq!(f.node("title value").value().as_deref(), Some("x"));
    assert_eq!(f.text(), ITEM);
    assert!(!f.can_undo());
    // From a small editor on the label's line to one below it, too.
    let text = "item(title='x' admin=true cmd='y')\n";
    let mut f = item(text, "item");
    f.press("Run as admin as expression");
    assert_eq!(f.focused(), "Run as admin as expression");
    assert_eq!(f.node("admin value").value().as_deref(), Some("true"));
    f.press("Run as admin as expression");
    assert_eq!(
        f.node("admin value").accesskit_node().toggled(),
        Some(Toggled::True)
    );
    assert_eq!(f.text(), text);
}

#[test]
fn the_ways_menu_reaches_the_word_and_the_expression() {
    let text = "item(title='x' admin=true)\n";
    let mut f = item(text, "item");
    let ways = "Other ways to write Run as admin";
    f.press(ways);
    assert_eq!(f.focused(), "Value");
    // Esc gives the focus back.
    f.h.key_press(Key::Escape);
    f.h.run();
    assert_eq!(f.focused(), ways);
    assert_eq!(f.text(), text);
    // The word, by keyboard.
    f.h.key_press(Key::Enter);
    f.h.run();
    f.h.key_press(Key::Tab);
    f.h.run();
    assert_eq!(f.focused(), "The word admin");
    f.h.key_press(Key::Enter);
    f.h.run();
    assert_eq!(f.text(), "item(title='x' admin)\n");
    assert_eq!(f.focused(), "admin value");
    // From the word to a value.
    f.h.key_press(Key::Enter);
    f.h.run();
    f.h.get_by_label("Value").click();
    f.h.run();
    assert_eq!(f.text(), text);
    assert!(f.undo());
    assert_eq!(f.text(), "item(title='x' admin)\n");
    // An expression writes nothing until it is typed, and has no value to go back to.
    let mut f = item("item(title='x' admin=$a)\n", "item");
    f.click(ways);
    assert!(f.h.query_by_label("Value").is_none());
    f.h.get_by_label("The word admin").click();
    f.h.run();
    assert_eq!(f.text(), "item(title='x' admin)\n");
    // An unset field that shows has the menu too.
    let mut f = item("item(title='x')\n", "item");
    f.click("Other ways to write Command");
    f.h.get_by_label("Expression (ƒx)").click();
    f.h.run();
    assert_eq!(f.focused(), "cmd value");
    assert_eq!(f.text(), "item(title='x')\n");
    f.type_text("$a");
    assert_eq!(f.text(), "item(title='x' cmd=$a)\n");
    let mut f = item("modify(title='x' image=\\uE115)\n", "modify");
    f.click("Other ways to write Image");
    f.h.get_by_label("The word image").click();
    f.h.run();
    assert_eq!(f.text(), "modify(title='x' image)\n");
}

#[test]
fn an_empty_editor_follows_its_entry_and_leaves_with_it() {
    let text = "modify(title='a')\nmodify(title='b')\n";
    let mut f = item(text, "modify(title='b'");
    let fx = format!("{FINDS} as expression");
    let is_on = |f: &Form| f.node(&fx).accesskit_node().toggled() == Some(Toggled::True);
    assert!(!is_on(&f));
    f.click(&fx);
    let path = f.path.clone();
    change_on_disk(&mut f.h, &path, &format!("// new\n{text}"));
    settle(&mut f.h);
    assert!(is_on(&f));
    f.select("modify(title='a'");
    assert!(!is_on(&f));
}

#[test]
fn theme_keys_use_the_same_rows() {
    let text = "theme{\n\tbackground.color = #112233\n\tborder.enabled = true\n}\n";
    let mut f = keys(text, "theme");
    settle(&mut f.h);
    show_key(&mut f.h, "background.color");
    let color = f.node("background.color");
    assert!(color.query_by_label("Clear Color").is_some());
    assert!(color.query_by_label("shell.nss:2").is_some());
    // `default`, from the menu.
    f.add("Opacity, Background", "");
    f.click_in("background.opacity", "Other ways to write Opacity");
    f.h.get_by_label("The word default").click();
    f.h.run();
    let with = text.replace("}\n", "\tbackground.opacity = default\n}\n");
    assert_eq!(f.text(), with);
    assert_eq!(f.focused(), "background.opacity value");
    settle(&mut f.h);
    assert!(f.has("shell.nss:4"));
    // Cleared: the focus waits for the preview to know.
    f.press("Clear Opacity");
    assert_eq!(f.text(), text);
    settle(&mut f.h);
    assert_eq!(f.focused(), "background.opacity value");
    // A group counts its keys.
    let group = list_row(&f.h, "Background").accesskit_node();
    assert_eq!(group.data().description(), Some("1 set"));
}

#[test]
fn clearing_a_key_shows_the_one_it_overrode() {
    let text = "theme.font.size = 10\ntheme.font.size = 12\n";
    let mut f = keys(text, "theme");
    settle(&mut f.h);
    show_key(&mut f.h, "font.size");
    f.click_in("font.size", "Clear Size");
    assert_eq!(f.text(), "theme.font.size = 10\n");
    settle(&mut f.h);
    assert!(f.has("Clear Size") && f.has("shell.nss:1"));
    assert!(f.focused().starts_with("font.size value"));
}

#[test]
fn settings_text_keys_wait_for_what_is_typed() {
    let text = "settings{\n\texclude.where = 1\n}\n";
    let mut f = keys(text, "settings");
    // Undo acts on the active file.
    let path = f.path.clone();
    f.h.state_mut().open_file(&path);
    settle(&mut f.h);
    f.add("Windows, Exclude", "ab");
    assert_eq!(f.focused(), "exclude.window value");
    let with = |value: &str| text.replace("}\n", &format!("\texclude.window = '{value}'\n}}\n"));
    assert_eq!(f.text(), with("ab"));
    settle(&mut f.h);
    f.type_text("c");
    assert_eq!(f.text(), with("abc"));
    // What was typed after it was added, and adding it.
    assert!(f.undo());
    assert_eq!(f.text(), with("ab"));
    assert!(f.undo());
    assert_eq!(f.text(), text);
}

#[test]
fn undo_leaves_a_working_row() {
    let mut f = item(UNFOUND, "modify");
    f.node("find value").focus();
    f.h.run();
    f.type_text("a");
    f.h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    f.h.run();
    assert_eq!(f.text(), UNFOUND);
    f.type_text("b");
    assert_eq!(f.text(), UNFOUND.replace("title='y'", "title='y' find='b'"));
}

/// Every control of every row lies inside the narrowest panel, clear of its neighbours.
#[test]
fn rows_fit_the_narrowest_panel() {
    let text = "menu(title='x' pos=auto sep=before col=1234 expanded mode=multi_unique \
                vis=disable checked=1 image)\ntheme{ background.color=#112233 \
                item.back.select.disabled=#112233 item.back=default item.view=compact \
                view=view.compact background.opacity=50 border.enabled=true border.size=default \
                font.size=12 font.name='x' layout.rtl=false shadow.offset=3 image.gap=2 }\n";
    let mut f = item(text, "menu(");
    f.h.set_size(vec2(900.0, 1600.0));
    f.h.run();
    let left = |h: &H| {
        let heading = h.query_by_label("Details");
        let first = heading.unwrap_or_else(|| h.get_by_label("title value"));
        first.rect().min.x
    };
    // Drags the form's edge (the frame's margin left of what it shows) as far as it goes.
    let narrow = |h: &mut H| {
        let edge = pos2(left(h) - 16.0, 700.0);
        h.hover_at(edge);
        h.step();
        h.drag_at(edge);
        h.step();
        let to = pos2(880.0, 700.0);
        h.hover_at(to);
        h.step();
        h.drop_at(to);
        h.step();
        h.run();
    };
    let check = |f: &Form, at_least: usize| {
        let left = left(&f.h);
        let right = f.h.ctx.content_rect().max.x;
        assert!(right - left < 260.0, "{left}");
        let mut controls = Vec::new();
        for n in f.h.get_by_label("Details panel").children_recursive() {
            let a = n.accesskit_node();
            let name = a.label().unwrap_or_default();
            let ours = name.ends_with(" value")
                || name.ends_with(" as expression")
                || name.starts_with("Other ways ")
                || name.starts_with("Clear ")
                || name.starts_with("Set ");
            if ours {
                let rect = n.rect();
                // The square that a box to tick is in the middle of sticks out into the margin.
                let is_box = a.role() == Role::CheckBox;
                let margin = if is_box { 16.0 } else { 0.0 };
                assert!(
                    rect.min.x >= left - margin && rect.max.x <= right,
                    "{name}: {rect:?} {left} {right}"
                );
                controls.push((name, rect));
            }
        }
        assert!(controls.len() > at_least, "{}", controls.len());
        for (i, (a, ra)) in controls.iter().enumerate() {
            for (b, rb) in &controls[i + 1..] {
                let both = ra.intersect(*rb);
                assert!(
                    both.width() <= 0.5 || both.height() <= 0.5,
                    "{a} {ra:?} over {b} {rb:?}"
                );
            }
        }
    };
    narrow(&mut f.h);
    check(&f, 20);
    // The section in the text has all it sets, below each other.
    f.select("theme{");
    settle(&mut f.h);
    narrow(&mut f.h);
    check(&f, 20);
}

/// The small buttons at the end of a row can be hit: 24 points each way, at the least.
#[test]
fn the_buttons_of_a_row_are_big_enough() {
    let mut f = item("item(title='x' tip='y' cmd='a' vis=disable)\n", "item");
    let mut seen = 0;
    let check = |h: &H, seen: &mut usize| {
        for n in h.get_by_label("Details panel").children_recursive() {
            let name = n.accesskit_node().label().unwrap_or_default();
            let end = ["Clear ", "Other ways to write ", "Set "];
            if n.accesskit_node().role() == Role::Button && end.iter().any(|e| name.starts_with(e))
            {
                let size = n.rect().size();
                assert!(size.x >= 24.0 && size.y >= 24.0, "{name}: {size:?}");
                *seen += 1;
            }
        }
    };
    check(&f.h, &mut seen);
    assert!(seen >= 4, "{seen}");
    f.h.set_size(vec2(640.0, 400.0));
    f.h.run();
    let form = f.h.query_by_label("Details panel").is_some();
    if form {
        check(&f.h, &mut seen);
    }
}

#[test]
fn a_value_is_shown_only_when_the_editor_does_not_say_it() {
    let shown = |text: &str, value: &str| {
        let mut f = item(text, "item");
        settle(&mut f.h);
        let row = f.h.get_by_label("Details panel").get_by_label("title");
        row.query_all_by_role(Role::Label)
            .any(|n| n.accesskit_node().value().as_deref() == Some(value))
    };
    assert!(!shown("item(title='Open here')\n", "Open here"));
    assert!(shown("item(title='Open @(1+2)')\n", "Open 3"));
    assert!(shown("item(title='a'+'b')\n", "ab"));
}
