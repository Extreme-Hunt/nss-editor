//! The top bar: its tabs, what each remembers, and what moves into More in a narrow window.

mod common;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{self, Key, Modifiers, OutputCommand, Rect, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{App, Tab};
use nss_editor::config::{Look, load_settings, save_settings};
use nss_editor::install::{FoundBy, Install};
use std::path::Path;

const TEXT: &str = "item(title='one' cmd='a')\nitem(title='two' cmd='b' where=1+1)\n\
    item(titel='three' title='three')\nmodify(find='Cut' pos=bottom)\n$v = 1\n\
    theme { name = 'modern' }\nsettings { priority = 1 }\n";

/// `text` as a project's `shell.nss`, opened in `tab`.
fn start_with(text: &str, tab: Tab) -> (tempfile::TempDir, H) {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), text).unwrap();
    let app = App::new(Some(td.path().to_path_buf()), None);
    (td, harness_on(app, tab))
}

fn start(tab: Tab) -> (tempfile::TempDir, H) {
    start_with(TEXT, tab)
}

fn press(h: &mut H, modifiers: Modifiers, key: Key) {
    h.key_press_modifiers(modifiers, key);
    h.run();
}

fn click(h: &mut H, label: &str) {
    h.get_by_label(label).click();
    h.run();
}

fn row(h: &mut H, label: &str) {
    if h.state().tab() == Tab::Menu {
        column_row(h, label).click();
    } else {
        list_row(h, label).click();
    }
    h.run();
}

fn text(h: &H) -> String {
    let ws = h.state().workspace().unwrap();
    let file = ws.root().join("shell.nss");
    ws.doc(&file).unwrap().text().to_string()
}

/// The text of the selected entry; empty when there is none.
fn selected(h: &H) -> String {
    let range = h.state().selection().map(|s| s.range);
    range.map_or_else(String::new, |r| text(h)[r].to_string())
}

fn has_editor(h: &H) -> bool {
    h.query_by_role(Role::MultilineTextInput).is_some()
}

#[test]
fn it_starts_in_menu_and_a_click_opens_a_tab() {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), TEXT).unwrap();
    let mut h = harness_as_started(App::new(Some(td.path().to_path_buf()), None));
    assert_eq!(h.state().tab(), Tab::Menu);
    for tab in Tab::ALL {
        let name = |t: Tab| match t {
            Tab::Text => "Text, 1 problem",
            t => t.name(),
        };
        h.get_by_role_and_label(Role::Tab, name(tab)).click();
        h.run();
        assert_eq!(h.state().tab(), tab);
        for other in Tab::ALL {
            let node = h.get_by_role_and_label(Role::Tab, name(other));
            let on = node.accesskit_node().is_selected() == Some(true);
            assert_eq!(on, other == tab, "{other:?} in {tab:?}");
        }
    }
}

#[test]
fn each_tab_has_its_parts() {
    for (tab, list, form) in [
        (Tab::Menu, "Columns", true),
        (Tab::Preview, "Menu preview", true),
        (Tab::Rules, "Behind the menu", true),
        (Tab::Files, "Project", false),
        (Tab::Text, "Project files", true),
    ] {
        let (_td, h) = start(tab);
        assert!(h.query_all_by_label(list).count() > 0, "{tab:?}: {list}");
        assert_eq!(h.query_by_label("Details panel").is_some(), form, "{tab:?}");
        assert_eq!(h.query_by_label("Problems").is_some(), tab == Tab::Text);
        assert_eq!(has_editor(&h), tab == Tab::Text, "{tab:?}");
        assert_eq!(h.state().preview_rect().is_some(), tab == Tab::Preview);
    }
}

/// The rules, variables, images, theme and settings are divided over the tabs.
#[test]
fn each_tab_has_its_lists() {
    let (_td, mut h) = start(Tab::Menu);
    let rows = [
        "Rules",
        "Variables",
        "Images",
        "Cut",
        "Dark mode",
        "Priority",
    ];
    for (tab, has) in [
        (Tab::Rules, 0..4),
        (Tab::Theme, 4..5),
        (Tab::Settings, 5..6),
    ] {
        open_tab(&mut h, tab);
        for (i, row) in rows.iter().enumerate() {
            let shown = h.query_by_role_and_label(Role::ListBoxOption, row);
            assert_eq!(shown.is_some(), has.contains(&i), "{row} in {tab:?}");
        }
    }
}

