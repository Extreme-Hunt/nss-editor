//! The page with every setting of the simulated right-click, beside its menu.

mod common;

use std::path::PathBuf;

use common::*;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{Key, Vec2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Tab};
use nss_eval::{BackOf, DriveKind, Keys, Scenario, Target};

const PAGE: &str = "Situation";
const PLACES: &str = "Right-click on";
const SAVED: &str = "Saved";
const COUNT: &str = "How many are selected";

const MENU: &str = "item(title='always' type='*')\nitem(title='held' where=key.shift())\n\
item(title='on files' type='file')\nitem(title='many' mode='multiple')\n\
item(title='dark one' where=sys.dark)\n";

/// Two saved situations; the second has more than one path, and values of its own.
const MINE: &str = "# by hand\n[[scenario]]\nname = 'Mine'\ntarget = 'file'\npaths = ['C:\\x\\y.txt']\n\n\
[[scenario]]\nname = 'Old Windows'\ntarget = 'dir'\npaths = ['C:\\a', 'C:\\b', 'D:\\c']\nwindows_build = 14393\nuse_real_paths = true\n";

fn start(size: Vec2) -> (tempfile::TempDir, H) {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), MENU).unwrap();
    std::fs::create_dir(td.path().join(".nss-editor")).unwrap();
    std::fs::write(saved_file(&td), MINE).unwrap();
    let app = App::new(Some(td.path().to_path_buf()), None);
    let mut h = harness_on(app, Tab::Menu);
    h.set_size(size);
    h.run();
    (td, h)
}

fn wide() -> (tempfile::TempDir, H) {
    let (td, mut h) = start(vec2(1280.0, 800.0));
    open(&mut h);
    (td, h)
}

fn saved_file(td: &tempfile::TempDir) -> PathBuf {
    td.path().join(".nss-editor/scenarios.toml")
}

/// Presses the button of the top bar.
fn open(h: &mut H) {
    h.get_by_label("Top bar")
        .get_by_label_contains("Right-click on: ")
        .click();
    h.run();
}

fn is_open(h: &H) -> bool {
    h.query_all_by_label(PAGE).next().is_some()
}

fn click(h: &mut H, name: &str) {
    h.get_by_label(name).scroll_to_me();
    h.run();
    h.get_by_label(name).click();
    h.run();
}

fn now(h: &H) -> Scenario {
    h.state().preview().scenario().clone()
}

/// What the top bar's button says.
fn title(h: &H) -> String {
    let bar = h.get_by_label("Top bar");
    let button = bar.get_by_label_contains("Right-click on: ");
    let label = button.accesskit_node().label().unwrap();
    label.strip_prefix("Right-click on: ").unwrap().to_string()
}

fn chosen(h: &H, list: &str) -> Vec<String> {
    let list = h.get_by_role_and_label(Role::ListBox, list);
    list.query_all_by_role(Role::ListBoxOption)
        .map(|n| n.accesskit_node())
        .filter(|n| n.is_selected() == Some(true))
        .map(|n| n.label().unwrap())
        .collect()
}

fn in_menu(h: &H, name: &str) -> bool {
    let menu = h.get_by_label("Menu preview");
    menu.query_by_label(name).is_some()
}

fn is_off(h: &H, name: &str) -> bool {
    h.get_by_label(name).accesskit_node().is_disabled()
}

fn has_focus(node: &egui_kittest::Node) -> bool {
    node.accesskit_node().is_focused()
}

/// Replaces the text of the field `name`.
fn write(h: &mut H, name: &str, text: &str) {
    h.get_by_label(name).focus();
    h.run();
    h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, Key::A);
    h.step();
    h.get_by_label(name).type_text(text);
    h.step();
}

