//! The start screen, which is also the page to open another project from.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use common::*;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{Key, Vec2, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Tab};
use nss_editor::config::{load_recent, push_recent};
use nss_editor::install::{FoundBy, Install};

const FROM: &str = "Open a project";
const RECENT: &str = "Recent";
const PICTURE: &str = "Picture of the menu";
const WAITING: &str = "The menu is being read…";

fn folder(td: &tempfile::TempDir, name: &str) -> PathBuf {
    let dir = td.path().join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let title = name.rsplit('/').next().unwrap();
    let text = format!("item(title='entry of {title}')\n");
    std::fs::write(dir.join("shell.nss"), text).unwrap();
    dir
}

/// The config folder with "one" and "two" in its list, "two" the last opened.
struct Two {
    td: tempfile::TempDir,
    cfg: PathBuf,
    one: PathBuf,
    two: PathBuf,
}

fn two() -> Two {
    let td = tempfile::tempdir().unwrap();
    let cfg = td.path().join("cfg");
    let (one, two) = (folder(&td, "one"), folder(&td, "two"));
    push_recent(&cfg, &one).unwrap();
    push_recent(&cfg, &two).unwrap();
    Two { td, cfg, one, two }
}

/// The window without a project.
fn started(cfg: &Path) -> H {
    let mut h = harness_as_started(App::new(None, Some(cfg.to_path_buf())));
    h.set_size(vec2(1280.0, 800.0));
    h.run();
    h
}

fn root(h: &H) -> Option<PathBuf> {
    h.state().workspace().map(|ws| ws.root().to_path_buf())
}

fn chosen(h: &H, list: &str) -> Vec<String> {
    let list = h.get_by_role_and_label(Role::ListBox, list);
    list.query_all_by_role(Role::ListBoxOption)
        .map(|n| n.accesskit_node())
        .filter(|n| n.is_selected() == Some(true))
        .map(|n| n.label().unwrap())
        .collect()
}

/// Waits until the chosen project was read.
fn wait(h: &mut H) {
    for _ in 0..200 {
        h.run();
        if h.query_by_label(WAITING).is_none() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("still being read");
}

/// The entries in the picture.
fn picture(h: &H) -> Option<String> {
    let node = h.query_by_label(PICTURE)?;
    node.accesskit_node().data().description().map(String::from)
}

/// Every file and folder below `dir`, with its content and when it was written.
fn everything(dir: &Path) -> BTreeMap<PathBuf, (Vec<u8>, SystemTime)> {
    let mut out = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let meta = std::fs::metadata(&path).unwrap();
        let text = match meta.is_dir() {
            true => {
                out.append(&mut everything(&path));
                Vec::new()
            }
            false => std::fs::read(&path).unwrap(),
        };
        out.insert(path, (text, meta.modified().unwrap()));
    }
    out
}

fn install(dir: &Path, active: Option<&Path>) -> Install {
    Install {
        dir: dir.to_path_buf(),
        found_by: FoundBy::Manual,
        config_override: active.map(|p| p.join("shell.nss")),
    }
}

#[test]
fn start_shows_the_menu_of_the_chosen_project() {
    let t = two();
    let mut h = started(&t.cfg);
    assert_eq!(chosen(&h, FROM), [RECENT]);
    let rows = list_rows(&h, RECENT);
    let rows: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(rows, ["two", "one"]);
    // The last one is chosen, and only its menu is read.
    assert_eq!(chosen(&h, RECENT), ["two"]);
    wait(&mut h);
    let menu = picture(&h).unwrap();
    assert!(
        menu.contains("entry of two") && menu.contains("Properties"),
        "{menu}"
    );
    click_in_list(&mut h, RECENT, "one");
    // Not the menu of another project in the meantime.
    assert!(picture(&h).is_none_or(|p| p.contains("entry of one")));
    wait(&mut h);
    assert!(picture(&h).unwrap().contains("entry of one"));
    h.get_by_label(&t.one.to_string_lossy());
    h.get_by_role_and_label(Role::Button, "Open").click();
    common::wait(&mut h);
    assert_eq!(root(&h), Some(t.one));
}