#[test]
fn every_old_menu_command_is_reachable() {
    let (_td, mut h) = start(Tab::Menu);
    for (menu, items) in [
        (
            "File",
            &[
                "Open project…",
                "Open folder…",
                "Recent",
                "New project…",
                "Copy project…",
                "Open active project",
                "Export to folder…",
                "Export to zip…",
                "Save Ctrl+S",
                "Save all Ctrl+Shift+S",
            ][..],
        ),
        (
            "Edit",
            &[
                "Undo Ctrl+Z",
                "Redo Ctrl+Y",
                "Find… Ctrl+F",
                "Find in project… Ctrl+Shift+F",
                "Format document Shift+Alt+F",
                "Format all project files",
                "Format on save",
                "Indent",
                "Cut entry Ctrl+X",
                "Copy entry Ctrl+C",
                "Paste entry Ctrl+V",
                "Duplicate entry Ctrl+D",
                "Move up Alt+Up",
                "Move down Alt+Down",
                "Delete entry Del",
            ][..],
        ),
        (
            "Shell",
            &[
                "Switch back…",
                "Reload Shell…",
                "Check shell.log",
                "Install folder…",
            ][..],
        ),
        (
            "Zoom",
            &["Zoom in Ctrl++", "Zoom out Ctrl+-", "Reset zoom Ctrl+0"][..],
        ),
    ] {
        open_more(&mut h, &[menu]);
        for item in items {
            // A submenu's button has an arrow after its name.
            let found = h.query_all_by_label_contains(item).count();
            assert!(found > 0, "{menu}: {item}");
        }
        close_menus(&mut h);
    }
    open_more(&mut h, &[]);
    h.get_by_role_and_label(Role::CheckBox, "Same light or dark as Windows");
    h.get_by_label("Exit");
    close_menus(&mut h);
    h.get_by_label("Apply…");
    // The View menu's Variables and Images are lists of the Rules tab.
    for kind in ["Variables", "Images"] {
        open_kind(&mut h, kind);
        h.get_by_label(&format!("Add to {kind}"));
    }
}

#[test]
fn asking_for_text_opens_the_text_tab() {
    type Ask = fn(&mut H);
    let asks: [(&str, Tab, Ask); 7] = [
        ("a file", Tab::Files, |h| {
            show_file(h, "shell.nss");
            assert_eq!(h.state().tab(), Tab::Files, "only the button opens it");
            h.get_by_label("Open as text").click();
        }),
        ("Ctrl+F", Tab::Menu, |h| {
            h.key_press_modifiers(Modifiers::COMMAND, Key::F);
        }),
        ("a search result", Tab::Rules, |h| {
            press(h, Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::F);
            assert_eq!(
                h.state().tab(),
                Tab::Rules,
                "only the result opens the text"
            );
            h.get_by_role_and_label(Role::TextInput, "Find in the whole project")
                .type_text("two");
            h.run();
            for _ in 0..2 {
                press(h, Modifiers::NONE, Key::Enter);
            }
        }),
        ("a source link", Tab::Theme, |h| {
            show_key(h, "name");
            h.get_by_label("shell.nss:6").click();
        }),
        ("Edit in text", Tab::Menu, |h| {
            row(h, "four");
            h.get_all_by_label("Edit in text").next().unwrap().click();
        }),
        ("a variable", Tab::Rules, |h| {
            open_kind(h, "Variables");
            row(h, "$v");
            h.get_by_label("shell.nss:5").click();
        }),
        ("a problem", Tab::Text, |h| {
            h.get_by_label_contains("titel").click();
        }),
    ];
    let text = format!("{TEXT}item(title='four') {{ cmd='a' args='b', cmd='c' }}\n");
    for (name, tab, ask) in asks {
        let (_td, mut h) = start_with(&text, tab);
        ask(&mut h);
        h.run();
        assert_eq!(h.state().tab(), Tab::Text, "{name}");
        assert!(has_editor(&h), "{name}");
    }
}

#[test]
fn ctrl_e_goes_to_text_and_back() {
    for tab in [Tab::Menu, Tab::Theme, Tab::Files] {
        let (_td, mut h) = start(tab);
        press(&mut h, Modifiers::COMMAND, Key::E);
        assert_eq!(h.state().tab(), Tab::Text);
        // There is a text to show.
        assert!(active_text(&h).contains("title='one'"));
        press(&mut h, Modifiers::COMMAND, Key::E);
        assert_eq!(h.state().tab(), tab);
    }
}

#[test]
fn ctrl_1_to_7_open_the_tabs() {
    let (_td, mut h) = start(Tab::Text);
    let keys = [
        Key::Num1,
        Key::Num2,
        Key::Num3,
        Key::Num4,
        Key::Num5,
        Key::Num6,
        Key::Num7,
    ];
    for (tab, key) in Tab::ALL.into_iter().zip(keys) {
        press(&mut h, Modifiers::COMMAND, key);
        assert_eq!(h.state().tab(), tab);
    }
    // Not behind a dialog.
    type_in_editor(&mut h, "x");
    request_close(&mut h);
    h.run();
    press(&mut h, Modifiers::COMMAND, Key::Num1);
    assert_eq!(h.state().tab(), Tab::Text);
}