const ALL: [(&str, Target); 20] = [
    ("File", Target::File),
    ("Folder", Target::Dir),
    ("Folder background", Target::Back(BackOf::Dir)),
    ("Drive (fixed)", Target::Drive(DriveKind::Fixed)),
    ("Drive (USB)", Target::Drive(DriveKind::Usb)),
    ("Drive (DVD)", Target::Drive(DriveKind::Dvd)),
    ("Drive (virtual)", Target::Drive(DriveKind::Vhd)),
    ("Drive (removable)", Target::Drive(DriveKind::Removable)),
    ("Drive (network)", Target::Drive(DriveKind::Remote)),
    ("Drive background", Target::Back(BackOf::Drive)),
    ("Desktop", Target::Back(BackOf::Desktop)),
    ("Desktop icon area", Target::Desktop),
    ("Taskbar", Target::Taskbar),
    ("Recycle bin", Target::RecycleBin),
    ("This PC", Target::Computer),
    ("Special folder", Target::Namespace),
    ("Special folder background", Target::Back(BackOf::Namespace)),
    ("Start", Target::Start),
    ("Title bar", Target::TitleBar),
    ("Text box", Target::Edit),
];

#[test]
fn every_setting_of_a_situation_is_there() {
    let (_td, mut h) = wide();
    for (name, target) in ALL {
        click_in_list(&mut h, PLACES, name);
        assert_eq!(now(&h).target, target, "{name}");
        assert_eq!(chosen(&h, PLACES), [name]);
        // Its menu is there at once.
        assert!(in_menu(&h, "always"), "{name}");
    }
    click_in_list(&mut h, PLACES, "File");
    type Has = fn(&Keys) -> bool;
    let keys: [(&str, Has); 6] = [
        ("Shift", |k| k.shift),
        ("Ctrl", |k| k.ctrl),
        ("Alt", |k| k.alt),
        ("Win", |k| k.win),
        ("Left button", |k| k.lbutton),
        ("Right button", |k| !k.rbutton),
    ];
    for (name, has) in keys {
        assert!(!has(&now(&h).keys), "{name}");
        click(&mut h, name);
        assert!(has(&now(&h).keys), "{name}");
    }
    assert!(in_menu(&h, "held"));
    assert!(!in_menu(&h, "dark one"));
    click(&mut h, "Light theme");
    assert!(now(&h).dark && in_menu(&h, "dark one"));
    click(&mut h, "Check on disk");
    assert!(now(&h).use_real_paths);
    click(&mut h, "Windows");
    click(&mut h, "Windows 10");
    assert_eq!(now(&h).windows_build, 19045);
    h.get_by_label(COUNT).focus();
    h.run();
    write(&mut h, COUNT, "2");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(now(&h).sel_count(), 2);
    assert!(in_menu(&h, "many"));
    click(&mut h, "Behind the menu");
    click(&mut h, "Dark");
    let backdrop = h.get_by_label("Behind the menu").accesskit_node().value();
    assert_eq!(backdrop.as_deref(), Some("Dark"));
    for name in ["Image…", "Save as…"] {
        h.get_by_label(name);
    }
    assert_eq!(title(&h), "File, not saved");
}

#[test]
fn the_button_opens_it_and_goes_back() {
    let (_td, mut h) = start(vec2(1280.0, 800.0));
    let toggled = |h: &H| {
        let bar = h.get_by_label("Top bar");
        let button = bar.get_by_label_contains("Right-click on: ");
        button.accesskit_node().toggled() == Some(Toggled::True)
    };
    open(&mut h);
    assert!(is_open(&h) && toggled(&h));
    assert!(h.query_by_label("Columns").is_none());
    open(&mut h);
    assert!(!is_open(&h) && !toggled(&h));
    for way in ["Back", "Esc"] {
        open(&mut h);
        match way {
            "Back" => h.get_by_label("Back").click(),
            _ => h.key_press(Key::Escape),
        }
        h.run();
        assert!(!is_open(&h), "{way}");
        h.get_by_label("Columns");
        let bar = h.get_by_label("Top bar");
        let button = bar.get_by_label_contains("Right-click on: ");
        assert!(has_focus(&button), "{way}");
    }
}