/// One after the other, faster than they can be read: the last one's menu shows.
#[test]
fn the_last_chosen_project_wins() {
    let t = two();
    for i in 0..6 {
        push_recent(&t.cfg, &folder(&t.td, &format!("p{i}"))).unwrap();
    }
    let mut h = started(&t.cfg);
    h.get_by_role_and_label(Role::ListBox, RECENT)
        .get_by_role_and_label(Role::ListBoxOption, "p5")
        .focus();
    h.run();
    for _ in 0..5 {
        h.key_press(Key::ArrowDown);
        h.step();
        std::thread::sleep(Duration::from_millis(30));
    }
    wait(&mut h);
    assert_eq!(chosen(&h, RECENT), ["p0"]);
    assert!(picture(&h).unwrap().contains("entry of p0"));
    std::thread::sleep(Duration::from_millis(100));
    h.run();
    assert!(picture(&h).unwrap().contains("entry of p0"));
}

#[test]
fn choosing_does_not_open_or_change_it() {
    let t = two();
    // What opening would write: a temp file of an unfinished save goes then.
    let left = t.one.join(".shell.nss.1.1.nss-tmp");
    std::fs::write(&left, "x").unwrap();
    let old = SystemTime::now() - Duration::from_secs(3600);
    let file = std::fs::File::options().write(true).open(&left).unwrap();
    file.set_modified(old).unwrap();
    drop(file);
    let data = t.td.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let app = App::new(None, Some(t.cfg.clone())).with_data_dir(data);
    let mut h = harness_as_started(app);
    let before = everything(t.td.path());
    for name in ["one", "two", "one"] {
        click_in_list(&mut h, RECENT, name);
        wait(&mut h);
        assert!(picture(&h).is_some());
        assert_eq!(root(&h), None);
    }
    assert!(before == everything(t.td.path()), "something was written");
    // It isn't held open, either.
    let moved = t.one.with_extension("moved");
    std::fs::rename(&t.one, &moved).unwrap();
}

#[test]
fn a_missing_recent_project_says_so() {
    let t = two();
    std::fs::remove_dir_all(&t.two).unwrap();
    let mut h = started(&t.cfg);
    wait(&mut h);
    assert!(picture(&h).is_none());
    h.get_by_label("This folder can't be found.");
    let open = h.get_by_role_and_label(Role::Button, "Open");
    let open = open.accesskit_node();
    assert!(open.is_disabled());
    let why = open.data().description().map(String::from);
    assert_eq!(why.as_deref(), Some("This folder can't be found."));
    assert_eq!(load_recent(&t.cfg), [t.two.clone(), t.one.clone()]);
    h.get_by_label("Remove from the list").click();
    h.run();
    assert_eq!(load_recent(&t.cfg), std::slice::from_ref(&t.one));
    assert_eq!(chosen(&h, RECENT), ["one"]);
    wait(&mut h);
    assert!(picture(&h).unwrap().contains("entry of one"));
    // Removed from the list, it is still on the disk.
    h.get_by_label("Remove from the list").click();
    h.run();
    assert!(load_recent(&t.cfg).is_empty());
    assert!(t.one.join("shell.nss").is_file());
    h.get_by_label("A project is a folder with a shell.nss file.");
}

#[test]
fn a_project_that_cannot_be_read_says_why() {
    let t = two();
    std::fs::remove_file(t.two.join("shell.nss")).unwrap();
    std::fs::write(t.one.join("shell.nss"), [0xC3, 0x28]).unwrap();
    let mut h = started(&t.cfg);
    wait(&mut h);
    h.get_by_label("There is no shell.nss in this folder.");
    click_in_list(&mut h, RECENT, "one");
    wait(&mut h);
    h.get_by_label_contains("shell.nss can't be read: ");
    let open = h.get_by_role_and_label(Role::Button, "Open");
    assert!(open.accesskit_node().is_disabled());
    h.get_by_label("Remove from the list");
}