#[test]
fn without_a_project_only_what_makes_sense_is_on() {
    let mut h = harness_as_started(App::new(None, None));
    h.get_by_label("Open a project");
    let on = |h: &H, label: &str| !h.get_by_label(label).accesskit_node().is_disabled();
    for tab in Tab::ALL {
        assert!(!on(&h, tab.name()), "{tab:?}");
    }
    for label in ["Find", "Apply…"] {
        assert!(!on(&h, label), "{label}");
    }
    for label in ["No project", "Light mode", "More"] {
        assert!(on(&h, label), "{label}");
    }
    press(&mut h, Modifiers::COMMAND, Key::Num7);
    press(&mut h, Modifiers::COMMAND, Key::E);
    assert!(!has_editor(&h));
    h.get_by_label("Open a project");
}

#[test]
fn the_project_name_opens_other_projects() {
    let cfg = tempfile::tempdir().unwrap();
    let dirs = tempfile::tempdir().unwrap();
    let project = |name: &str| {
        let dir = dirs.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("shell.nss"), TEXT).unwrap();
        dir
    };
    let (first, second) = (project("First"), project("Second"));
    let config = Some(cfg.path().to_path_buf());
    App::new(Some(first.clone()), config.clone()).finish_work();
    let mut h = harness_as_started(App::new(Some(second), config));
    click(&mut h, "Project Second");
    h.get_by_label("Open folder…");
    h.get_by_label("New project…");
    click_in_list(&mut h, "Recent", "First");
    h.get_by_role_and_label(Role::Button, "Open").click();
    common::wait(&mut h);
    assert_eq!(h.state().workspace().unwrap().root(), first);
    h.get_by_label("Project First");
}

#[test]
fn save_shows_only_while_something_is_unsaved() {
    let (td, mut h) = project(&[
        ("shell.nss", b"import 'a.nss'\nitem(title='one')\n"),
        ("a.nss", b"item(title='two')\n"),
    ]);
    let saves = |h: &H| h.query_all_by_label_contains("unsaved file").count();
    assert_eq!(saves(&h), 0);
    open_in_tree(&mut h, "shell.nss");
    type_in_editor(&mut h, "//");
    h.get_by_label("Save 1 unsaved file");
    open_in_tree(&mut h, "a.nss");
    type_in_editor(&mut h, "//");
    // It saves all of them.
    click(&mut h, "Save 2 unsaved files");
    assert_eq!(saves(&h), 0);
    for file in ["shell.nss", "a.nss"] {
        let saved = std::fs::read_to_string(td.path().join(file)).unwrap();
        assert!(saved.contains("//"), "{file}: {saved}");
    }
}

#[test]
fn the_text_tab_counts_problems() {
    let (_td, mut h) = start(Tab::Menu);
    let tab = |h: &H, name: &str| h.query_by_role_and_label(Role::Tab, name).is_some();
    assert!(tab(&h, "Text, 1 problem"));
    let file = h.state().workspace().unwrap().root().join("shell.nss");
    change_on_disk(&mut h, &file, "item(titel='a')\nitem(titel='b')\n");
    settle(&mut h);
    let problems = h.state().workspace().unwrap().diagnostics().len();
    assert!(problems > 1);
    assert!(tab(&h, &format!("Text, {problems} problems")));
    change_on_disk(&mut h, &file, "item(title='a')\n");
    settle(&mut h);
    assert!(tab(&h, "Text"));
}

fn install_at(dir: &Path, config_override: Option<&Path>) -> Install {
    Install {
        dir: dir.to_path_buf(),
        found_by: FoundBy::Manual,
        config_override: config_override.map(Path::to_path_buf),
    }
}

/// The bar has the short text; its name and tooltip are the whole sentence.
#[test]
fn live_and_apply_are_in_the_top_bar() {
    let (td, mut h) = start(Tab::Menu);
    let inst = tempfile::tempdir().unwrap();
    let bar = h.get_by_label("Top bar");
    assert!(bar.query_by_label_contains("ive").is_none(), "no install");
    let not_live = install_at(inst.path(), None);
    let live = install_at(inst.path(), Some(&td.path().join("shell.nss")));
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut cases = vec![
        (not_live.clone(), "Not live: Apply to use it"),
        (live, "Live: saving is enough"),
    ];
    #[cfg(windows)]
    let linked = tempfile::tempdir().unwrap();
    #[cfg(windows)]
    {
        // `shell.nss` leads into the project, but not to its file.
        std::fs::create_dir(td.path().join("imports")).unwrap();
        let link = linked.path().join("shell.nss");
        assert!(make_junction(&td.path().join("imports"), &link));
        let except = "Live, except imports and shell.nss: Apply links them";
        cases.push((install_at(linked.path(), None), except));
    }
    for (install, sentence) in cases {
        h.state_mut().set_install(Some(install));
        h.run();
        let node = h.get_by_label("Top bar").get_by_label(sentence);
        node.hover();
        h.run();
        let tip = h.query_all_by_label_contains(sentence).count();
        assert!(tip > 1, "the tooltip has {sentence:?}");
        h.remove_cursor();
        h.run();
    }
    // Apply is on for the install the helper finds.
    let off = |h: &H| h.get_by_label("Apply…").accesskit_node().is_disabled();
    assert!(off(&h));
    let found = not_live.clone();
    let app = App::new(Some(td.path().to_path_buf()), None)
        .with_helper_detector(move || Some(found.clone()))
        .with_install(Some(not_live));
    let mut h = harness_on(app, Tab::Rules);
    assert!(!off(&h));
    click(&mut h, "Apply…");
    assert!(h.query_by_label("Cancel").is_some(), "the Apply dialog");
}