/// The page opens with the keyboard at the chosen place.
#[test]
fn the_arrows_go_through_the_places() {
    let (_td, mut h) = wide();
    let list = h.get_by_role_and_label(Role::ListBox, PLACES);
    let file = list.get_by_role_and_label(Role::ListBoxOption, "File");
    assert!(has_focus(&file));
    for (key, name) in [
        (Key::ArrowDown, "Folder"),
        (Key::ArrowDown, "Folder background"),
        (Key::End, "Special folder background"),
        (Key::Home, "File"),
    ] {
        h.key_press(key);
        h.run();
        assert_eq!(chosen(&h, PLACES), [name]);
    }
    assert_eq!(title(&h), "File");
}

#[test]
fn the_menu_is_only_looked_at() {
    let (_td, mut h) = wide();
    let menu = h.get_by_label("Menu preview");
    menu.get_by_label("always").click();
    h.run();
    assert!(h.state_mut().current_entry().is_none());
    assert!(is_open(&h));
}

#[test]
fn what_the_build_has_to_say_is_below_the_menu() {
    let (_td, mut h) = wide();
    assert!(h.state().preview().notes.is_empty());
    click_in_list(&mut h, PLACES, "This PC");
    let notes = h.state().preview().notes.clone();
    let note = "no Windows items are known for target Computer";
    assert_eq!(notes, [note]);
    let below = h.get_by_label(note).rect().min.y;
    let menu = h.get_by_label("Menu preview").get_by_label("always").rect();
    assert!(below > menu.max.y);
}

#[test]
fn the_bar_and_the_page_have_the_same_settings() {
    let (_td, mut h) = wide();
    for name in ["Ctrl", "Light theme", "Check on disk"] {
        click(&mut h, name);
    }
    click(&mut h, "Shift");
    let before = now(&h);
    open_tab(&mut h, Tab::Preview);
    let bar = |h: &mut H, name: &str| {
        let bar = h.get_by_label("Situation bar");
        bar.get_by_role_and_label(Role::Button, name).click();
        h.run();
    };
    assert_eq!(now(&h), before, "closing keeps it");
    let shift = h.get_by_label("Situation bar").get_by_label("Shift held");
    assert_eq!(shift.accesskit_node().toggled(), Some(Toggled::True));
    // The bar changes what it has a button for, and nothing else.
    bar(&mut h, "Shift held");
    let mut wanted = before.clone();
    wanted.keys.shift = false;
    assert_eq!(now(&h), wanted);
    bar(&mut h, "Several selected");
    assert_eq!((now(&h).keys, now(&h).dark), (wanted.keys, true));
    open(&mut h);
    let ctrl = h.get_by_label("Ctrl").accesskit_node().toggled();
    assert_eq!(ctrl, Some(Toggled::True));
    h.get_by_label("Path 2");
    // Several taken back in the bar is what it was, also from here.
    open_tab(&mut h, Tab::Preview);
    bar(&mut h, "Several selected");
    assert_eq!(now(&h), wanted);
}

#[test]
fn the_count_is_off_where_nothing_is_selected() {
    let (_td, mut h) = wide();
    for (place, why) in [
        (
            "Desktop",
            "Nothing is selected when the desktop is right-clicked",
        ),
        (
            "Taskbar",
            "Nothing is selected when the taskbar is right-clicked",
        ),
        ("Title bar", "Only for files, folders and drives"),
    ] {
        click_in_list(&mut h, PLACES, place);
        assert!(is_off(&h, COUNT), "{place}");
        h.get_by_label(why);
    }
    // There is no path then, either.
    assert!(is_off(&h, "Path") && is_off(&h, "Check on disk"));
    click_in_list(&mut h, PLACES, "Folder");
    assert!(!is_off(&h, COUNT) && !is_off(&h, "Path"));
}

#[test]
fn every_path_can_be_changed() {
    let (_td, mut h) = wide();
    click_in_list(&mut h, SAVED, "Old Windows");
    hold_refresh(&mut h);
    write(&mut h, "Path 3", "E:\\new");
    assert_eq!(now(&h).paths[2], "D:\\c", "still being typed");
    resume_refresh(&mut h);
    settle(&mut h);
    assert_eq!(now(&h).paths, ["C:\\a", "C:\\b", "E:\\new"]);
    // What is typed counts for the next change, and when the page closes.
    write(&mut h, "Path", "F:\\one");
    click(&mut h, "Shift");
    assert_eq!(now(&h).paths, ["F:\\one", "C:\\b", "E:\\new"]);
    assert!(now(&h).keys.shift);
    write(&mut h, "Path 2", "G:\\two");
    h.key_press(Key::Escape);
    h.run();
    assert!(!is_open(&h));
    assert_eq!(now(&h).paths, ["F:\\one", "G:\\two", "E:\\new"]);
}