/// A double click and Enter say why, before they ask about unsaved changes.
#[test]
fn a_project_that_is_gone_is_not_opened_in_another_way() {
    let t = two();
    let mut h = harness_as_started(App::new(Some(t.two.clone()), Some(t.cfg.clone())));
    insert_at_start(&mut h, &t.two.join("shell.nss"), "//");
    std::fs::remove_dir_all(&t.one).unwrap();
    h.get_by_label("Project two").click();
    h.run();
    let list = h.get_by_role_and_label(Role::ListBox, RECENT);
    let row = list.get_by_role_and_label(Role::ListBoxOption, "one");
    let at = row.rect().center();
    for way in ["double click", "Enter"] {
        match way {
            "Enter" => {
                wait(&mut h);
                h.key_press(Key::Enter);
                common::wait(&mut h);
            }
            _ => {
                double_click(&mut h, at);
                common::wait(&mut h);
            }
        }
        assert!(h.query_by_label("Unsaved changes").is_none(), "{way}");
        assert_eq!(root(&h), Some(t.two.clone()));
        let status = status_text(&h);
        assert!(status.contains("This folder can't be found"), "{status}");
        h.get_by_label("Remove from the list");
        h.state_mut().set_look(nss_editor::config::Look::Dark);
    }
}

/// The open project under another path is the same.
#[test]
fn the_open_project_is_known_by_its_folder() {
    let t = two();
    let link = t.td.path().join("link");
    if !make_junction(&t.one, &link) {
        return;
    }
    push_recent(&t.cfg, &link).unwrap();
    let mut h = harness_as_started(App::new(Some(t.one.clone()), Some(t.cfg.clone())));
    h.get_by_label("Project one").click();
    h.run();
    for (name, is_open) in [("link", true), ("two", false), ("one", true)] {
        click_in_list(&mut h, RECENT, name);
        wait(&mut h);
        let says = h.query_by_label("This project is open").is_some();
        assert_eq!(says, is_open, "{name}");
    }
}

/// What was copied is said once the question about unsaved changes is answered, not beside it.
#[test]
fn a_copy_is_told_after_the_question() {
    let t = two();
    for (answer, opened) in [
        (None, true),
        (Some("Cancel"), false),
        (Some("Discard changes"), true),
    ] {
        let to = tempfile::tempdir().unwrap();
        let mut h = harness_as_started(App::new(Some(t.two.clone()), Some(t.cfg.clone())));
        if answer.is_some() {
            insert_at_start(&mut h, &t.two.join("shell.nss"), "//");
        }
        h.state_mut().copy_and_open(to.path());
        common::wait(&mut h);
        if let Some(answer) = answer {
            h.get_by_label("Unsaved changes");
            assert!(!status_text(&h).contains("Copied"), "{answer}");
            h.get_by_label(answer).click();
            common::wait(&mut h);
        }
        let status = status_text(&h);
        assert!(
            status.contains("to the new project"),
            "{answer:?}: {status}"
        );
        assert_eq!(root(&h) != Some(t.two.clone()), opened, "{answer:?}");
    }
}

#[test]
fn opening_asks_about_unsaved_changes() {
    let t = two();
    let mut h = harness_as_started(App::new(Some(t.two.clone()), Some(t.cfg.clone())));
    insert_at_start(&mut h, &t.two.join("shell.nss"), "//");
    h.get_by_label("Project two").click();
    h.run();
    click_in_list(&mut h, RECENT, "one");
    wait(&mut h);
    let open = |h: &mut H| {
        h.get_by_role_and_label(Role::Button, "Open").click();
        common::wait(h);
    };
    open(&mut h);
    h.get_by_label("Unsaved changes");
    h.get_by_label("Cancel").click();
    h.run();
    assert_eq!(root(&h), Some(t.two.clone()));
    // The page is as it was.
    assert_eq!(chosen(&h, RECENT), ["one"]);
    open(&mut h);
    h.get_by_label("Discard changes").click();
    common::wait(&mut h);
    assert_eq!(root(&h), Some(t.one));
    h.get_by_label("Columns");
}

