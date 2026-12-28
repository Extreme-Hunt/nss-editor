//! The Files tab: the project's files by folder, whether Shell uses each and through which
//! import, and what is in a file, also in one that nothing imports.
//!
//! Accessibility contract: the lists are "Project", "Files in folder" and "In this file"; what is
//! said of the chosen file is the group "File", its entry's form "Details panel".

mod common;

use common::*;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{self, Key, Modifiers, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::Tab;

const SHELL: &str = "import 'imports/theme.nss'\nimport 'imports/tools.nss'\n\
// import 'imports/off.nss'\nimport 'imports/gone.nss'\nitem(title='Own' cmd='a')\n";
const LOOSE: &str = "item(title='Loose' cmd='a')\nmenu(title='Box')\n{\n\titem(title='Inner' cmd='b')\n}\n\
modify(find='Cut' pos=top)\ntheme.border.size = 3\n";

fn start() -> (tempfile::TempDir, H) {
    let (td, mut h) = project(&[
        ("shell.nss", SHELL.as_bytes()),
        ("imports/theme.nss", b"theme\n{\n\tname = 'modern'\n}\n"),
        (
            "imports/tools.nss",
            b"menu(title='&Tools')\n{\n\titem(title='Edit' cmd='e')\n}\nitem(title='Zip' cmd='z')\n",
        ),
        ("imports/off.nss", b"remove(find='Cut')\n"),
        ("imports/loose.nss", LOOSE.as_bytes()),
        ("extra.nss", b""),
    ]);
    open_tab(&mut h, Tab::Files);
    (td, h)
}

fn text_of(h: &H, td: &tempfile::TempDir, rel: &str) -> String {
    let doc = h.state().workspace().unwrap().doc(&td.path().join(rel));
    doc.unwrap().text().to_string()
}

fn selected(h: &H) -> String {
    let Some(sel) = h.state().selection() else {
        return String::new();
    };
    let doc = h.state().workspace().unwrap().doc(&sel.file).unwrap();
    doc.text()[sel.range].to_string()
}

fn click(h: &mut H, label: &str) {
    h.get_by_label(label).click();
    h.run();
}

fn focused(h: &H) -> String {
    let node = h.root().children_recursive().find(|n| n.is_focused());
    node.and_then(|n| n.accesskit_node().label())
        .unwrap_or_default()
}

fn about(h: &H, list: &str, row: &str) -> String {
    let rows = list_rows(h, list);
    let found = rows.into_iter().find(|(name, _)| name == row);
    found.unwrap_or_else(|| panic!("no {row}")).1
}

#[test]
fn the_project_its_folders_and_their_files() {
    let (_td, mut h) = start();
    let names = |h: &H, list: &str| -> Vec<String> {
        list_rows(h, list)
            .into_iter()
            .map(|(name, _)| name)
            .collect()
    };
    assert_eq!(names(&h, "Project"), ["shell.nss", "extra.nss", "imports"]);
    assert_eq!(about(&h, "Project", "shell.nss"), "Main file. 1 problem");
    assert!(about(&h, "Project", "extra.nss").contains("Not imported"));
    let folder = about(&h, "Project", "imports");
    assert!(
        folder.contains("5 files") && folder.contains("1 missing"),
        "{folder}"
    );
    click_in_list(&mut h, "Project", "imports");
    assert_eq!(
        names(&h, "Files in folder"),
        ["gone.nss", "loose.nss", "off.nss", "theme.nss", "tools.nss"]
    );
    for (row, state) in [
        ("gone.nss", "Missing"),
        ("loose.nss", "Not imported"),
        ("off.nss", "Off"),
        ("theme.nss", "On"),
        ("tools.nss", "On"),
    ] {
        let said = about(&h, "Files in folder", row);
        assert!(said.starts_with(state), "{row}: {said}");
    }
}

#[test]
fn a_file_says_what_it_holds_and_who_imports_it() {
    let (_td, mut h) = start();
    click_in_list(&mut h, "Project", "imports");
    let holds = |h: &H, row: &str| about(h, "Files in folder", row);
    assert!(holds(&h, "theme.nss").contains("Theme"));
    assert!(holds(&h, "tools.nss").contains("Tools, Zip"));
    assert!(holds(&h, "loose.nss").contains("Loose, Box, Rules, Theme"));
    show_file(&mut h, "imports/tools.nss");
    let text = text_in(&h, "File");
    assert!(text.contains("imports/tools.nss"), "{text}");
    assert!(text.contains("Holds Tools and Zip."), "{text}");
    assert!(text.contains("Imported in"), "{text}");
    let used = h.get_by_role_and_label(Role::CheckBox, "Shell uses this file");
    assert_eq!(used.accesskit_node().toggled(), Some(Toggled::True));
    // The link goes to the import in the text.
    click(&mut h, "shell.nss:2");
    assert_eq!(h.state().tab(), Tab::Text);
    assert_eq!(selected(&h), "import 'imports/tools.nss'");
    show_file(&mut h, "shell.nss");
    assert!(
        text_in(&h, "File").contains("Shell reads the project from this file"),
        "{}",
        text_in(&h, "File")
    );
    assert!(h.query_by_label("Shell uses this file").is_none());
}

#[test]
fn a_file_nothing_imports_lists_its_entries_to_select() {
    let (td, mut h) = start();
    show_file(&mut h, "imports/loose.nss");
    let names: Vec<_> = list_rows(&h, "In this file")
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names.len(), 5, "{names:?}");
    assert_eq!(names[..3], ["Loose", "Box", "Inner"]);
    assert!(names[3].contains("Cut"), "{names:?}");
    assert_eq!(names[4], "border.size");
    click_in_list(&mut h, "In this file", "Inner");
    assert_eq!(selected(&h), "item(title='Inner' cmd='b')");
    assert_eq!(h.state().tab(), Tab::Files);
    let entry = text_in(&h, "Entry");
    assert!(entry.contains("Shell doesn't read this file"), "{entry}");
    assert!(h.query_by_label("Show in Menu").is_none());
    // It is the same form as elsewhere.
    h.get_by_label("title value").focus();
    h.run();
    h.get_by_label("title value").type_text("!");
    h.run();
    assert!(
        text_of(&h, &td, "imports/loose.nss").contains("Inner!")
            || text_of(&h, &td, "imports/loose.nss").contains("!Inner")
    );
    // A rule and a key have their forms, too.
    settle(&mut h);
    let rule = names[3].clone();
    click_in_list(&mut h, "In this file", &rule);
    h.get_by_label("Delete rule");
    click_in_list(&mut h, "In this file", "border.size");
    assert_eq!(selected(&h), "theme.border.size = 3");
    h.get_by_label("border.size value");
}

