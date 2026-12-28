//! The main tasks by keyboard only: their tests don't move or press a pointer. After every key what
//! has the focus is in sight with its ring, and nothing traps or loses it. And what a screen reader
//! gets: every widget that takes the focus has a name and a role that fits, on every screen.

mod common;

use std::path::Path;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers, Rect, Shape, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Tab};
use nss_editor::install::history::{self, LinkSet};
use nss_editor::install::{Elevate, Elevation, FoundBy, Install};

const COMMAND: Modifiers = Modifiers::COMMAND;
const NONE: Modifiers = Modifiers::NONE;

/// The widget with the focus: its role, its name and its place.
fn focused(h: &H) -> Option<(Role, String, Rect)> {
    let mut all = h.root().children_recursive();
    let node = all.find(|n| n.is_focused())?;
    let n = node.accesskit_node();
    Some((n.role(), n.label().unwrap_or_default(), node.rect()))
}

/// Whether the ring is drawn on or in `at`, in sight.
fn has_ring(h: &H, at: Rect) -> bool {
    let ring = h.ctx.global_style().visuals.selection.stroke;
    let window = h.ctx.content_rect();
    h.output().shapes.iter().any(|s| {
        let (stroke, rect) = match &s.shape {
            Shape::Rect(r) => (r.stroke, r.rect),
            Shape::Circle(c) => (
                c.stroke,
                Rect::from_center_size(c.center, egui::Vec2::splat(2.0 * c.radius)),
            ),
            _ => return false,
        };
        let seen = rect.intersect(s.clip_rect).intersect(window);
        stroke == ring
            && at.expand(3.0).contains_rect(rect)
            && seen.width() > 4.0
            && seen.height() > 4.0
    })
}

/// Fails unless something has the focus, and shows it.
fn check_focus(h: &H, after: &str) {
    let Some((role, name, at)) = focused(h) else {
        panic!("{after}: nothing has the focus");
    };
    // The editor has its caret.
    if role == Role::MultilineTextInput && name == "Editor" {
        return;
    }
    assert!(
        has_ring(h, at),
        "{after}: no ring around {role:?} {name:?} at {at:?}"
    );
}

/// Presses `key`, and lets what it did settle.
fn press_with(h: &mut H, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run();
    settle(h);
    check_focus(h, &format!("{modifiers:?} {key:?}"));
}

fn press(h: &mut H, key: Key) {
    press_with(h, NONE, key);
}

fn typed(h: &mut H, text: &str) {
    h.event(egui::Event::Text(text.into()));
    h.run();
    settle(h);
    check_focus(h, text);
}

/// Presses `key` until the focus is on `name`; the way there, when it never gets there.
fn go_to(h: &mut H, key: Key, role: Role, name: &str) {
    let mut way = Vec::new();
    for _ in 0..150 {
        if let Some((r, n, _)) = focused(h) {
            if r == role && n == name {
                return;
            }
            way.push(format!("{r:?} {n}"));
        }
        h.key_press(key);
        h.run();
        check_focus(h, &format!("{key:?} from {:?}", way.last()));
    }
    panic!("{role:?} {name:?} isn't on the way:\n{}", way.join("\n"));
}

fn tab_to(h: &mut H, role: Role, name: &str) {
    go_to(h, Key::Tab, role, name);
}

/// Opens the tab, or presses the button of the bar, by its name: More has it when the bar has no
/// room, by one that starts with `short`.
fn open_from_bar(h: &mut H, role: Role, name: &str, short: &str) {
    if h.query_by_role_and_label(role, name).is_some() {
        tab_to(h, role, name);
    } else {
        tab_to(h, Role::Button, "More");
        press(h, Key::Enter);
        let entries = h.query_all_by_role(Role::Button);
        let names: Vec<_> = entries.filter_map(|n| n.accesskit_node().label()).collect();
        let name = names.into_iter().find(|n| n.starts_with(short)).unwrap();
        tab_to(h, Role::Button, &name);
    }
    press(h, Key::Enter);
}

/// On to the details of the row with the focus.
fn to_details(h: &mut H, size: egui::Vec2) {
    if is_narrow(size) {
        press(h, Key::Enter);
    }
}

/// The whole of a round with Tab, from the focus back to it.
fn round(h: &mut H) -> Vec<(Role, String)> {
    let id = |h: &H| {
        let mut all = h.root().children_recursive();
        all.find(|n| n.is_focused())
            .map(|n| n.accesskit_node().id())
    };
    let start = id(h);
    let mut all = Vec::new();
    for _ in 0..400 {
        h.key_press(Key::Tab);
        h.run();
        check_focus(h, &format!("Tab after {:?}", all.last()));
        let (role, name, _) = focused(h).unwrap();
        all.push((role, name));
        if id(h) == start {
            return all;
        }
    }
    panic!("no way round: {all:?}");
}