#[test]
fn recent_projects_open_with_a_double_click_or_the_keyboard() {
    let t = two();
    let mut h = started(&t.cfg);
    // Nothing that needs a project is in the way.
    for panel in ["Columns", "Details panel"] {
        assert!(h.query_by_label(panel).is_none(), "{panel}");
    }
    let row = |h: &H, name: &str| {
        let list = h.get_by_role_and_label(Role::ListBox, RECENT);
        list.get_by_role_and_label(Role::ListBoxOption, name).rect()
    };
    let at = row(&h, "one").center();
    double_click(&mut h, at);
    common::wait(&mut h);
    assert_eq!(root(&h), Some(t.one));
    assert!(h.query_by_label("Columns").is_some());
    assert!(h.query_by_label(RECENT).is_none());

    let mut h = started(&t.cfg);
    h.get_by_role_and_label(Role::ListBox, RECENT)
        .get_by_role_and_label(Role::ListBoxOption, "one")
        .focus();
    h.run();
    h.key_press(Key::ArrowDown);
    h.run();
    assert_eq!(root(&h), None);
    h.key_press(Key::Enter);
    common::wait(&mut h);
    assert_eq!(root(&h), Some(t.two));
}

#[test]
fn it_is_a_page_when_a_project_is_open() {
    let t = two();
    let mut h = harness_as_started(App::new(Some(t.one.clone()), Some(t.cfg.clone())));
    let open = |h: &mut H| {
        h.get_by_label("Project one").click();
        h.run();
        h.get_by_role_and_label(Role::ListBox, RECENT);
    };
    open(&mut h);
    let button = h.get_by_label("Project one").accesskit_node().toggled();
    assert_eq!(button, Some(Toggled::True));
    h.key_press(Key::Escape);
    h.run();
    h.get_by_label("Columns");
    assert!(h.get_by_label("Project one").accesskit_node().is_focused());
    open_more(&mut h, &["File", "Open project…"]);
    // The open one is the last opened. There is nothing to open, so it goes back.
    assert_eq!(chosen(&h, RECENT), ["one"]);
    insert_at_start(&mut h, &t.one.join("shell.nss"), "//");
    h.get_by_role_and_label(Role::Button, "Open").click();
    common::wait(&mut h);
    h.get_by_label("Columns");
    assert!(h.query_by_label("Unsaved changes").is_none());
    assert_eq!(h.state().tab(), Tab::Menu);
}

#[test]
fn the_active_project_has_a_row() {
    let t = two();
    let inst = tempfile::tempdir().unwrap();
    let about = |h: &H| {
        let rows = list_rows(h, FROM);
        rows.into_iter()
            .find(|r| r.0 == "Active project")
            .unwrap()
            .1
    };
    let with = |found: Option<Install>| {
        let app = App::new(None, Some(t.cfg.clone())).with_install(found);
        harness_as_started(app)
    };
    let mut h = with(None);
    assert_eq!(about(&h), "No Shell install was found");
    click_in_list(&mut h, FROM, "Active project");
    assert!(h.query_by_role_and_label(Role::Button, "Open").is_none());
    let h = with(Some(install(inst.path(), None)));
    assert_eq!(about(&h), "Shell loads its own files now");

    let live = folder(&t.td, "live");
    let mut h = with(Some(install(inst.path(), Some(&live))));
    assert_eq!(about(&h), "The project Shell loads now");
    click_in_list(&mut h, FROM, "Active project");
    wait(&mut h);
    assert!(picture(&h).unwrap().contains("entry of live"));
    assert!(h.query_by_label("Remove from the list").is_none());
    h.get_by_role_and_label(Role::Button, "Open").click();
    common::wait(&mut h);
    assert_eq!(root(&h), Some(live));
}