#[test]
fn an_entry_of_the_menu_is_shown_there() {
    let (_td, mut h) = start();
    show_file(&mut h, "imports/tools.nss");
    click_in_list(&mut h, "In this file", "Edit");
    assert!(!text_in(&h, "Entry").contains("doesn't read"));
    click(&mut h, "Show in Menu");
    assert_eq!(h.state().tab(), Tab::Menu);
    assert_eq!(selected(&h), "item(title='Edit' cmd='e')");
    // The Files tab keeps its own.
    open_tab(&mut h, Tab::Files);
    assert_eq!(selected(&h), "item(title='Edit' cmd='e')");
    show_file(&mut h, "imports/theme.nss");
    assert_eq!(selected(&h), "");
    click_in_list(&mut h, "In this file", "name");
    click(&mut h, "Show in Theme");
    assert_eq!(h.state().tab(), Tab::Theme);
    assert_eq!(selected(&h), "name = 'modern'");
}

#[test]
fn on_and_off_switch_an_import() {
    let (td, mut h) = start();
    show_file(&mut h, "imports/tools.nss");
    click(&mut h, "Shell uses this file");
    settle(&mut h);
    let off = SHELL.replace("import 'imports/tools", "// import 'imports/tools");
    assert_eq!(text_of(&h, &td, "shell.nss"), off);
    assert!(about(&h, "Files in folder", "tools.nss").starts_with("Off"));
    // It is one step to undo.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    settle(&mut h);
    assert_eq!(text_of(&h, &td, "shell.nss"), SHELL);
    assert!(about(&h, "Files in folder", "tools.nss").starts_with("On"));
    // One that nothing imports gets an import, after the others.
    show_file(&mut h, "extra.nss");
    assert!(h.query_by_label("Shell uses this file").is_none());
    click(&mut h, "Import it in shell.nss");
    settle(&mut h);
    let with = SHELL.replace("gone.nss'\n", "gone.nss'\nimport 'extra.nss'\n");
    assert_eq!(text_of(&h, &td, "shell.nss"), with);
    h.get_by_role_and_label(Role::CheckBox, "Shell uses this file");
}