/// What can be pressed or read in the top bar, by name.
fn bar_parts(h: &H) -> Vec<(String, Rect)> {
    h.get_by_label("Top bar")
        .children_recursive()
        .filter_map(|n| {
            let node = n.accesskit_node();
            // Not the text drawn in a label, which has a node of its own.
            if node.role() == Role::TextRun {
                return None;
            }
            let name = node.label().or_else(|| node.value())?;
            Some((name, n.rect()))
        })
        .collect()
}

#[test]
fn the_top_bar_fits() {
    let td = tempfile::tempdir().unwrap();
    let root = td
        .path()
        .join("A project with quite a long name for a folder");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("shell.nss"), TEXT).unwrap();
    let inst = tempfile::tempdir().unwrap();
    let install = install_at(inst.path(), None);
    bar_fits(&root, &install, &["shell.nss"], ["Not live", "Save 1 "]);
}

/// The same with numbers of two digits.
#[cfg(windows)]
#[test]
fn a_crowded_top_bar_fits() {
    let td = tempfile::tempdir().unwrap();
    let root = td
        .path()
        .join("A project with quite a long name for a folder");
    let files: Vec<String> = (10..21).map(|i| format!("part{i}/a.nss")).collect();
    let mut text = TEXT.to_string();
    for file in &files {
        std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        std::fs::write(root.join(file), "item(titel='x' title='x')\n").unwrap();
        text.push_str(&format!("import '{file}'\n"));
    }
    std::fs::write(root.join("shell.nss"), text).unwrap();
    // `shell.nss` leads into the project, but not to its file; the folders have no link.
    let inst = tempfile::tempdir().unwrap();
    let link = inst.path().join("shell.nss");
    assert!(make_junction(&root.join("part10"), &link));
    let install = install_at(inst.path(), None);
    let app = App::new(Some(root.clone()), None).with_install(Some(install.clone()));
    let h = harness_on(app, Tab::Menu);
    h.get_by_role_and_label(Role::Tab, "Text, 12 problems");
    let bar = h.get_by_label("Top bar");
    // Drawn as "Live, except 12"; its name is the sentence.
    bar.get_by_label_contains("and 9 more: Apply links them");
    let files: Vec<&str> = files.iter().map(String::as_str).collect();
    bar_fits(&root, &install, &files, ["Live, except", "Save 11 "]);
}

/// Opens or closes the page of the situation.
fn click_bar(h: &mut H) {
    let bar = h.get_by_label("Top bar");
    bar.get_by_label_contains("Right-click on").click();
    h.run();
}

