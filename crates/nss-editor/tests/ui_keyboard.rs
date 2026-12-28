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

/// The whole of a round with Tab, from the focus back to it.
fn round(h: &mut H) -> Vec<(Role, String)> {
    let start = focused(h).map(|(r, n, at)| (r, n, at.min.round()));
    let mut all = Vec::new();
    for _ in 0..400 {
        h.key_press(Key::Tab);
        h.run();
        check_focus(h, &format!("Tab after {:?}", all.last()));
        let (r, n, at) = focused(h).unwrap();
        all.push((r, n.clone()));
        if Some((r, n, at.min.round())) == start {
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

/// The project in its folder, opened in Menu as the app starts.
fn opened() -> (tempfile::TempDir, H) {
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
    h.set_size(vec2(1280.0, 800.0));
    h.run();
    (td, h)
}

fn on_disk(td: &tempfile::TempDir, file: &str) -> String {
    std::fs::read_to_string(td.path().join(file)).unwrap()
}

#[test]
fn a_project_is_opened_from_start() {
    let td = tempfile::tempdir().unwrap();
    let cfg = td.path().join("cfg");
    for name in ["one", "two"] {
        let root = td.path().join(name);
        write(&root, &[("shell.nss", SHELL)]);
        nss_editor::config::push_recent(&cfg, &root).unwrap();
    }
    let mut h = harness_as_started(App::new(None, Some(cfg)));
    h.set_size(vec2(1280.0, 800.0));
    h.run();
    tab_to(&mut h, Role::ListBoxOption, "two");
    press(&mut h, Key::ArrowDown);
    assert_eq!(focused(&h).unwrap().1, "one");
    tab_to(&mut h, Role::Button, "Open");
    h.key_press(Key::Enter);
    common::wait(&mut h);
    let root = h.state().workspace().unwrap().root().to_path_buf();
    assert_eq!(root.file_name().unwrap(), "one");
    // On into the menu.
    tab_to(&mut h, Role::ListBoxOption, "Open, Windows");
    go_to(&mut h, Key::ArrowDown, Role::ListBoxOption, "First");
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
    let (td, mut h) = opened();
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

#[test]
fn a_windows_entry_is_hidden_for_files_only() {
    let (td, mut h) = opened();
    tab_to(&mut h, Role::ListBoxOption, "Open, Windows");
    go_to(&mut h, Key::ArrowDown, Role::ListBoxOption, "Cut, Windows");
    press(&mut h, Key::Enter);
    tab_to(&mut h, Role::Button, "Hide it");
    press(&mut h, Key::Enter);
    tab_to(&mut h, Role::Link, "Hide");
    press(&mut h, Key::Enter);
    assert_eq!(h.state().tab(), Tab::Rules);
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
    let (_td, mut h) = opened();
    tab_to(&mut h, Role::Button, "Find");
    press_with(&mut h, COMMAND, Key::E);
    go_to(&mut h, Key::Tab, Role::MultilineTextInput, "Editor");
    press(&mut h, Key::Tab);
    assert_eq!(focused(&h).unwrap().1, "Editor");
    press(&mut h, Key::Escape);
    assert_eq!(focused(&h).unwrap().1, "Format");
}

/// The colour is typed in the picker's fields.
#[test]
fn a_theme_colour_is_changed() {
    let (td, mut h) = opened();
    tab_to(&mut h, Role::Tab, "Theme");
    press(&mut h, Key::Enter);
    tab_to(&mut h, Role::ListBoxOption, "General");
    go_to(&mut h, Key::ArrowDown, Role::ListBoxOption, "Background");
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

#[test]
fn a_problem_is_fixed_in_text() {
    let (td, mut h) = opened();
    tab_to(&mut h, Role::Tab, "Text, 1 problem");
    press(&mut h, Key::Space);
    tab_to(&mut h, Role::Button, "Change to “title”");
    press(&mut h, Key::Enter);
    press_with(&mut h, COMMAND | Modifiers::SHIFT, Key::S);
    assert!(!on_disk(&td, "imports/tools.nss").contains("titel"));
    tab_to(&mut h, Role::Tab, "Text");
}

#[test]
fn a_match_is_found_and_opened() {
    let (_td, mut h) = opened();
    tab_to(&mut h, Role::Button, "Find");
    press(&mut h, Key::Enter);
    typed(&mut h, "calc.exe");
    press(&mut h, Key::Enter);
    assert_eq!(focused(&h).unwrap().0, Role::ListBoxOption);
    press(&mut h, Key::Enter);
    assert_eq!(h.state().tab(), Tab::Text);
    assert_eq!(focused(&h).unwrap().1, "Editor");
    assert!(has_tab(&h, "tools.nss"));
}

#[test]
fn the_situation_is_changed() {
    let (_td, mut h) = opened();
    tab_to(&mut h, Role::Button, "Right-click on: File");
    press(&mut h, Key::Enter);
    tab_to(&mut h, Role::ListBoxOption, "File");
    press(&mut h, Key::ArrowDown);
    assert_eq!(focused(&h).unwrap().1, "Folder");
    tab_to(&mut h, Role::CheckBox, "Shift");
    press(&mut h, Key::Space);
    press(&mut h, Key::Escape);
    // Back where it was opened from.
    assert_eq!(focused(&h).unwrap().1, "Right-click on: Folder, not saved");
}

/// Menus and lists give the focus back when Escape closes them.
#[test]
fn escape_leads_back_from_menus() {
    let (_td, mut h) = opened();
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
fn beside_an_install() -> (tempfile::TempDir, H) {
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
    h.set_size(vec2(1280.0, 800.0));
    h.run();
    (td, h)
}

#[test]
fn apply_is_reached_and_cancelled() {
    let (td, mut h) = beside_an_install();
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

/// Every screen, by the ways that lead there; the dialogs are in `ui_shell.rs`. The states of each
/// are looked at in `screens.rs`, which checks the names, too.
#[test]
fn every_widget_that_takes_the_focus_has_a_name() {
    let check = |h: &H, screen: &str| {
        let unnamed = unnamed_widgets(h);
        assert!(unnamed.is_empty(), "{screen}: {unnamed:#?}");
    };
    for size in [vec2(1280.0, 800.0), vec2(640.0, 400.0)] {
        let (_td, mut h) = opened();
        h.set_size(size);
        h.run();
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
            open_more(&mut h, &["Shell", dialog]);
            check(&h, dialog);
            h.key_press(Key::Escape);
            h.run();
        }
        open_tab(&mut h, Tab::Menu);
        menu_row(&mut h, "First").focus();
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

        let (_td, mut h) = beside_an_install();
        h.set_size(size);
        h.run();
        h.get_by_label("Apply…").click();
        h.run();
        h.get_by_label("Apply (administrator)");
        check(&h, "Apply");
        h.get_by_label("Cancel").click();
        // In a small window the submenu lies over the bar, where `open_more` doesn't look.
        h.set_size(vec2(1280.0, 800.0));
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