/// The first start: the ways to begin, and no empty lists.
#[test]
fn without_projects_there_is_a_welcome() {
    for size in [vec2(1280.0, 800.0), vec2(640.0, 400.0), vec2(480.0, 320.0)] {
        let mut h = harness_as_started(App::new(None, None));
        h.set_size(size);
        h.run();
        h.get_by_label("Open a project");
        h.get_by_label("A project is a folder with a shell.nss file.");
        assert!(h.query_by_role(Role::ListBox).is_none());
        for name in ["Open folder…", "New project…"] {
            let r = h.get_by_role_and_label(Role::Button, name).rect();
            assert!(h.ctx.content_rect().contains_rect(r), "{name}");
        }
    }
}

/// A picture is of the project's own files: what else is in its folder is not read.
#[test]
fn the_rest_of_the_folder_does_not_matter() {
    let t = two();
    let text = "import 'a/in.nss'\nimport '../one/shell.nss'\nitem(title='here')\n";
    std::fs::write(t.two.join("shell.nss"), text).unwrap();
    std::fs::create_dir(t.two.join("a")).unwrap();
    std::fs::write(t.two.join("a/in.nss"), "item(title='imported')\n").unwrap();
    std::fs::write(t.two.join("a/other.nss"), [0xC3, 0x28]).unwrap();
    let mut h = started(&t.cfg);
    wait(&mut h);
    let menu = picture(&h).unwrap();
    assert!(menu.contains("here") && menu.contains("imported"), "{menu}");
    // As in the project itself, which has only what is in its folder.
    assert!(!menu.contains("entry of one"), "{menu}");
}

#[test]
fn a_narrow_window_has_one_column_at_a_time() {
    let t = two();
    for size in [vec2(899.0, 700.0), vec2(640.0, 400.0)] {
        let mut h = started(&t.cfg);
        h.set_size(size);
        h.run();
        let at = |h: &H| {
            [
                h.query_by_role_and_label(Role::ListBox, FROM).is_some(),
                h.query_by_role_and_label(Role::ListBox, RECENT).is_some(),
                h.query_by_role_and_label(Role::Button, "Open").is_some(),
            ]
        };
        assert_eq!(at(&h), [true, false, false], "{size:?}");
        assert!(h.query_by_label("Back").is_none(), "there is nowhere to go");
        for name in ["Open folder…", "New project…"] {
            h.get_by_role_and_label(Role::Button, name);
        }
        click_in_list(&mut h, FROM, RECENT);
        assert_eq!(at(&h), [false, true, false]);
        click_in_list(&mut h, RECENT, "one");
        assert_eq!(at(&h), [false, false, true]);
        wait(&mut h);
        assert!(picture(&h).is_some(), "{size:?}");
        for name in ["Open", "Remove from the list"] {
            let r = h.get_by_role_and_label(Role::Button, name).rect();
            let room = h.ctx.content_rect().with_max_y(status_top(&h));
            assert!(room.contains_rect(r), "{name} {size:?}");
        }
        h.key_press(Key::Escape);
        h.run();
        assert_eq!(at(&h), [false, true, false]);
        h.get_by_label("Back").click();
        h.run();
        assert_eq!(at(&h), [true, false, false]);
        assert_eq!(root(&h), None);
    }
}

fn is_in(h: &H, size: Vec2, name: &str) {
    let r = h.get_by_label(name).rect();
    let room = h.ctx.content_rect().with_max_y(status_top(h));
    assert!(room.contains_rect(r), "{name} {r:?} at {size:?}");
}