/// The bar of the project at `root` with `edited` unsaved, in every tab and at every width, also
/// for a changed situation: it has `texts` and its fixed parts, nothing is cut off or overlaps, and
/// the rest is in More.
fn bar_fits(root: &Path, install: &Install, edited: &[&str], texts: [&str; 2]) {
    let mut each = Vec::new();
    for width in [1280.0, 900.0, 640.0, 480.0] {
        for tab in Tab::ALL {
            each.extend([(width, tab, false), (width, tab, true)]);
        }
    }
    for (width, tab, is_changed) in each {
        let app = App::new(Some(root.to_path_buf()), None).with_install(Some(install.clone()));
        let mut h = harness_on(app, Tab::Text);
        h.set_size(vec2(width, 800.0));
        for file in edited {
            insert_at_start(&mut h, &root.join(file), "//");
        }
        settle(&mut h);
        assert!(h.state_mut().set_scenario("Folder background"));
        if is_changed {
            click_bar(&mut h);
            click_in_list(&mut h, "Right-click on", "Folder background");
            h.get_by_label("Shift").click();
            h.run();
            click_bar(&mut h);
        }
        open_tab(&mut h, tab);
        let what = format!("{width} {tab:?} {is_changed}");
        let mut parts = bar_parts(&h);
        parts.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
        for (name, r) in &parts {
            assert!(r.min.x >= 0.0 && r.max.x <= width, "{what}: {name} {r:?}");
        }
        for pair in parts.windows(2) {
            let [(a, ra), (b, rb)] = pair else { continue };
            assert!(ra.max.x <= rb.min.x + 0.5, "{what}: {a} and {b} overlap");
        }
        let bar: Vec<&str> = parts.iter().map(|(n, _)| n.as_str()).collect();
        let has = |start: &str| bar.iter().any(|n| n.starts_with(start));
        for always in [
            tab.name(),
            "Right-click on",
            texts[0],
            texts[1],
            "Apply",
            "More",
        ] {
            // In the smallest window Apply says whether the project is live.
            let by_apply = always == texts[0] && width < 640.0;
            assert!(has(always) || by_apply, "{what}: {always} in {bar:?}");
        }
        // The least used go first, and what is not in the bar is in More.
        let look = if has("Dark mode") || has("Light mode") {
            ""
        } else {
            "mode"
        };
        let mut moved: Vec<&str> = Tab::ALL
            .iter()
            .map(|t| t.name())
            .chain(["Find"])
            .filter(|n| !has(n))
            .collect();
        if width == 1280.0 {
            assert!(moved.is_empty() && look.is_empty(), "{what}: {moved:?}");
        }
        if moved.iter().any(|n| *n != "Find") {
            assert!(
                moved.contains(&"Find") && look == "mode",
                "{what}: {moved:?}"
            );
        }
        if look == "mode" {
            moved.push(look);
        }
        let window = h.ctx.content_rect();
        open_more(&mut h, &[]);
        for name in moved {
            let item = h
                .query_all_by_label_contains(name)
                .find(|n| n.rect().min.y > 50.0)
                .unwrap_or_else(|| panic!("{what}: {name} in More"));
            assert!(window.contains_rect(item.rect()), "{what}: {name}");
        }
    }
}

/// Where the bar has no room for it, Apply says whether the project is live.
#[test]
fn apply_says_what_the_bar_has_no_room_for() {
    let (td, _) = start(Tab::Menu);
    let inst = tempfile::tempdir().unwrap();
    let install = install_at(inst.path(), None);
    let app = App::new(Some(td.path().to_path_buf()), None).with_install(Some(install));
    let mut h = harness_on(app, Tab::Text);
    h.set_size(vec2(480.0, 320.0));
    insert_at_start(&mut h, &td.path().join("shell.nss"), "//");
    h.run();
    let bar = h.get_by_label("Top bar");
    let said = "Not live: Apply to use it";
    assert!(bar.query_by_label(said).is_none());
    let apply = bar.get_by_label("Apply…");
    assert_eq!(apply.accesskit_node().description().as_deref(), Some(said));
}

#[test]
fn what_moved_into_more_works_there() {
    let (_td, mut h) = start(Tab::Menu);
    h.set_size(vec2(640.0, 800.0));
    h.run();
    open_more(&mut h, &[]);
    let more = h.query_all_by_label_contains("Text").last().unwrap();
    more.click();
    h.run();
    assert_eq!(h.state().tab(), Tab::Text);
    // Now it is in the bar.
    h.get_by_role_and_label(Role::Tab, "Text, 1 problem");
    open_more(&mut h, &["Find"]);
    h.get_by_role_and_label(Role::TextInput, "Find in the whole project");
}

#[test]
fn each_tab_keeps_its_selection() {
    let (_td, mut h) = start(Tab::Menu);
    row(&mut h, "two, only sometimes");
    assert!(selected(&h).contains("'two'"));
    open_tab(&mut h, Tab::Rules);
    assert_eq!(selected(&h), "");
    row(&mut h, "Cut");
    assert!(selected(&h).starts_with("modify"));
    open_tab(&mut h, Tab::Theme);
    assert_eq!(selected(&h), "");
    show_key(&mut h, "name");
    assert_eq!(selected(&h), "name = 'modern'");
    open_tab(&mut h, Tab::Settings);
    assert_eq!(selected(&h), "");
    // Preview, Text and Menu share the entry.
    for tab in [Tab::Menu, Tab::Preview, Tab::Text] {
        open_tab(&mut h, tab);
        assert!(selected(&h).contains("'two'"), "{tab:?}");
        // The caret is at the open tab's selection.
        let at = TEXT.find("item(title='two'");
        assert_eq!(h.state().caret_byte(), at, "{tab:?}");
    }

    // An edit in one tab moves the others' along.
    open_tab(&mut h, Tab::Menu);
    row(&mut h, "one");
    press(&mut h, Modifiers::COMMAND, Key::D);
    assert_eq!(text(&h).matches("'one'").count(), 2);
    open_tab(&mut h, Tab::Rules);
    assert_eq!(selected(&h), "modify(find='Cut' pos=bottom)");
    open_tab(&mut h, Tab::Theme);
    assert_eq!(selected(&h), "name = 'modern'");
    // And one that took a tab's entry away leaves it with none.
    let file = h.state().workspace().unwrap().root().join("shell.nss");
    let whole = text(&h);
    let start = whole.find("modify").unwrap();
    let gone = start..whole.find("$v").unwrap();
    h.state_mut()
        .edit_file(&file, nss_editor::document::EditKind::Other, |_| {
            let at = |i: usize| rowan::TextSize::new(i as u32);
            vec![nss_model::edit::TextEdit {
                range: rowan::TextRange::new(at(gone.start), at(gone.end)),
                insert: String::new(),
            }]
        })
        .unwrap();
    open_tab(&mut h, Tab::Rules);
    assert_eq!(selected(&h), "");
}