fn write(root: &Path, files: &[(&str, &str)]) {
    for (file, text) in files {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
}

const SHELL: &str = "import 'imports/theme.nss'\nimport 'imports/tools.nss'\n\
item(title='First' cmd='a.exe')\n";
const TOOLS: &str =
    "item(title='Notes' cmd='notepad.exe')\nitem(titel='Wrong' title='Calc' cmd='calc.exe')\n";
const THEME: &str = "theme\n{\n\tbackground.color=#112233\n}\n";

/// The size the window opens in, what 200 % zoom leaves of it, and the smallest it can be made: in
/// the last two a page has one of its columns, and most forms are longer than the window.
const SIZES: [egui::Vec2; 3] = [vec2(1280.0, 800.0), vec2(640.0, 400.0), vec2(480.0, 320.0)];

fn is_narrow(size: egui::Vec2) -> bool {
    size.x < 1000.0
}

/// The project in its folder, opened in Menu as the app starts.
fn opened(size: egui::Vec2) -> (tempfile::TempDir, H) {
    let td = tempfile::tempdir().unwrap();
    write(
        td.path(),
        &[
            ("shell.nss", SHELL),
            ("imports/tools.nss", TOOLS),
            ("imports/theme.nss", THEME),
        ],
    );
    let mut h = harness_as_started(App::new(Some(td.path().to_path_buf()), None));
    h.set_size(size);
    h.run();
    (td, h)
}

fn on_disk(td: &tempfile::TempDir, file: &str) -> String {
    std::fs::read_to_string(td.path().join(file)).unwrap()
}

#[test]
fn a_project_is_opened_from_start() {
    for size in SIZES {
        let td = tempfile::tempdir().unwrap();
        let cfg = td.path().join("cfg");
        for name in ["one", "two"] {
            let root = td.path().join(name);
            write(&root, &[("shell.nss", SHELL)]);
            nss_editor::config::push_recent(&cfg, &root).unwrap();
        }
        let mut h = harness_as_started(App::new(None, Some(cfg)));
        h.set_size(size);
        h.run();
        if is_narrow(size) {
            tab_to(&mut h, Role::ListBoxOption, "Recent");
            press(&mut h, Key::Enter);
        }
        tab_to(&mut h, Role::ListBoxOption, "two");
        press(&mut h, Key::ArrowDown);
        assert_eq!(focused(&h).unwrap().1, "one");
        if !is_narrow(size) {
            tab_to(&mut h, Role::Button, "Open");
        }
        h.key_press(Key::Enter);
        common::wait(&mut h);
        let root = h.state().workspace().unwrap().root().to_path_buf();
        assert_eq!(root.file_name().unwrap(), "one");
        // Nothing is chosen yet, and the rows come next.
        assert_eq!(focused(&h).unwrap().1, "Add to Right-click menu");
        // On into the menu.
        tab_to(&mut h, Role::ListBoxOption, "Open, Windows");
        go_to(&mut h, Key::ArrowDown, Role::ListBoxOption, "First");
    }
}

/// What had the focus on Start can go without a tab to go to: it stays on Start, and nothing jumps
/// when a project is opened later.
#[test]
fn start_keeps_the_focus() {
    let td = tempfile::tempdir().unwrap();
    let at = |name: &str| td.path().join(name);
    write(&at("project"), &[("shell.nss", SHELL)]);
    write(&at("active"), &[("shell.nss", SHELL)]);
    let started = |active: bool, size: egui::Vec2| {
        let cfg = tempfile::tempdir().unwrap();
        nss_editor::config::push_recent(cfg.path(), &at("project")).unwrap();
        let install = active.then(|| Install {
            dir: at("shell"),
            found_by: FoundBy::Registry,
            config_override: Some(at("active").join("shell.nss")),
        });
        let app = App::new(None, Some(cfg.path().to_path_buf())).with_install(install);
        let mut h = harness_as_started(app);
        h.set_size(size);
        h.run();
        (cfg, h)
    };
    for size in [vec2(1280.0, 800.0), vec2(640.0, 400.0)] {
        // In a narrow window the first list is there alone.
        let chosen = ["Active project", "active"][usize::from(size.x > 1000.0)];
        for (active, then) in [(false, "Open folder…"), (true, chosen)] {
            let (_cfg, mut h) = started(active, size);
            if size.x < 1000.0 {
                go_to(&mut h, Key::Tab, Role::ListBoxOption, "Recent");
                press(&mut h, Key::Enter);
                h.get_by_role_and_label(Role::ListBoxOption, "project")
                    .click();
                h.run();
            }
            go_to(&mut h, Key::Tab, Role::Button, "Remove from the list");
            press(&mut h, Key::Enter);
            assert_eq!(focused(&h).unwrap().1, then, "{size:?}");

            // By pointer from here: the tab doesn't ask for the focus.
            h.ctx
                .memory_mut(|m| m.surrender_focus(m.focused().unwrap()));
            let empty = egui::pos2(size.x - 4.0, size.y / 2.0);
            h.drag_at(empty);
            h.run();
            h.drop_at(empty);
            h.run();
            common::open_project(&mut h, &at("project"));
            h.run();
            assert_eq!(focused(&h).map(|f| f.1), None, "{size:?}");
        }
    }
}

#[test]
fn an_item_is_added_named_given_a_command_and_saved() {
    for size in SIZES {
        let (td, mut h) = opened(size);
        tab_to(&mut h, Role::ListBoxOption, "Open, Windows");
        go_to(&mut h, Key::ArrowDown, Role::ListBoxOption, "First");
        tab_to(&mut h, Role::Button, "Add to Right-click menu");
        press(&mut h, Key::Enter);
        tab_to(&mut h, Role::Button, "Entry");
        press(&mut h, Key::Enter);
        tab_to(&mut h, Role::TextInput, "title value");
        press_with(&mut h, COMMAND, Key::A);
        typed(&mut h, "Mine");
        tab_to(&mut h, Role::TextInput, "cmd value");
        typed(&mut h, "mine.exe");
        press_with(&mut h, COMMAND, Key::S);
        let text = on_disk(&td, "shell.nss");
        assert!(
            text.contains("item(title='First' cmd='a.exe')\nitem(title='Mine' cmd='mine.exe')\n"),
            "{text}"
        );
    }
}

/// Opens the menu of the row with the focus, and presses Enter on each of `names` in it.
fn choose_in_row_menu(h: &mut H, names: &[&str]) {
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    h.run();
    for name in names {
        for _ in 0..30 {
            if focused(h).is_some_and(|f| f.1.starts_with(name)) {
                break;
            }
            h.key_press(Key::Tab);
            h.run();
        }
        assert!(focused(h).unwrap().1.starts_with(name), "no {name}");
        press(h, Key::Enter);
    }
    // The menu is built of it, and the rest follows.
    settle(h);
    settle(h);
}

/// Whether the row with the focus is the chosen one of its list.
fn is_at_chosen_row(h: &H) -> bool {
    let mut all = h.root().children_recursive();
    let node = all.find(|n| n.is_focused()).unwrap();
    let node = node.accesskit_node();
    node.role() == Role::ListBoxOption && node.is_selected() == Some(true)
}

fn text_in(h: &H, file: &Path) -> String {
    let ws = h.state().workspace().unwrap();
    ws.doc(file).unwrap().text().to_string()
}

/// To the row "First" of the menu, over the others.
fn to_first(h: &mut H) {
    tab_to(h, Role::ListBoxOption, "Open, Windows");
    go_to(h, Key::ArrowDown, Role::ListBoxOption, "First");
}

/// What is added gets the focus where there is something to type, with its name there to be typed
/// over; else its row.
#[test]
fn what_is_added_has_the_focus() {
    type Way = fn(&mut H, egui::Vec2, &str);
    let ways: [(&str, Way); 3] = [
        ("the heading's Add", |h, _, kind| {
            tab_to(h, Role::Button, "Add to Right-click menu");
            press(h, Key::Enter);
            tab_to(h, Role::Button, kind);
            press(h, Key::Enter);
        }),
        ("the row's menu", |h, _, kind| {
            choose_in_row_menu(h, &["Add after", kind]);
        }),
        ("the form's Add below", |h, size, kind| {
            to_details(h, size);
            tab_to(h, Role::Button, "Add below");
            press(h, Key::Enter);
            tab_to(h, Role::Button, kind);
            press(h, Key::Enter);
        }),
    ];
    let mut wrong = Vec::new();
    for size in SIZES {
        for (way, add) in ways {
            for kind in ["Entry", "Submenu", "Separator"] {
                let (td, mut h) = opened(size);
                to_first(&mut h);
                add(&mut h, size, kind);
                settle(&mut h);
                let (role, name, _) = focused(&h).unwrap();
                let is_right = match kind {
                    "Separator" => is_at_chosen_row(&h) && name != "First",
                    // Its own column is there, with what leads to its title.
                    "Submenu" if is_narrow(size) => name.starts_with("Details of "),
                    _ => {
                        let is_title = (role, &name[..]) == (Role::TextInput, "title value");
                        if is_title {
                            typed(&mut h, "Zed");
                        }
                        let text = text_in(&h, &td.path().join("shell.nss"));
                        is_title && text.contains("(title='Zed'")
                    }
                };
                if !is_right {
                    wrong.push(format!("{size:?} {kind} by {way}: {role:?} {name}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Enter ends the typing, not the way through the form.
#[test]
fn enter_in_a_field_keeps_the_focus() {
    for size in SIZES {
        let (td, mut h) = opened(size);
        to_first(&mut h);
        to_details(&mut h, size);
        tab_to(&mut h, Role::TextInput, "title value");
        typed(&mut h, "Zed");
        h.key_press(Key::Enter);
        settle(&mut h);
        let at = focused(&h).map(|f| f.1);
        assert_eq!(at.as_deref(), Some("title value"), "{size:?}");
        assert!(text_in(&h, &td.path().join("shell.nss")).contains("Zed"));
        press(&mut h, Key::Tab);
        assert_ne!(focused(&h).unwrap().1, "Project", "{size:?}");
    }
}

/// `modify.remove.duplicate=1`, which the default config has, leaves the copy out of the menu: the
/// focus stays at the entry.
#[test]
fn a_copy_that_is_not_shown_does_not_take_the_focus() {
    let td = tempfile::tempdir().unwrap();
    let text = "settings { modify.remove.duplicate=1 }\nitem(title='First' cmd='a.exe')\n";
    write(td.path(), &[("shell.nss", text)]);
    let mut h = harness_as_started(App::new(Some(td.path().to_path_buf()), None));
    h.set_size(SIZES[0]);
    h.run();
    open_tab(&mut h, Tab::Preview);
    tab_to(&mut h, Role::MenuItem, "First");
    h.key_press_modifiers(COMMAND, Key::D);
    settle(&mut h);
    settle(&mut h);
    let text = text_in(&h, &td.path().join("shell.nss"));
    assert_eq!(text.matches("First").count(), 2, "{text}");
    assert_eq!(focused(&h).map(|f| f.1).as_deref(), Some("First"));
}

/// The same for the other tabs with entries, and for what copies one or takes it away: the row
/// that is chosen then has the focus, and without one what adds the first.
#[test]
fn a_change_of_the_rows_keeps_the_focus_at_them() {
    let mut wrong = Vec::new();
    for size in &SIZES[..2] {
        let mut check = |what: &str, h: &H, is_right: bool| {
            if !is_right {
                let at = focused(h).map(|f| (f.0, f.1));
                wrong.push(format!("{size:?} {what}: {at:?}"));
            }
        };
        for action in ["Duplicate", "Delete", "Cut", "Move up"] {
            let (_td, mut h) = opened(*size);
            to_first(&mut h);
            go_to(&mut h, Key::ArrowUp, Role::ListBoxOption, "Calc");
            choose_in_row_menu(&mut h, &[action]);
            check(action, &h, is_at_chosen_row(&h));
        }
        for (kind, title) in [("Entry", "title value"), ("Variable", "name value")] {
            let (_td, mut h) = opened(*size);
            open_tab(&mut h, Tab::Preview);
            tab_to(&mut h, Role::MenuItem, "First");
            choose_in_row_menu(&mut h, &["Add after", kind]);
            let is_right = focused(&h).is_some_and(|f| f.1 == title);
            check(&format!("{kind} in Preview"), &h, is_right);
        }
        for action in ["Duplicate", "Delete"] {
            let (_td, mut h) = opened(*size);
            open_tab(&mut h, Tab::Preview);
            tab_to(&mut h, Role::MenuItem, "Calc");
            choose_in_row_menu(&mut h, &[action]);
            let is_right = focused(&h).is_some_and(|f| f.0 == Role::MenuItem);
            check(&format!("{action} in Preview"), &h, is_right);
        }
        for kind in ["Rules", "Variables", "Images"] {
            let (_td, mut h) = opened(*size);
            open_kind(&mut h, kind);
            let add = format!("Add to {kind}");
            for _ in 0..2 {
                tab_to(&mut h, Role::Button, &add);
                press(&mut h, Key::Enter);
                typed(&mut h, "zed");
                press(&mut h, Key::Escape);
                check(&format!("Escape from new {kind}"), &h, is_at_chosen_row(&h));
            }
            choose_in_row_menu(&mut h, &["Duplicate"]);
            check(&format!("Duplicate in {kind}"), &h, is_at_chosen_row(&h));
            for _ in 0..2 {
                choose_in_row_menu(&mut h, &["Delete"]);
                check(&format!("Delete in {kind}"), &h, is_at_chosen_row(&h));
            }
            press(&mut h, Key::Delete);
            settle(&mut h);
            let is_right = focused(&h).is_some_and(|f| f.1 == add);
            check(&format!("the last of {kind} deleted"), &h, is_right);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Files has the form of what was added in the place of the rows, too, and Text beside the text.
#[test]
fn what_is_added_in_files_and_in_the_text_is_gone_to() {
    let add = |h: &mut H, button: &str, kind: &str| {
        tab_to(h, Role::Button, button);
        press(h, Key::Enter);
        tab_to(h, Role::Button, kind);
        h.key_press(Key::Enter);
        h.run();
        // A row is there with the next build.
        settle(h);
        settle(h);
        check_focus(h, kind);
        let (_, name, _) = focused(h).unwrap();
        name
    };
    for size in &SIZES[..2] {
        let (_td, mut h) = opened(*size);
        open_tab(&mut h, Tab::Files);
        tab_to(&mut h, Role::ListBoxOption, "shell.nss");
        press(&mut h, Key::Enter);
        go_to(&mut h, Key::ArrowDown, Role::ListBoxOption, "First");
        press(&mut h, Key::Enter);
        assert_eq!(add(&mut h, "Add below", "Entry"), "title value");
        assert_eq!(add(&mut h, "Add below", "Separator"), "Separator");
        assert!(is_at_chosen_row(&h));
    }
    let (_td, mut h) = opened(SIZES[0]);
    open_tab(&mut h, Tab::Text);
    assert_eq!(add(&mut h, "Add ▾", "Entry"), "title value");
    typed(&mut h, "Zed");
    let text = active_text(&h);
    assert!(text.contains("item(title='Zed'"), "{text}");
}

/// Enter on an icon goes on to what uses it, where that is a page of its own.
#[test]
fn an_icon_is_chosen_and_used() {
    for size in SIZES {
        let (td, mut h) = opened(size);
        to_first(&mut h);
        to_details(&mut h, size);
        tab_to(&mut h, Role::Button, "Change icon");
        press(&mut h, Key::Enter);
        if is_narrow(size) {
            tab_to(&mut h, Role::ListBoxOption, "Icons");
            press(&mut h, Key::Enter);
        }
        tab_to(&mut h, Role::Button, "cast_to_device");
        press(&mut h, Key::Enter);
        if is_narrow(size) {
            let (role, name, _) = focused(&h).unwrap();
            assert_eq!((role, &name[..]), (Role::Button, "Use this icon"));
            press(&mut h, Key::Enter);
        }
        let text = text_in(&h, &td.path().join("shell.nss"));
        assert!(text.contains("image=icon.cast_to_device"), "{text}");
        assert_eq!(focused(&h).unwrap().1, "Change icon");
    }
}

#[test]
fn a_windows_entry_is_hidden_for_files_only() {
    for size in SIZES {
        let (td, mut h) = opened(size);
        tab_to(&mut h, Role::ListBoxOption, "Open, Windows");
        go_to(&mut h, Key::ArrowDown, Role::ListBoxOption, "Cut, Windows");
        press(&mut h, Key::Enter);
        tab_to(&mut h, Role::Button, "Hide it");
        press(&mut h, Key::Enter);
        tab_to(&mut h, Role::Link, "Hide");
        press(&mut h, Key::Enter);
        assert_eq!(h.state().tab(), Tab::Rules);
        if is_narrow(size) {
            tab_to(&mut h, Role::ListBoxOption, "Cut");
            press(&mut h, Key::Enter);
        }
        round(&mut h);
        tab_to(&mut h, Role::Button, "Add property");
        press(&mut h, Key::Enter);
        tab_to(&mut h, Role::TextInput, "Search properties");
        typed(&mut h, "type");
        tab_to(&mut h, Role::ListBoxOption, "Applies on, Conditions");
        press(&mut h, Key::Enter);
        // It starts with files.
        tab_to(&mut h, Role::Button, "Add");
        press(&mut h, Key::Enter);
        press_with(&mut h, COMMAND, Key::S);
        let text = on_disk(&td, "shell.nss");
        let rule = text.lines().last().unwrap();
        assert!(
            rule.contains("this.id==id.cut") && rule.contains("type='file'"),
            "{text}"
        );
    }
}

/// The line between two panels has the focus like any widget, and the arrow keys drag it.
#[test]
fn a_panel_is_resized() {
    let td = tempfile::tempdir().unwrap();
    let cfg = td.path().join("cfg");
    let root = td.path().join("project");
    write(&root, &[("shell.nss", SHELL)]);
    let mut h = harness_as_started(App::new(Some(root), Some(cfg.clone())));
    h.set_size(vec2(1280.0, 800.0));
    h.run();
    tab_to(&mut h, Role::Splitter, "Resize panel");
    let edge = |h: &H| focused(h).unwrap().2.center().x;
    let before = edge(&h);
    press(&mut h, Key::ArrowLeft);
    let wider = edge(&h);
    assert!(wider < before - 10.0, "{wider}, before {before}");
    let sizes = nss_editor::config::load_settings(&cfg).panel_sizes;
    assert_eq!(sizes.len(), 1, "{sizes:?}");
    press(&mut h, Key::ArrowRight);
    assert_eq!(edge(&h), before);
    // Out of the window it doesn't go, and the focus stays.
    for _ in 0..40 {
        press(&mut h, Key::ArrowLeft);
    }
    assert!(edge(&h) > 100.0);
}

/// Tab indents in the editor, so Escape leads out of it, to what comes next.
#[test]
fn the_editor_is_left_with_escape() {
    for size in SIZES {
        let (_td, mut h) = opened(size);
        tab_to(&mut h, Role::Button, "More");
        press_with(&mut h, COMMAND, Key::E);
        go_to(&mut h, Key::Tab, Role::MultilineTextInput, "Editor");
        press(&mut h, Key::Tab);
        assert_eq!(focused(&h).unwrap().1, "Editor");
        press(&mut h, Key::Escape);
        assert_eq!(focused(&h).unwrap().1, "Format");
    }
}

/// The colour is typed in the picker's fields.
#[test]
fn a_theme_colour_is_changed() {
    for size in SIZES {
        let (td, mut h) = opened(size);
        open_from_bar(&mut h, Role::Tab, "Theme", "Theme");
        tab_to(&mut h, Role::ListBoxOption, "General");
        go_to(&mut h, Key::ArrowDown, Role::ListBoxOption, "Background");
        to_details(&mut h, size);
        tab_to(&mut h, Role::ListBoxOption, "Color");
        press(&mut h, Key::Enter);
        tab_to(&mut h, Role::ColorWell, "background.color value");
        press(&mut h, Key::Enter);
        tab_to(&mut h, Role::SpinButton, "R");
        typed(&mut h, "200");
        press(&mut h, Key::Escape);
        press_with(&mut h, COMMAND, Key::S);
        let text = on_disk(&td, "imports/theme.nss");
        assert!(
            text.to_lowercase().contains("background.color=#c82233"),
            "{text}"
        );
    }
}

#[test]
fn a_problem_is_fixed_in_text() {
    for size in SIZES {
        let (td, mut h) = opened(size);
        open_from_bar(&mut h, Role::Tab, "Text, 1 problem", "Text");
        tab_to(&mut h, Role::Button, "Change to “title”");
        press(&mut h, Key::Enter);
        press_with(&mut h, COMMAND | Modifiers::SHIFT, Key::S);
        assert!(!on_disk(&td, "imports/tools.nss").contains("titel"));
        tab_to(&mut h, Role::Tab, "Text");
    }
}

#[test]
fn a_match_is_found_and_opened() {
    for size in SIZES {
        let (_td, mut h) = opened(size);
        open_from_bar(&mut h, Role::Button, "Find", "Find");
        typed(&mut h, "calc.exe");
        press(&mut h, Key::Enter);
        assert_eq!(focused(&h).unwrap().0, Role::ListBoxOption);
        press(&mut h, Key::Enter);
        assert_eq!(h.state().tab(), Tab::Text);
        assert_eq!(focused(&h).unwrap().1, "Editor");
        assert!(has_tab(&h, "tools.nss"));
    }
}

#[test]
fn the_situation_is_changed() {
    for size in SIZES {
        let (_td, mut h) = opened(size);
        tab_to(&mut h, Role::Button, "Right-click on: File");
        press(&mut h, Key::Enter);
        tab_to(&mut h, Role::ListBoxOption, "File");
        press(&mut h, Key::ArrowDown);
        assert_eq!(focused(&h).unwrap().1, "Folder");
        to_details(&mut h, size);
        // To the last of them, and round.
        round(&mut h);
        tab_to(&mut h, Role::CheckBox, "Shift");
        press(&mut h, Key::Space);
        press(&mut h, Key::Escape);
        if is_narrow(size) {
            assert_eq!(focused(&h).unwrap().1, "Folder");
            press(&mut h, Key::Escape);
        }
        // Back where it was opened from.
        assert_eq!(focused(&h).unwrap().1, "Right-click on: Folder, not saved");
    }
}

/// An entry of the user's and one of Windows', from the first control of the details to the last.
#[test]
fn every_control_of_the_details_is_in_sight() {
    for size in SIZES {
        for name in ["First", "Cut, Windows"] {
            let (_td, mut h) = opened(size);
            tab_to(&mut h, Role::ListBoxOption, "Open, Windows");
            go_to(&mut h, Key::ArrowDown, Role::ListBoxOption, name);
            press(&mut h, Key::Enter);
            let all: Vec<String> = round(&mut h).into_iter().map(|(_, name)| name).collect();
            let last = match name {
                "First" => "Delete",
                _ => "Move it",
            };
            assert!(all.iter().any(|n| n.starts_with(last)), "{size:?}: {all:?}");
        }
    }
}

/// A click on something that is partly in sight leaves it where it is.
#[test]
fn nothing_moves_under_the_pointer() {
    let (_td, mut h) = opened(SIZES[1]);
    menu_row(&mut h, "First").focus();
    h.run();
    h.key_press(Key::Enter);
    h.run();
    let bar = status_top(&h);
    let field = |h: &H| {
        let fields = h.query_all_by_role(Role::TextInput);
        let mut cut = fields.filter(|n| {
            let r = n.rect();
            r.top() + 14.0 < bar && r.bottom() > bar
        });
        cut.next().map(|n| (n.rect(), n.accesskit_node().id()))
    };
    // Scrolls until one is cut off.
    h.hover_at(egui::pos2(300.0, 200.0));
    for _ in 0..60 {
        if field(&h).is_some() {
            break;
        }
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, -7.0),
            source: egui::MouseWheelSource::Wheel,
            phase: egui::TouchPhase::Move,
            modifiers: NONE,
        });
        h.run();
    }
    let (at, id) = field(&h).expect("a field that is cut off");
    let on = egui::pos2(at.left() + 20.0, at.top() + 3.0);
    h.drag_at(on);
    h.run();
    h.drop_at(on);
    h.run();
    let node = h
        .root()
        .children_recursive()
        .find(|n| n.accesskit_node().id() == id);
    let node = node.unwrap();
    assert!(node.is_focused());
    assert_eq!(node.rect(), at);
}

/// The list of what was saved is lower than one of its rows in the smallest window: that row then
/// shows its top, not its middle.
#[test]
fn a_row_higher_than_its_list_shows_its_top() {
    let td = tempfile::tempdir().unwrap();
    let saved = "[[scenario]]\nname = 'Two photos'\ntarget = 'file'\n\n\
[[scenario]]\nname = 'Old laptop'\ntarget = 'dir'\n";
    write(
        td.path(),
        &[("shell.nss", SHELL), (".nss-editor/scenarios.toml", saved)],
    );
    let mut h = harness_as_started(App::new(Some(td.path().to_path_buf()), None));
    let open = |h: &mut H| {
        h.get_by_label_contains("Right-click on: ").click();
        h.run();
        settle(h);
    };
    open(&mut h);
    h.get_by_role_and_label(Role::ListBoxOption, "Two photos")
        .click();
    h.run();
    press(&mut h, Key::Escape);
    h.set_size(SIZES[2]);
    h.run();
    open(&mut h);
    let (_, name, at) = focused(&h).unwrap();
    assert_eq!(name, "Two photos");
    let mut list = h.output().shapes.iter().filter_map(|s| match &s.shape {
        Shape::Text(t) if t.galley.text() == name => Some(s.clip_rect),
        _ => None,
    });
    let list = list.next().unwrap();
    assert!(at.top() >= list.top(), "{at} in {list}");
}

/// Opens the list `name` and takes its second choice with the keyboard: it closes, and its box has
/// the focus. So it has after Escape.
fn choose_by_key(h: &mut H, name: &str) {
    for key in [Key::Enter, Key::Space, Key::Escape] {
        let list = h.get_by_role_and_label(Role::ComboBox, name);
        list.scroll_to_me();
        list.focus();
        h.run();
        for key in [Key::Enter, Key::Tab, Key::Tab] {
            h.key_press(key);
            h.run();
            assert!(egui::Popup::is_any_open(&h.ctx), "{name} is open");
        }
        assert_ne!(focused(h).unwrap().1, name);
        h.key_press(key);
        h.run();
        settle(h);
        assert!(
            !egui::Popup::is_any_open(&h.ctx),
            "{name} stays open after {key:?}"
        );
        let focus = focused(h).map(|(role, name, _)| (role, name));
        assert_eq!(focus, Some((Role::ComboBox, name.to_string())), "{key:?}");
    }
}

/// egui closes a list for a click only.
#[test]
fn a_choice_by_key_closes_every_list() {
    let td = tempfile::tempdir().unwrap();
    let shell = "import 'theme.nss'\nimport 'other.nss'\n\
menu(title='Group') { item(title='a') }\nitem(title='First' window='hidden' cmd='a.exe')\n";
    let empty = "theme\n{\n\tbackground.color=#112233\n}\n";
    write(
        td.path(),
        &[
            ("shell.nss", shell),
            ("theme.nss", empty),
            ("other.nss", empty),
        ],
    );
    let start = || {
        let mut h = harness_as_started(App::new(Some(td.path().to_path_buf()), None));
        h.set_size(SIZES[0]);
        h.run();
        h
    };

    let mut h = start();
    choose_row(&mut h, "Cut, Windows");
    click_in_form(&mut h, "Move it");
    for name in ["Submenu", "Place"] {
        choose_by_key(&mut h, name);
    }
    h.get_by_role_and_label(Role::ComboBox, "Place").click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Before…").click();
    h.run();
    choose_by_key(&mut h, "Entry");

    let mut h = start();
    choose_row(&mut h, "First");
    choose_by_key(&mut h, "window value");
    click_in_form(&mut h, "Change icon");
    for (kind, name) in [("Glyphs", "glyph font"), ("Swatch", "named color")] {
        h.get_by_label("Kinds of icons").get_by_label(kind).click();
        h.run();
        choose_by_key(&mut h, name);
    }

    let mut h = start();
    open_tab(&mut h, Tab::Theme);
    settle(&mut h);
    for name in ["New keys go to", "Behind the menu"] {
        choose_by_key(&mut h, name);
    }

    let mut h = start();
    h.get_by_label("Right-click on: File").click();
    h.run();
    choose_by_key(&mut h, "Windows");
}

fn choose_row(h: &mut H, name: &str) {
    h.set_size(vec2(1280.0, 1600.0));
    h.run();
    column_row(h, name).click();
    h.run();
    settle(h);
}

/// A button of the bar keeps the focus when others before it go to More.
#[test]
fn a_tab_keeps_the_focus_when_the_bar_gets_narrow() {
    let (_td, mut h) = opened(SIZES[0]);
    open_tab(&mut h, Tab::Files);
    let focus = |h: &H| focused(h).map(|(role, name, _)| (role, name));
    for name in ["Files", "Apply…", "More"] {
        let is = |n: &egui_kittest::Node| n.accesskit_node().label().as_deref() == Some(name);
        h.set_size(SIZES[0]);
        h.run();
        let node = h.root().children_recursive().find(is);
        let Some(node) = node.filter(|n| !n.accesskit_node().is_disabled()) else {
            continue;
        };
        node.focus();
        h.run();
        let before = focus(&h);
        assert_eq!(before.as_ref().unwrap().1, name);
        for size in [SIZES[1], SIZES[2]] {
            h.set_size(size);
            h.run();
            assert_eq!(focus(&h), before, "{size}");
        }
    }
}

/// Menus and lists give the focus back when Escape closes them.
#[test]
fn escape_leads_back_from_menus() {
    for size in SIZES {
        let (_td, mut h) = opened(size);
        for (role, name) in [
            (Role::Button, "More"),
            (Role::Button, "Add to Right-click menu"),
        ] {
            tab_to(&mut h, role, name);
            press(&mut h, Key::Enter);
            press(&mut h, Key::Tab);
            assert_ne!(focused(&h).unwrap().1, name);
            press(&mut h, Key::Escape);
            assert_eq!(focused(&h).unwrap().1, name);
        }
    }
}

/// Nothing is ever applied here.
struct Never;

impl Elevate for Never {
    fn relink(&self, _: &nss_editor::install::PlanFile, _: Option<isize>) -> Elevation {
        panic!("applied")
    }

    fn restart_explorer(&self, _: &Path, _: Option<isize>) -> std::io::Result<()> {
        panic!("restarted Explorer")
    }
}

/// A project beside an install that Apply could change, and an earlier link to restore.
fn beside_an_install(size: egui::Vec2) -> (tempfile::TempDir, H) {
    let td = tempfile::tempdir().unwrap();
    let at = |name: &str| td.path().join(name);
    write(&at("project"), &[("shell.nss", SHELL)]);
    write(&at("shell"), &[("shell.nss", "// x\n"), ("shell.dll", "")]);
    let install = Install {
        dir: at("shell"),
        found_by: FoundBy::Registry,
        config_override: None,
    };
    let set = LinkSet {
        time: "20261209-143000".into(),
        install_dir: at("shell"),
        links: [("shell.nss".into(), Some(at("project/shell.nss")))].into(),
        folders: None,
        real: None,
    };
    history::record(&at("data"), set, None).unwrap();
    let found = install.clone();
    let app = App::new(Some(at("project")), None)
        .with_helper_detector(move || Some(found.clone()))
        .with_install(Some(install))
        .with_elevator(Box::new(Never))
        .with_data_dir(at("data"));
    let mut h = harness_as_started(app);
    h.set_size(size);
    h.run();
    (td, h)
}

#[test]
fn apply_is_reached_and_cancelled() {
    for size in SIZES {
        let (td, mut h) = beside_an_install(size);
        tab_to(&mut h, Role::Button, "Apply…");
        press(&mut h, Key::Enter);
        let all: Vec<String> = round(&mut h).into_iter().map(|(_, name)| name).collect();
        assert!(
            all.iter().any(|name| name == "Apply (administrator)"),
            "{all:?}"
        );
        tab_to(&mut h, Role::Button, "Cancel");
        press(&mut h, Key::Enter);
        assert_eq!(focused(&h).unwrap().1, "Apply…");
        let real = std::fs::symlink_metadata(td.path().join("shell/shell.nss")).unwrap();
        assert!(real.is_file());
    }
}

/// Every screen, by the ways that lead there; the dialogs are in `ui_shell.rs`. The states of each
/// are looked at in `screens.rs`, which checks the names, too.
#[test]
fn every_widget_that_takes_the_focus_has_a_name() {
    let check = |h: &H, screen: &str| {
        let unnamed = unnamed_widgets(h);
        assert!(unnamed.is_empty(), "{screen}: {unnamed:#?}");
    };
    for size in SIZES {
        let (_td, mut h) = opened(size);
        for tab in Tab::ALL {
            open_tab(&mut h, tab);
            settle(&mut h);
            check(&h, &format!("{tab:?}"));
        }
        open_tab(&mut h, Tab::Menu);
        for page in ["Right-click on: File", "Project "] {
            h.get_by_label_contains(page).focus();
            press_with(&mut h, NONE, Key::Enter);
            check(&h, page);
            press_with(&mut h, NONE, Key::Escape);
        }
        press_with(&mut h, COMMAND | Modifiers::SHIFT, Key::F);
        typed(&mut h, "item");
        check(&h, "Find");
        press_with(&mut h, NONE, Key::Escape);
        go_to(&mut h, Key::Tab, Role::Button, "More");
        press(&mut h, Key::Enter);
        check(&h, "More");
        press(&mut h, Key::Escape);
        for dialog in ["Install folder…", "Reload Shell…", "Switch back…"] {
            // In a small window the submenu lies over the bar, where `open_more` doesn't look.
            h.set_size(SIZES[0]);
            h.run();
            open_more(&mut h, &["Shell", dialog]);
            h.set_size(size);
            h.run();
            check(&h, dialog);
            h.key_press(Key::Escape);
            h.run();
        }
        open_tab(&mut h, Tab::Menu);
        tab_to(&mut h, Role::ListBoxOption, "Open, Windows");
        go_to(&mut h, Key::ArrowDown, Role::ListBoxOption, "First");
        press(&mut h, Key::Enter);
        check(&h, "the details");
        click_in_form(&mut h, "Add property");
        assert!(add_page(&h).is_some());
        check(&h, "Add property");
        h.key_press(Key::Escape);
        h.run();
        click_in_form(&mut h, "Change icon");
        assert!(icon_page(&h).is_some());
        check(&h, "Change icon");

        let (_td, mut h) = beside_an_install(size);
        h.get_by_label("Apply…").click();
        h.run();
        h.get_by_label("Apply (administrator)");
        check(&h, "Apply");
        h.get_by_label("Cancel").click();
        h.set_size(SIZES[0]);
        h.run();
        open_more(&mut h, &["Shell", "Switch back…"]);
        h.set_size(size);
        h.run();
        h.get_by_label("Restore").click();
        h.run();
        h.get_by_label("Restore (administrator)");
        check(&h, "Restore");

        for recent in [false, true] {
            let td = tempfile::tempdir().unwrap();
            let (project, cfg) = (td.path().join("project"), td.path().join("cfg"));
            write(&project, &[("shell.nss", SHELL)]);
            if recent {
                nss_editor::config::push_recent(&cfg, &project).unwrap();
            }
            let app = App::new(None, Some(cfg)).with_install(None);
            let mut h = harness_as_started(app);
            h.set_size(size);
            h.run();
            check(&h, &format!("Start, recent: {recent}"));
        }
    }
}