#[test]
fn a_missing_file_can_be_fixed() {
    let (td, mut h) = start();
    let gone = td.path().join("imports").join("gone.nss");
    show_file(&mut h, "imports/gone.nss");
    let text = text_in(&h, "File");
    assert!(text.contains("doesn't exist"), "{text}");
    click(&mut h, "Create the file");
    settle(&mut h);
    assert!(about(&h, "Files in folder", "gone.nss ●").starts_with("On"));
    assert!(!gone.exists(), "saving writes it");
    assert!(
        h.state()
            .workspace()
            .unwrap()
            .doc(&gone)
            .unwrap()
            .is_dirty()
    );
    h.key_press_modifiers(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::S);
    h.run();
    assert_eq!(std::fs::read_to_string(&gone).unwrap(), "");

    let (td, mut h) = start();
    show_file(&mut h, "imports/gone.nss");
    click(&mut h, "Remove the import");
    settle(&mut h);
    let without = SHELL.replace("import 'imports/gone.nss'\n", "");
    assert_eq!(text_of(&h, &td, "shell.nss"), without);
    let rows = list_rows(&h, "Files in folder");
    assert!(rows.iter().all(|(name, _)| name != "gone.nss"), "{rows:?}");
}

#[test]
fn add_makes_a_file_or_imports_one() {
    let (td, mut h) = start();
    click(&mut h, "Add to the project");
    click(&mut h, "New file…");
    let name = |h: &mut H, text: &str| {
        let field = h.get_by_role_and_label(Role::TextInput, "Name of the file");
        assert!(field.accesskit_node().is_focused());
        h.key_press_modifiers(Modifiers::COMMAND, Key::A);
        h.run();
        h.get_by_role_and_label(Role::TextInput, "Name of the file")
            .type_text(text);
        h.run();
    };
    for (bad, why) in [
        ("imports/tools", "is there already"),
        ("../x.nss", "in the project's folder"),
        ("a?b", "can't have"),
    ] {
        name(&mut h, bad);
        let text = text_in(&h, "File");
        assert!(text.contains(why), "{bad}: {text}");
        assert!(h.get_by_label("Create").accesskit_node().is_disabled());
    }
    name(&mut h, "imports/new");
    h.key_press(Key::Enter);
    h.run();
    settle(&mut h);
    let with = SHELL.replace("gone.nss'\n", "gone.nss'\nimport 'imports/new.nss'\n");
    assert_eq!(text_of(&h, &td, "shell.nss"), with);
    assert_eq!(text_of(&h, &td, "imports/new.nss"), "");
    assert!(text_in(&h, "File").contains("imports/new.nss"));
    // Only what nothing imports is offered.
    click(&mut h, "Add to the project");
    h.get_by_label_contains("Import a file").click();
    h.run();
    assert!(
        h.query_by_role_and_label(Role::Button, "imports/tools.nss")
            .is_none()
    );
    h.get_by_role_and_label(Role::Button, "extra.nss").click();
    h.run();
    settle(&mut h);
    assert!(text_of(&h, &td, "shell.nss").contains("\nimport 'extra.nss'\n"));
}