/// Undo and the form act on the file of the open tab's selection.
#[test]
fn undo_is_for_the_open_tab() {
    let (_td, mut h) = project(&[
        ("shell.nss", b"import 'rules.nss'\nitem(title='one')\n"),
        ("rules.nss", b"modify(find='Cut' pos=bottom)\n"),
    ]);
    open_tab(&mut h, Tab::Menu);
    row(&mut h, "one");
    press(&mut h, Modifiers::COMMAND, Key::D);
    open_tab(&mut h, Tab::Rules);
    settle(&mut h);
    row(&mut h, "Cut");
    open_tab(&mut h, Tab::Menu);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(text(&h).matches("'one'").count(), 1);
}

/// An entry of another kind is shown where its kind is; one that went leaves the tab open.
#[test]
fn a_new_entry_opens_its_tab() {
    use nss_model::templates::NewEntry;
    let (_td, mut h) = start(Tab::Menu);
    for (kind, tab) in [
        (NewEntry::Modify, Tab::Rules),
        (NewEntry::Item, Tab::Menu),
        (NewEntry::Variable, Tab::Rules),
        (NewEntry::Menu, Tab::Menu),
    ] {
        h.state_mut().add_entry(kind);
        h.run();
        assert_eq!(h.state().tab(), tab, "{kind:?}");
        assert!(h.state().selection().is_some(), "{kind:?}");
    }
    // The text and the preview show the form of any entry.
    for tab in [Tab::Text, Tab::Preview] {
        open_tab(&mut h, tab);
        h.state_mut().add_entry(NewEntry::Modify);
        h.run();
        assert_eq!(h.state().tab(), tab);
    }
}

#[test]
fn deleting_the_last_rule_stays_in_rules() {
    let (_td, mut h) = start_with(
        "item(title='one')\nmodify(find='Cut' pos=bottom)\nitem(title='two')\n",
        Tab::Rules,
    );
    row(&mut h, "Cut");
    press(&mut h, Modifiers::NONE, Key::Delete);
    assert!(!text(&h).contains("modify"));
    assert_eq!(h.state().tab(), Tab::Rules);
    assert_eq!(selected(&h), "");
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert!(text(&h).contains("modify"));
    assert_eq!(h.state().tab(), Tab::Rules);
}

#[test]
fn the_situation_can_be_changed_from_every_tab() {
    let (_td, mut h) = start(Tab::Menu);
    let names: Vec<String> = h
        .state()
        .preview()
        .scenarios
        .iter()
        .map(|s| s.name.clone())
        .collect();
    // Each tab gets another one than the tab before.
    for (tab, name) in Tab::ALL.into_iter().zip(names.iter().rev().cycle()) {
        open_tab(&mut h, tab);
        h.get_by_label("Top bar")
            .get_by_label_contains("Right-click on: ")
            .click();
        h.run();
        click_in_list(&mut h, "Right-click on", name);
        // Esc is back in the tab.
        press(&mut h, Modifiers::NONE, Key::Escape);
        assert!(
            h.query_by_role_and_label(Role::ListBox, "Right-click on")
                .is_none()
        );
        assert_eq!(&h.state().preview().scenario().name, name, "{tab:?}");
        let button = format!("Right-click on: {name}");
        h.get_by_label("Top bar").get_by_label(&button);
        assert_eq!(h.state().tab(), tab);
    }
}

#[test]
fn half_typed_text_survives_a_tab_switch() {
    let (_td, mut h) = start(Tab::Menu);
    row(&mut h, "two, only sometimes");
    let field = |h: &H| h.get_by_label("Only when value").accesskit_node().value();
    h.get_by_label("Only when value").focus();
    h.run();
    h.get_by_label("Only when value").type_text(" + (");
    h.run();
    let typed = field(&h).unwrap();
    assert!(typed.contains('('), "{typed}");
    assert!(!text(&h).contains("+ ("), "it is not complete");
    for tab in Tab::ALL.into_iter().filter(|t| *t != Tab::Files) {
        open_tab(&mut h, tab);
    }
    open_tab(&mut h, Tab::Files);
    // Undo is not for a field that is out of sight.
    press(&mut h, Modifiers::COMMAND, Key::Z);
    open_tab(&mut h, Tab::Menu);
    assert_eq!(field(&h).as_deref(), Some(typed.as_str()));
}