/// Only looked at, a saved one stays as it is, whatever its values are.
#[test]
fn a_saved_one_is_chosen_as_it_is() {
    let (td, mut h) = wide();
    let list = h.state().preview().scenarios.clone();
    for name in ["Mine", "Old Windows"] {
        click_in_list(&mut h, SAVED, name);
        h.run();
        let saved = list.iter().find(|s| s.name == name).unwrap();
        assert_eq!(&now(&h), saved);
        assert_eq!(title(&h), name);
        assert_eq!(chosen(&h, SAVED), [name]);
        assert!(chosen(&h, PLACES).is_empty());
    }
    let windows = h.get_by_label("Windows").accesskit_node().value();
    assert_eq!(windows.as_deref(), Some("Build 14393"));
    // Changed, it is a copy, and there is a way back.
    click(&mut h, "Alt");
    assert_eq!(title(&h), "Old Windows, not saved");
    h.get_by_label("Old Windows, not saved");
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(title(&h), "Old Windows, not saved");
    open(&mut h);
    click(&mut h, "Return to 'Old Windows'");
    assert_eq!(title(&h), "Old Windows");
    assert!(!now(&h).keys.alt);
    assert!(h.query_by_label_contains("Return to").is_none());
    assert_eq!(h.state().preview().scenarios, list);
    assert_eq!(std::fs::read_to_string(saved_file(&td)).unwrap(), MINE);
}

#[test]
fn save_as_keeps_it() {
    let (td, mut h) = wide();
    click_in_list(&mut h, PLACES, "Folder");
    click(&mut h, "Ctrl");
    click(&mut h, "Save as…");
    let name = h.get_by_role_and_label(Role::TextInput, "Name");
    assert!(has_focus(&name));
    // Without a name it can't be.
    write(&mut h, "Name", " ");
    assert!(is_off(&h, "Save"));
    write(&mut h, "Name", "With Ctrl");
    h.run();
    click(&mut h, "Save");
    assert_eq!(title(&h), "With Ctrl");
    assert_eq!(chosen(&h, SAVED), ["With Ctrl"]);
    let mut again = App::new(Some(td.path().to_path_buf()), None);
    again.finish_work();
    let kept = again
        .preview()
        .scenarios
        .iter()
        .find(|s| s.name == "With Ctrl");
    assert_eq!(kept, Some(&now(&h)));
    assert!(now(&h).keys.ctrl && now(&h).target == Target::Dir);

    // One of that name is replaced only when that was said.
    click(&mut h, "Shift");
    click(&mut h, "Save as…");
    write(&mut h, "Name", "mine");
    h.key_press(Key::Enter);
    h.run();
    h.get_by_label_contains("'Mine' exists already");
    let mine = |h: &H| {
        let list = &h.state().preview().scenarios;
        list.iter().find(|s| s.name == "Mine").unwrap().clone()
    };
    assert_eq!(mine(&h).target, Target::File, "it asks first");
    // Esc takes only the question back.
    h.key_press(Key::Escape);
    h.run();
    assert!(is_open(&h) && h.query_by_label("Name").is_none());
    assert_eq!(title(&h), "With Ctrl, not saved");
    click(&mut h, "Save as…");
    write(&mut h, "Name", "mine");
    h.run();
    click(&mut h, "Save");
    click(&mut h, "Replace");
    assert_eq!(title(&h), "Mine");
    assert_eq!(mine(&h).target, Target::Dir);
    assert!(mine(&h).keys.shift && mine(&h).keys.ctrl);
}