/// Ctrl+Z after Open as text, Format and the like is for that file.
#[test]
fn open_as_text_and_format() {
    let (td, mut h) = start();
    show_file(&mut h, "extra.nss");
    click(&mut h, "Open as text");
    assert_eq!(h.state().tab(), Tab::Text);
    let extra = td.path().join("extra.nss");
    assert_eq!(h.state().active(), Some(extra.as_path()));
    let (td, mut h) = project(&[(
        "shell.nss",
        b"menu(title='a')\n{\nitem(title='b' cmd='c')\n}\n",
    )]);
    open_tab(&mut h, Tab::Files);
    click(&mut h, "Format");
    let formatted = text_of(&h, &td, "shell.nss");
    assert!(
        formatted.contains("\n    item(") || formatted.contains("\n\titem("),
        "{formatted}"
    );
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(text_of(&h, &td, "shell.nss").contains("\nitem("));
}

#[test]
fn the_keyboard_goes_through_the_columns_and_back() {
    let (_td, mut h) = start();
    let press = |h: &mut H, key: Key| {
        h.key_press(key);
        h.run();
    };
    let list = h.get_by_role_and_label(Role::ListBox, "Project");
    list.get_by_label("shell.nss").focus();
    h.run();
    press(&mut h, Key::End);
    assert_eq!(focused(&h), "imports");
    press(&mut h, Key::Enter);
    assert_eq!(focused(&h), "gone.nss");
    press(&mut h, Key::End);
    assert_eq!(focused(&h), "tools.nss");
    press(&mut h, Key::Enter);
    assert_eq!(focused(&h), "Tools");
    press(&mut h, Key::ArrowDown);
    assert_eq!(selected(&h), "item(title='Edit' cmd='e')");
    press(&mut h, Key::Enter);
    assert_eq!(focused(&h), "title value");
    for name in ["Edit", "tools.nss", "imports"] {
        press(&mut h, Key::Escape);
        assert_eq!(focused(&h), name);
    }
}

/// Delete is for the entry that has the focus, never for one that a file's row leaves selected.
#[test]
fn delete_is_for_the_entry_with_the_focus() {
    let (td, mut h) = start();
    show_file(&mut h, "imports/tools.nss");
    click_in_list(&mut h, "In this file", "Zip");
    let before = text_of(&h, &td, "imports/tools.nss");
    h.get_by_role_and_label(Role::ListBox, "Files in folder")
        .get_by_label("tools.nss")
        .focus();
    h.run();
    h.key_press(Key::Delete);
    h.run();
    assert_eq!(text_of(&h, &td, "imports/tools.nss"), before);
    h.get_by_role_and_label(Role::ListBox, "In this file")
        .get_by_label("Zip")
        .focus();
    h.run();
    h.key_press(Key::Delete);
    h.run();
    assert!(!text_of(&h, &td, "imports/tools.nss").contains("Zip"));
}

#[test]
fn a_narrow_window_has_one_column_at_a_time() {
    let (_td, mut h) = start();
    for size in [vec2(880.0, 700.0), vec2(640.0, 400.0)] {
        h.set_size(size);
        h.run();
        let lists = |h: &H| -> Vec<&str> {
            ["Project", "Files in folder", "In this file"]
                .into_iter()
                .filter(|l| h.query_by_role_and_label(Role::ListBox, l).is_some())
                .collect()
        };
        assert_eq!(lists(&h), ["Project"], "{size:?}");
        click_in_list(&mut h, "Project", "imports");
        assert_eq!(lists(&h), ["Files in folder"], "{size:?}");
        click_in_list(&mut h, "Files in folder", "tools.nss");
        assert_eq!(lists(&h), ["In this file"], "{size:?}");
        let window = h.ctx.content_rect();
        for name in ["Shell uses this file", "Open as text", "Tools"] {
            let r = h.get_by_label(name).rect();
            assert!(window.contains_rect(r), "{size:?} {name}: {r:?}");
        }
        click_in_list(&mut h, "In this file", "Zip");
        assert!(lists(&h).is_empty(), "{size:?}");
        h.get_by_label("title value");
        for back in ["Back to tools.nss", "Back to imports", "Back to Project"] {
            let back = h
                .query_by_label(back)
                .unwrap_or_else(|| h.get_by_label_contains("Back to"));
            back.click();
            h.run();
        }
        assert_eq!(lists(&h), ["Project"], "{size:?}");
    }
}