#[test]
fn entry_shortcuts_work_in_menu_and_preview() {
    let (_td, mut h) = start_with("item(title='one')\nitem(title='two')\n", Tab::Text);
    // The caret was in "one" when the text went out of sight.
    open_in_tree(&mut h, "shell.nss");
    h.get_by_role(Role::MultilineTextInput).focus();
    h.run();
    open_tab(&mut h, Tab::Menu);
    row(&mut h, "two");
    press(&mut h, Modifiers::COMMAND, Key::D);
    assert_eq!(text(&h).matches("'two'").count(), 2, "{}", text(&h));

    open_tab(&mut h, Tab::Preview);
    press(&mut h, Modifiers::ALT, Key::ArrowUp);
    press(&mut h, Modifiers::ALT, Key::ArrowUp);
    assert!(text(&h).find("'two'") < text(&h).find("'one'"));
    press(&mut h, Modifiers::NONE, Key::Delete);
    assert_eq!(text(&h).matches("'two'").count(), 1, "{}", text(&h));

    // Files shows no entry: nothing unseen is deleted there.
    open_tab(&mut h, Tab::Menu);
    row(&mut h, "one");
    open_tab(&mut h, Tab::Files);
    let before = text(&h);
    press(&mut h, Modifiers::NONE, Key::Delete);
    press(&mut h, Modifiers::COMMAND, Key::D);
    assert_eq!(text(&h), before);
}

/// Theme and Settings act on their own selection, not on the entry chosen in Menu.
#[test]
fn shortcuts_leave_the_other_tabs_entry_alone() {
    let (_td, mut h) = start(Tab::Menu);
    row(&mut h, "one");
    open_tab(&mut h, Tab::Theme);
    press(&mut h, Modifiers::NONE, Key::Delete);
    assert_eq!(text(&h), TEXT);
}

#[test]
fn the_button_picks_the_other_look() {
    let td = tempfile::tempdir().unwrap();
    let mut h = harness_as_started(App::new(None, Some(td.path().to_path_buf())));
    h.state_mut().set_look(Look::Light);
    h.run();
    click(&mut h, "Dark mode");
    assert_eq!(h.state().look(), Look::Dark);
    click(&mut h, "Light mode");
    assert_eq!(h.state().look(), Look::Light);
    assert_eq!(load_settings(td.path()).look, Look::Light);
    let same = "Same light or dark as Windows";
    open_more(&mut h, &[same]);
    assert_eq!(h.state().look(), Look::System);
    // Off again: what shows now stays.
    let dark = h.ctx.global_style().visuals.dark_mode;
    close_menus(&mut h);
    open_more(&mut h, &[same]);
    let now = if dark { Look::Dark } else { Look::Light };
    assert_eq!(h.state().look(), now);
}

#[test]
fn old_settings_files_still_load() {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(
        td.path().join("settings.json"),
        r#"{"install_dir":"C:\\Shell","look":"Dark","preview_pos":"Left","show_text":true,
            "format_on_save":true,"panel_sizes":{"inspector":300.0,"preview_left":420.0}}"#,
    )
    .unwrap();
    let mut settings = load_settings(td.path());
    assert_eq!(settings.look, Look::Dark);
    assert!(settings.format_on_save && settings.install_dir.is_some());
    let app = App::new(None, Some(td.path().to_path_buf()));
    assert_eq!(app.tab(), Tab::Menu);
    assert_eq!(app.look(), Look::Dark);
    settings.format_on_save = false;
    save_settings(td.path(), &settings).unwrap();
    assert_eq!(load_settings(td.path()), settings);
}

/// A click goes to the place of the entry, so it misses one that is cut off.
#[test]
fn a_long_menu_shows_its_last_entry() {
    let (_td, mut h) = start(Tab::Menu);
    row(&mut h, "one");
    open_more(&mut h, &["Edit"]);
    h.get_by_label("Delete entry Del").click();
    settle(&mut h);
    assert!(!text(&h).contains("'one'"));
}

fn active_name(h: &H) -> String {
    let file = h.state().active().unwrap().file_name().unwrap();
    file.to_string_lossy().into_owned()
}

/// Two files: the entries, and a theme with a rule.
fn two_files() -> (tempfile::TempDir, H) {
    project(&[
        ("shell.nss", b"import 'look.nss'\nitem(title='one')\n"),
        (
            "look.nss",
            b"theme { font.size = 12 }\nmodify(find='Cut' pos=bottom)\n",
        ),
    ])
}