#[test]
fn a_saved_one_can_be_deleted() {
    let (td, mut h) = wide();
    click_in_list(&mut h, PLACES, "File");
    assert!(h.query_by_role_and_label(Role::Button, "Delete").is_none());
    click_in_list(&mut h, SAVED, "Old Windows");
    let old = now(&h);
    h.get_by_role_and_label(Role::Button, "Delete").click();
    h.run();
    let text = std::fs::read_to_string(saved_file(&td)).unwrap();
    assert!(!text.contains("Old Windows") && text.contains("Mine"));
    let rows = list_rows(&h, SAVED);
    assert_eq!(
        rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(),
        ["Mine"]
    );
    // Its settings are still there, to be saved again.
    assert_eq!(title(&h), "Old Windows, not saved");
    assert_eq!(now(&h), old);
    click(&mut h, "Save as…");
    click(&mut h, "Save");
    assert_eq!(title(&h), "Old Windows");
    assert_eq!(list_rows(&h, SAVED).len(), 2);
}

#[test]
fn a_narrow_window_has_one_column_at_a_time() {
    for size in [vec2(899.0, 700.0), vec2(640.0, 400.0)] {
        let (_td, mut h) = start(size);
        open(&mut h);
        let at = |h: &H| {
            [
                h.query_by_role_and_label(Role::ListBox, PLACES).is_some(),
                h.query_by_label("Save as…").is_some(),
                h.query_by_label("Menu preview").is_some(),
            ]
        };
        assert_eq!(at(&h), [true, false, false]);
        click_in_list(&mut h, PLACES, "Folder");
        assert_eq!(at(&h), [false, true, false], "{size:?}");
        assert_eq!(title(&h), "Folder");
        click(&mut h, "See the menu");
        assert_eq!(at(&h), [false, false, true]);
        for wanted in [[false, true, false], [true, false, false]] {
            h.key_press(Key::Escape);
            h.run();
            assert_eq!(at(&h), wanted);
        }
        // The keyboard goes with it: Enter on the row it is at.
        h.key_press(Key::Enter);
        h.run();
        assert_eq!(at(&h), [false, true, false]);
        h.get_by_label("Back").click();
        h.run();
        h.get_by_label("Back").click();
        h.run();
        assert!(!is_open(&h));
    }
}

/// "Save scenario as…" was once cut off.
#[test]
fn the_buttons_are_in_sight() {
    for size in [
        vec2(1280.0, 800.0),
        vec2(900.0, 700.0),
        vec2(900.0, 400.0),
        vec2(640.0, 400.0),
    ] {
        let (_td, mut h) = start(size);
        open(&mut h);
        click_in_list(&mut h, SAVED, "Old Windows");
        let sees = |h: &H, name: &str| {
            let mut found = h.query_all_by_label(name);
            let button = |n: &egui_kittest::Node| n.accesskit_node().role() != Role::MenuItem;
            let r = found.find(button).unwrap().rect();
            let room = h.ctx.content_rect().with_max_y(status_top(h));
            assert!(room.contains_rect(r), "{name} {r:?} at {size:?}");
        };
        for name in ["Save as…", "Delete"] {
            sees(&h, name);
        }
        click(&mut h, "Win");
        for name in ["Save as…", "Return to 'Old Windows'"] {
            sees(&h, name);
        }
        click(&mut h, "Save as…");
        for name in ["Name", "Save", "Cancel"] {
            sees(&h, name);
        }
        click(&mut h, "Save");
        for name in ["Replace", "Cancel"] {
            sees(&h, name);
        }
    }
}

/// The word is only in the name of the file.
#[test]
fn nothing_says_scenario() {
    let (_td, mut h) = wide();
    click(&mut h, "Save as…");
    assert!(h.query_by_label_contains("cenario").is_none());
    open_tab(&mut h, Tab::Preview);
    assert!(h.query_by_label_contains("cenario").is_none());
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), "").unwrap();
    std::fs::create_dir(td.path().join(".nss-editor")).unwrap();
    std::fs::write(saved_file(&td), "[[scenario]]\ntarget = 'file'\n").unwrap();
    let error = nss_eval::load_scenarios(td.path()).1.unwrap();
    assert!(error.contains("situation 1 has no name"), "{error}");
}