#[test]
fn a_file_that_cannot_be_read_says_why() {
    let (_td, mut h) = project(&[
        ("shell.nss", b"import 'b.nss'\n"),
        ("b.nss", b"item(title='caf\xe9')\n"),
    ]);
    show_file(&mut h, "b.nss");
    assert!(about(&h, "Project", "b.nss").starts_with("Can't be read"));
    let text = text_in(&h, "File");
    assert!(text.contains("not valid UTF-8"), "{text}");
    assert!(
        h.get_by_label("Open as text")
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn imports_without_a_file_of_the_project_have_a_place() {
    let shell = "import 'twice.nss'\n// import \"TWICE.nss\"\nimport app.dir\nimport 'notes.txt'\n// import 'gone.nss'\n";
    let (td, mut h) = project(&[
        ("shell.nss", shell.as_bytes()),
        ("twice.nss", b""),
        ("notes.txt", b""),
    ]);
    // Of a file with more than one import each has its own box.
    show_file(&mut h, "twice.nss");
    assert!(h.query_by_label("Shell uses this file").is_none());
    let on = |h: &H, label: &str| {
        let node = h.get_by_role_and_label(Role::CheckBox, label);
        node.accesskit_node().toggled() == Some(Toggled::True)
    };
    if cfg!(windows) {
        assert!(on(&h, "Imported in shell.nss:1"));
        assert!(!on(&h, "Imported in shell.nss:2"));
        click(&mut h, "Imported in shell.nss:2");
        settle(&mut h);
        let both = shell.replace("// import \"TWICE", "import \"TWICE");
        assert_eq!(text_of(&h, &td, "shell.nss"), both);
    }
    click_in_list(&mut h, "Project", "Other imports");
    for (row, state, why) in [
        ("app.dir", "On", "not a plain string"),
        ("notes.txt", "On", "Not one of the project's files"),
        ("gone.nss", "Off", "Not one of the project's files"),
    ] {
        let said = about(&h, "Files in folder", row);
        assert!(
            said.starts_with(state) && said.contains(why),
            "{row}: {said}"
        );
    }
    click_in_list(&mut h, "Files in folder", "notes.txt");
    assert!(on(&h, "Import it"));
    click(&mut h, "Import it");
    settle(&mut h);
    assert!(text_of(&h, &td, "shell.nss").contains("// import 'notes.txt'"));
    assert!(!on(&h, "Import it"));
}

/// Presses every key that acts on an entry, and pastes one.
fn press_entry_keys(h: &mut H) {
    h.key_press(Key::Delete);
    h.run();
    for event in [
        egui::Event::Cut,
        egui::Event::Paste("item(title='Pasted' cmd='p')".into()),
    ] {
        h.event(event);
        h.run();
    }
    for (modifiers, key) in [
        (Modifiers::COMMAND, Key::D),
        (Modifiers::ALT, Key::ArrowUp),
        (Modifiers::ALT, Key::ArrowDown),
    ] {
        h.key_press_modifiers(modifiers, key);
        h.run();
    }
}

/// The text of every file.
fn texts(h: &H) -> Vec<String> {
    let ws = h.state().workspace().unwrap();
    let docs = ws.files().filter_map(|f| ws.doc(f));
    docs.map(|d| d.text().to_string()).collect()
}

fn leave_focus(h: &mut H) {
    h.ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    h.run();
}

#[test]
fn an_import_that_is_off_can_be_removed() {
    let shell = "import 'a.nss'\r\n// import 'gone.nss'\r\nimport 'b.nss'\r\n";
    let (td, mut h) = project(&[
        ("shell.nss", shell.as_bytes()),
        ("a.nss", b""),
        ("b.nss", b""),
    ]);
    show_file(&mut h, "Other imports/gone.nss");
    click(&mut h, "Remove the import");
    settle(&mut h);
    let without = "import 'a.nss'\r\nimport 'b.nss'\r\n";
    assert_eq!(text_of(&h, &td, "shell.nss"), without);
    let rows = list_rows(&h, "Project");
    assert!(rows.iter().all(|(name, _)| name != "Other imports"));
}

#[test]
fn an_import_that_can_not_be_switched_says_so() {
    let shell = "import 'a.nss' item(title='x' cmd='y')\n";
    let (td, mut h) = project(&[("shell.nss", shell.as_bytes()), ("a.nss", b"")]);
    show_file(&mut h, "a.nss");
    click(&mut h, "Shell uses this file");
    assert_eq!(text_of(&h, &td, "shell.nss"), shell);
    let status = status_text(&h);
    assert!(status.contains("Could not switch the import"), "{status}");
}

#[test]
fn no_key_reaches_the_entry_behind_a_new_file() {
    let (_td, mut h) = start();
    show_file(&mut h, "imports/tools.nss");
    click_in_list(&mut h, "In this file", "Zip");
    click(&mut h, "Add to the project");
    click(&mut h, "New file…");
    // An empty spot below the form.
    let at = h.get_by_label("Create").rect().center() + vec2(0.0, 200.0);
    h.hover_at(at);
    h.drag_at(at);
    h.step();
    h.drop_at(at);
    h.run();
    assert!(h.ctx.memory(|m| m.focused()).is_none());
    let before = texts(&h);
    press_entry_keys(&mut h);
    assert_eq!(texts(&h), before);
    assert!(status_text(&h).contains("new file"), "{}", status_text(&h));
    // Cancelled, the entry is there again, and the keys with it.
    click(&mut h, "Cancel");
    leave_focus(&mut h);
    h.key_press(Key::Delete);
    h.run();
    assert_ne!(texts(&h), before);
}

/// One step back in a narrow window, the entry that is still selected is not in sight.
#[test]
fn no_key_reaches_an_entry_that_is_out_of_sight() {
    type Go = fn(&mut H);
    let places: [(&str, Go); 6] = [
        ("the files of a folder", |h| {
            show_file(h, "imports/tools.nss");
            click_in_list(h, "In this file", "Zip");
            for _ in 0..2 {
                h.get_by_label_contains("Back to").click();
                h.run();
            }
            h.get_by_role_and_label(Role::ListBox, "Files in folder");
        }),
        ("the folders", |h| {
            show_file(h, "imports/tools.nss");
            click_in_list(h, "In this file", "Zip");
            for _ in 0..3 {
                h.get_by_label_contains("Back to").click();
                h.run();
            }
            h.get_by_role_and_label(Role::ListBox, "Project");
        }),
        ("the kinds of rules", |h| {
            open_tab(h, Tab::Rules);
            click_in_list(h, "Rules and names", "Variables");
            click_in_list(h, "Variables", "$own");
            for _ in 0..2 {
                h.get_by_label_contains("Back to").click();
                h.run();
            }
            h.get_by_role_and_label(Role::ListBox, "Rules and names");
        }),
        ("the groups of the theme", |h| {
            open_tab(h, Tab::Theme);
            show_key(h, "name");
            for _ in 0..2 {
                h.get_by_label_contains("Back to").click();
                h.run();
            }
            h.get_by_role_and_label(Role::ListBox, "Groups");
        }),
        ("the files beside the text", |h| {
            open_tab(h, Tab::Text);
            h.get_by_label("Files of the text").click();
            h.run();
            file_row(h, "shell.nss").click();
            h.run();
            let at = active_text(h).find("item(").unwrap();
            h.state_mut().set_cursor_byte(at);
            h.run();
            h.get_by_label("Files of the text").click();
            h.run();
        }),
        ("a menu that does not have it", |h| {
            open_tab(h, Tab::Text);
            h.get_by_label("Files of the text").click();
            h.run();
            file_row(h, "loose.nss").click();
            h.run();
            let at = active_text(h).find("item(").unwrap();
            h.state_mut().set_cursor_byte(at);
            h.get_by_role(Role::MultilineTextInput).focus();
            h.run();
            open_tab(h, Tab::Menu);
        }),
    ];
    let mut reached = Vec::new();
    for (place, go) in places {
        let shell = format!("{SHELL}$own = 1\n");
        let (_td, mut h) = project(&[
            ("shell.nss", shell.as_bytes()),
            ("imports/theme.nss", b"theme\n{\n\tname = 'modern'\n}\n"),
            (
                "imports/tools.nss",
                b"item(title='Edit' cmd='e')\nitem(title='Zip' cmd='z')\n",
            ),
            ("imports/loose.nss", LOOSE.as_bytes()),
        ]);
        h.set_size(vec2(640.0, 600.0));
        h.run();
        go(&mut h);
        assert!(h.state().selection().is_some(), "{place}");
        leave_focus(&mut h);
        let before = texts(&h);
        press_entry_keys(&mut h);
        if texts(&h) != before {
            reached.push(place);
        }
    }
    assert!(reached.is_empty(), "{reached:?}");
}

/// Without a chosen entry, a paste is for the file that is shown and no other.
#[test]
fn a_paste_goes_to_the_chosen_file() {
    let (td, mut h) = start();
    show_file(&mut h, "imports/loose.nss");
    leave_focus(&mut h);
    let paste = |h: &mut H| {
        h.event(egui::Event::Paste("item(title='Pasted' cmd='p')".into()));
        h.run();
    };
    paste(&mut h);
    assert!(text_of(&h, &td, "imports/loose.nss").contains("Pasted"));
    // A folder is no place for it.
    let (_td, mut h) = start();
    click_in_list(&mut h, "Project", "imports");
    leave_focus(&mut h);
    let before = texts(&h);
    paste(&mut h);
    assert_eq!(texts(&h), before);
    assert!(status_text(&h).contains("Choose a file"));
}

#[test]
fn a_file_made_while_shell_nss_has_errors_says_that_it_is_not_imported() {
    let (td, mut h) = start();
    let shell = td.path().join("shell.nss");
    let broken = format!("{SHELL}item(title=\n");
    let ws = h.state_mut().workspace_mut().unwrap();
    let now = std::time::Instant::now();
    let kind = nss_editor::document::EditKind::Other;
    ws.doc_mut(&shell)
        .unwrap()
        .set_text(broken.clone(), kind, now);
    ws.edited(now);
    settle(&mut h);
    click(&mut h, "Add to the project");
    click(&mut h, "New file…");
    h.get_by_role_and_label(Role::TextInput, "Name of the file")
        .type_text("new.nss");
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(text_of(&h, &td, "new.nss"), "");
    assert_eq!(text_of(&h, &td, "shell.nss"), broken);
    let status = status_text(&h);
    assert!(
        status.contains("new.nss was made, but shell.nss doesn't import it: shell.nss has errors"),
        "{status}"
    );
}

#[test]
fn a_file_in_the_projects_folder_says_what_it_holds() {
    let (_td, mut h) = project(&[
        ("shell.nss", b"item(title='a' cmd='b')\n"),
        ("unused.nss", b"item(title='Extra tool' cmd='a')\n"),
    ]);
    open_tab(&mut h, Tab::Files);
    let said = about(&h, "Project", "unused.nss");
    assert_eq!(said, "Not imported: Extra tool");
}