#[test]
fn without_an_install_the_active_project_is_off_and_everything_fits() {
    let td = tempfile::tempdir().unwrap();
    let cfg = td.path().join("cfg");
    let long = "a-really-long-folder-name-for-the-context-menu-configuration/and-another-long-one";
    for i in 0..10 {
        push_recent(&cfg, &folder(&td, &format!("{long}/p{i}"))).unwrap();
    }
    for size in [vec2(1280.0, 800.0), vec2(900.0, 700.0), vec2(900.0, 400.0)] {
        let mut h = started(&cfg);
        h.set_size(size);
        h.run();
        wait(&mut h);
        let rows = list_rows(&h, FROM);
        assert!(rows[1].1.starts_with("No Shell install"), "{rows:?}");
        for name in [
            "Open folder…",
            "New project…",
            "Open",
            "Remove from the list",
        ] {
            is_in(&h, size, name);
        }
        let list = h.get_by_role_and_label(Role::ListBox, RECENT);
        let row = list.get_by_role_and_label(Role::ListBoxOption, "p9").rect();
        let beside = h.get_by_role_and_label(Role::Button, "Open").rect();
        assert!(row.min.x > 0.0 && row.max.x < beside.min.x, "{row:?}");
    }
}

/// Whoever has Shell but no project begins with the menu Shell shows; without Shell it is said how
/// to get there.
#[test]
fn the_first_way_is_the_menu_one_has() {
    let td = tempfile::tempdir().unwrap();
    let inst = folder(&td, "inst");
    let name = "Start from Shell's current menu…";
    let with = |cfg: &str, found: Option<Install>| {
        let app = App::new(None, Some(td.path().join(cfg))).with_install(found);
        harness_as_started(app)
    };
    // The first start.
    let h = with("new", Some(install(&inst, None)));

    let above = |h: &H, a: &str, b: &str| {
        let y = |name: &str| h.get_by_role_and_label(Role::Button, name).rect().min;
        (y(a).y, y(a).x) < (y(b).y, y(b).x)
    };
    assert!(above(&h, name, "Open folder…"));
    h.get_by_label_contains("Shell keeps its own until you choose Apply");
    let h = with("new", None);
    assert!(h.query_by_role_and_label(Role::Button, name).is_none());
    h.get_by_label_contains("Install Nilesoft Shell, or choose its folder in More > Shell");
    // With projects from before.
    push_recent(&td.path().join("used"), &folder(&td, "one")).unwrap();
    let h = with("used", Some(install(&inst, None)));
    assert!(above(&h, name, "Open folder…"));
    // Shell loads a project: that is there to be opened.
    let h = with("used", Some(install(&inst, Some(&folder(&td, "live")))));
    assert!(h.query_by_role_and_label(Role::Button, name).is_none());
}

/// In the smallest window everything there is to choose can be scrolled to, whole.
#[test]
fn every_way_is_reached_in_the_smallest_window() {
    let t = two();
    let install = Install {
        dir: t.cfg.join("Shell"),
        found_by: FoundBy::Manual,
        config_override: None,
    };
    for cfg in [t.cfg.clone(), t.cfg.join("none yet")] {
        let app = App::new(None, Some(cfg)).with_install(Some(install.clone()));
        let mut h = harness_as_started(app);
        h.set_size(vec2(480.0, 320.0));
        h.run();
        for name in [
            "New project…",
            "Open folder…",
            "Start from Shell's current menu…",
        ] {
            h.get_by_role_and_label(Role::Button, name).scroll_to_me();
            h.run();
            let r = h.get_by_role_and_label(Role::Button, name).rect();
            // Between the bars.
            assert!(r.min.y >= 52.0 && r.max.y <= 288.0, "{name}: {r}");
            // One line for a name, two with what it is.
            assert!(r.width() > 80.0 && r.height() <= 52.0, "{name}: {r}");
        }
        // The keyboard brings it into sight, too.
        h.get_by_role_and_label(Role::Button, "New project…")
            .focus();
        h.run();
        let r = h.get_by_role_and_label(Role::Button, "New project…").rect();
        assert!(r.max.y <= 288.0, "{r}");
    }
}