/// Presses "Save as…" and saves under `name`; the question, if there is one.
fn save_under(h: &mut H, name: &str) -> Option<String> {
    click(h, "Save as…");
    write(h, "Name", name);
    h.run();
    click(h, "Save");
    question(h)
}

fn question(h: &H) -> Option<String> {
    let node = h.query_by_label_contains("with these settings?")?;
    let node = node.accesskit_node();
    node.value().or_else(|| node.label())
}

fn saved_text(td: &tempfile::TempDir) -> String {
    std::fs::read_to_string(saved_file(td)).unwrap()
}

/// What is in the file counts, not what was loaded from it.
#[test]
fn save_as_asks_before_it_replaces_anything() {
    let (td, mut h) = wide();
    click(&mut h, "Ctrl");
    // Neither was there, or could be read, when the project was opened.
    let odd = "\n[[scenario]]\nname = 'Odd'\ntarget = 'future'\n";
    let text = format!("{MINE}{odd}\n[[scenario]]\nname = 'Newcomer'\ntarget = 'dir'\n");
    std::fs::write(saved_file(&td), &text).unwrap();
    for (name, says) in [
        ("odd", "'Odd' is saved, but can't be read"),
        ("newcomer", "'Newcomer' exists already"),
        ("mine", "'Mine' exists already"),
        ("file", "'File' is one of the app's own"),
    ] {
        let asked = save_under(&mut h, name).expect(name);
        assert!(asked.starts_with(says), "{asked}");
        assert_eq!(saved_text(&td), text, "{name}");
        click(&mut h, "Cancel");
    }
    // Something else is there now than what was asked about.
    save_under(&mut h, "later");
    assert_eq!(title(&h), "later");
    click(&mut h, "Alt");
    save_under(&mut h, "later").unwrap();
    let text = saved_text(&td).replace("target = \"file\"", "target = \"future\"");
    assert!(text.contains("future\""), "{text}");
    std::fs::write(saved_file(&td), &text).unwrap();
    click(&mut h, "Replace");
    assert!(question(&h).unwrap().contains("can't be read"));
    assert_eq!(saved_text(&td), text);
    click(&mut h, "Replace");
    assert_eq!((question(&h), title(&h).as_str()), (None, "later"));

    save_under(&mut h, "odd").unwrap();
    click(&mut h, "Replace");
    assert_eq!(title(&h), "Odd");
    assert!(!saved_text(&td).contains("name = 'Odd'"));
    assert!(saved_text(&td).starts_with(MINE));
}

/// A changed "File" isn't meant to take the place of the app's own.
#[test]
fn the_name_to_save_under_is_free() {
    let (td, mut h) = wide();
    let offered = |h: &mut H| {
        click(h, "Save as…");
        let name = h.get_by_role_and_label(Role::TextInput, "Name");
        name.accesskit_node().value().unwrap()
    };
    click(&mut h, "Ctrl");
    assert_eq!(offered(&mut h), "File 2");
    click(&mut h, "Save");
    assert_eq!(question(&h), None);
    assert_eq!(title(&h), "File 2");
    // As the app's own again, and changed again.
    click(&mut h, "Ctrl");
    assert_eq!(title(&h), "File");
    click(&mut h, "Win");
    assert_eq!(offered(&mut h), "File 3");
    // A saved one is offered its own name.
    click(&mut h, "Cancel");
    click_in_list(&mut h, SAVED, "Mine");
    click(&mut h, "Win");
    assert_eq!(offered(&mut h), "Mine");
    assert!(saved_text(&td).starts_with(MINE));
}

const OWN: [&str; 3] = ["C:\\a", "C:\\b", "D:\\c"];

fn type_count(h: &mut H, digits: &str) {
    h.get_by_label(COUNT).focus();
    h.run();
    h.key_press_modifiers(eframe::egui::Modifiers::COMMAND, Key::A);
    h.run();
    for digit in digits.chars() {
        h.get_by_label(COUNT).type_text(&digit.to_string());
        h.run();
    }
}