/// A form edits the file its value is in, without a caret there: Undo and Save are for that file
/// until another is changed or something in another is chosen. Another tab alone changes nothing.
#[test]
fn undo_and_save_act_on_the_file_a_form_edited() {
    let (td, mut h) = two_files();
    let on_disk = |name: &str| std::fs::read_to_string(td.path().join(name)).unwrap();
    let theme = |h: &H| {
        let ws = h.state().workspace().unwrap();
        let doc = ws.doc(&ws.root().join("look.nss")).unwrap();
        doc.text().to_string()
    };
    open_tab(&mut h, Tab::Menu);
    row(&mut h, "one");
    open_tab(&mut h, Tab::Theme);
    let before = theme(&h);
    show_key(&mut h, "font.size");
    h.get_by_label("Details panel")
        .get_by_label("Clear Size")
        .click();
    settle(&mut h);
    let edited = theme(&h);
    assert_ne!(edited, before);
    assert_eq!(active_name(&h), "look.nss");

    open_tab(&mut h, Tab::Menu);
    assert_eq!(active_name(&h), "shell.nss");
    press(&mut h, Modifiers::COMMAND, Key::D);
    settle(&mut h);
    assert_eq!(text(&h).matches("'one'").count(), 2);

    open_tab(&mut h, Tab::Theme);
    press(&mut h, Modifiers::COMMAND, Key::S);
    assert_eq!(on_disk("look.nss"), before);
    assert_eq!(on_disk("shell.nss").matches("'one'").count(), 2);
    // A rule in the other file.
    open_tab(&mut h, Tab::Rules);
    row(&mut h, "Cut");
    press(&mut h, Modifiers::COMMAND, Key::S);
    assert_eq!(on_disk("look.nss"), edited);
    press(&mut h, Modifiers::COMMAND, Key::Z);
    assert_eq!(theme(&h), before);
    assert_eq!(text(&h).matches("'one'").count(), 2);
}

/// A file opened from the list has no caret yet.
#[test]
fn text_comes_back_with_its_file() {
    let (_td, mut h) = two_files();
    open_in_tree(&mut h, "shell.nss");
    open_tab(&mut h, Tab::Rules);
    row(&mut h, "Cut");
    assert_eq!(active_name(&h), "look.nss");
    open_tab(&mut h, Tab::Text);
    assert_eq!(active_name(&h), "shell.nss");
}

#[test]
fn a_closed_file_stays_closed() {
    let (_td, mut h) = two_files();
    open_in_tree(&mut h, "shell.nss");
    open_tab(&mut h, Tab::Rules);
    row(&mut h, "Cut");
    open_tab(&mut h, Tab::Text);
    click(&mut h, "Close look.nss");
    for _ in 0..2 {
        open_tab(&mut h, Tab::Rules);
        assert_eq!(active_name(&h), "shell.nss");
        open_tab(&mut h, Tab::Text);
        assert!(!has_tab(&h, "look.nss"));
    }
}

#[test]
fn another_project_opened_in_text_shows_its_text() {
    let (_td, mut h) = two_files();
    let other = tempfile::tempdir().unwrap();
    std::fs::write(other.path().join("shell.nss"), "item(title='other')\n").unwrap();
    common::open_project(&mut h, other.path());
    h.run();
    assert_eq!(h.state().tab(), Tab::Text);
    assert!(has_editor(&h));
    assert!(active_text(&h).contains("'other'"));
}

#[test]
fn only_parts_with_a_shortcut_have_a_tooltip() {
    let (_td, mut h) = start(Tab::Menu);
    for (part, tip) in [("Find", true), ("Light mode", false)] {
        h.get_by_label("Top bar").get_by_label(part).hover();
        h.run();
        let layers = h.ctx.memory(|m| m.areas().visible_layer_ids());
        let shown = layers.iter().any(|l| l.order == egui::Order::Tooltip);
        assert_eq!(shown, tip, "{part}");
        h.remove_cursor();
        h.run();
    }
}

/// Nothing leaves the app by itself: a page opens, when it is asked for.
#[test]
fn more_says_the_version_and_where_to_report_a_problem() {
    let (_td, mut h) = start(Tab::Menu);
    let version = concat!("NSS Editor ", env!("CARGO_PKG_VERSION"));
    let opened = |h: &H| {
        let commands = &h.output().platform_output.commands;
        let urls = commands.iter().filter_map(|c| match c {
            OutputCommand::OpenUrl(open) => Some(open.url.clone()),
            _ => None,
        });
        urls.collect::<Vec<_>>()
    };
    open_more(&mut h, &["Report a problem"]);
    h.get_by_label(version);
    h.get_by_label_contains("crash.log");
    h.get_by_label_contains("private");
    assert!(opened(&h).is_empty());
    h.get_by_label("Open the page for reports").click();
    let mut urls = Vec::new();
    for _ in 0..4 {
        h.step();
        urls.extend(opened(&h));
    }
    assert_eq!(urls, ["https://github.com/Extreme-Hunt/nss-editor/issues"]);
    assert!(h.query_by_label("Open the page for reports").is_none());
}