/// On the way to "12" there is a "1".
#[test]
fn typing_a_count_keeps_the_paths() {
    let (_td, mut h) = wide();
    click_in_list(&mut h, SAVED, "Old Windows");
    type_count(&mut h, "12");
    assert_eq!(now(&h).paths, OWN, "still being typed");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(now(&h).paths.len(), 12);
    assert_eq!(now(&h).paths[..3], OWN);
    // Fewer, and more again, also after something else was changed.
    type_count(&mut h, "1");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(now(&h).paths, OWN[..1]);
    click(&mut h, "Shift");
    write(&mut h, "Path", "E:\\new");
    settle(&mut h);
    click(&mut h, "Check on disk");
    // The end of the edit is also a click elsewhere, and going back.
    type_count(&mut h, "3");
    click(&mut h, "Alt");
    assert_eq!(now(&h).paths, ["E:\\new", "C:\\b", "D:\\c"]);
    assert!(now(&h).keys.alt);
    type_count(&mut h, "2");
    h.get_by_label("Back").click();
    h.run();
    assert_eq!(now(&h).paths, ["E:\\new", "C:\\b"]);
}

#[test]
fn stepping_and_dragging_the_count_keep_the_paths() {
    let (_td, mut h) = wide();
    click_in_list(&mut h, SAVED, "Old Windows");
    h.get_by_label(COUNT).focus();
    h.run();
    for (key, count) in [
        (Key::ArrowDown, 2),
        (Key::ArrowDown, 1),
        (Key::ArrowUp, 2),
        (Key::ArrowUp, 3),
        (Key::ArrowUp, 4),
    ] {
        h.key_press(key);
        h.run();
        let paths = now(&h).paths;
        assert_eq!(paths.len(), count);
        assert_eq!(paths[..count.min(3)], OWN[..count.min(3)]);
    }
    h.key_press(Key::Tab);
    h.run();
    let at = h.get_by_label(COUNT).rect().center();
    h.drag_at(at);
    h.run();
    for (x, count) in [(-40.0, 1), (0.0, 4), (8.0, 12)] {
        h.hover_at(at + vec2(x, 0.0));
        h.run();
        let paths = now(&h).paths;
        assert!(paths.len().abs_diff(count) <= 2, "{x}: {paths:?}");
        assert_eq!(paths[..paths.len().min(3)], OWN[..paths.len().min(3)]);
    }
    h.drop_at(at);
    h.run();
    assert!(now(&h).paths.starts_with(&OWN.map(String::from)));
}

/// What the page cut off is back with the bar's button, too.
#[test]
fn the_bar_and_the_page_remember_the_same_paths() {
    let (_td, mut h) = wide();
    click_in_list(&mut h, SAVED, "Old Windows");
    let old = now(&h);
    type_count(&mut h, "1");
    h.key_press(Key::Enter);
    h.run();
    open_tab(&mut h, Tab::Preview);
    let press = |h: &mut H| {
        let bar = h.get_by_label("Situation bar");
        bar.get_by_role_and_label(Role::Button, "Several selected")
            .click();
        h.run();
    };
    press(&mut h);
    assert_eq!(now(&h), old);
    press(&mut h);
    assert_eq!(now(&h).paths, OWN[..1]);
    open(&mut h);
    type_count(&mut h, "2");
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(now(&h).paths, OWN[..2]);
}

/// The top bar cuts the name off, not that it isn't saved.
#[test]
fn not_saved_is_in_sight_at_every_width() {
    let long = "A situation with quite a long name for a bar";
    for width in [1280.0, 900.0, 640.0, 480.0] {
        let (td, _) = start(vec2(width, 800.0));
        std::fs::write(saved_file(&td), MINE.replace("Mine", long)).unwrap();
        let app = App::new(Some(td.path().to_path_buf()), None);
        let mut h = harness_on(app, Tab::Menu);
        h.set_size(vec2(width, 800.0));
        assert!(h.state_mut().set_scenario(long));
        h.run();
        for (key, end) in [(false, "…"), (true, "…, not saved")] {
            if key {
                open_tab(&mut h, Tab::Preview);
                h.get_by_label("Situation bar")
                    .get_by_label("Shift held")
                    .click();
                h.run();
            }
            let whole = format!("Right-click on: {}", h.state().preview().scenario().name);
            let whole = whole + if key { ", not saved" } else { "" };
            let at = {
                let bar = h.get_by_label("Top bar");
                bar.get_by_role_and_label(Role::Button, &whole).rect()
            };
            assert!(at.max.x < width);
            let shapes = h.output().shapes.iter();
            let drawn: Vec<String> = shapes
                .filter_map(|s| match &s.shape {
                    eframe::egui::Shape::Text(t) if at.contains(t.pos) => {
                        assert!(t.pos.x + t.galley.size().x <= at.max.x, "{width}");
                        let rows = t.galley.rows.iter();
                        Some(rows.map(|r| r.text()).collect::<String>())
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(drawn.len(), 1, "{drawn:?}");
            assert!(drawn[0].ends_with(end), "{width}: {drawn:?}");
            assert!(
                drawn[0].starts_with("Right-click on: A"),
                "{width}: {drawn:?}"
            );
            h.hover_at(at.center());
            h.run();
            assert!(h.query_all_by_label_contains(&whole).count() > 1, "tooltip");
            h.remove_cursor();
            h.run();
        }
    }
}

/// A row that couldn't be selected before is once it can be, but under the page.
#[test]
fn a_name_being_typed_stays_when_a_file_has_no_errors_any_more() {
    let (td, mut h) = start(vec2(1280.0, 800.0));
    let file = td.path().join("shell.nss");
    change_on_disk(&mut h, &file, &MENU.replacen(')', "", 1));
    settle(&mut h);
    column_row(&h, "always").click();
    h.run();
    assert!(h.state().selection().is_none());
    open(&mut h);
    click(&mut h, "Save as…");
    write(&mut h, "Name", "My own");
    change_on_disk(&mut h, &file, MENU);
    settle(&mut h);
    assert!(is_open(&h));
    let name = h.get_by_role_and_label(Role::TextInput, "Name");
    assert_eq!(name.value().as_deref(), Some("My own"));
    assert!(has_focus(&name));
}

/// In the smallest window the answers to "Replace it?" are in sight.
#[test]
fn the_answers_are_in_sight_in_the_smallest_window() {
    let (_td, mut h) = start(vec2(480.0, 320.0));
    assert!(h.state_mut().set_scenario("Mine"));
    h.run();
    open(&mut h);
    if h.query_by_label("Save as…").is_none() {
        click_in_list(&mut h, "Saved", "Mine");
    }
    h.get_by_label("Shift").scroll_to_me();
    h.run();
    for name in ["Shift", "Save as…", "Save"] {
        click(&mut h, name);
    }
    for name in ["Replace", "Cancel"] {
        let r = h.get_by_role_and_label(Role::Button, name).rect();
        assert!(r.max.y <= 288.0, "{name}: {r}");
    }
}

/// Else a folder with nothing but the situations would stand where the project was, and be taken for
/// it.
#[test]
fn a_renamed_project_folder_is_not_made_anew() {
    let (td, mut h) = wide();
    let root = td.path().to_path_buf();
    let away = root.with_extension("away");
    click_in_list(&mut h, SAVED, "Old Windows");
    std::fs::rename(&root, &away).unwrap();
    let not_there = format!("the folder {} is not there", root.display());
    h.get_by_role_and_label(Role::Button, "Delete").click();
    h.run();
    let deleted = (status_text(&h), root.exists());
    click(&mut h, "Save as…");
    write(&mut h, "Name", "New one");
    h.run();
    h.get_by_role_and_label(Role::Button, "Save").click();
    h.run();
    let saved = (status_text(&h), root.exists());
    // For the folder to be cleared away.
    let _ = std::fs::remove_dir_all(&root);
    std::fs::rename(&away, &root).unwrap();
    for (said, exists) in [deleted, saved] {
        assert!(said.contains(&not_there), "{said}");
        assert!(!exists, "{said}");
    }
}
