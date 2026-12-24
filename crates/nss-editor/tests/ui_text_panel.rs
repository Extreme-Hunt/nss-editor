//! The preview is the main view; the text opens when it is asked for.

mod common;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Key, Modifiers, vec2};
use egui_kittest::kittest::Queryable;
use nss_editor::app::App;
use nss_editor::config::load_settings;
use nss_editor::install::{FoundBy, Install};
use nss_editor::workspace::FsChange;

const TEXT: &str = "item(title='one' cmd='a')\nitem(title='two' cmd='b' where=1+1)\nitem(titel='three' title='three')\ntheme { name = 'modern' }\n";

struct T {
    h: H,
    dir: tempfile::TempDir,
    config: tempfile::TempDir,
}

fn start_with(text: &str) -> T {
    let dir = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("shell.nss"), text).unwrap();
    let app = App::new(
        Some(dir.path().to_path_buf()),
        Some(config.path().to_path_buf()),
    );
    T {
        h: harness_as_started(app),
        dir,
        config,
    }
}

fn start() -> T {
    start_with(TEXT)
}

impl T {
    fn editor(&self) -> bool {
        self.h.query_by_role(Role::MultilineTextInput).is_some()
    }

    fn saved(&self) -> bool {
        load_settings(self.config.path()).show_text
    }

    fn click(&mut self, label: &str) {
        self.h.get_by_label(label).click();
        self.h.run();
    }

    fn outline(&mut self, label: &str) {
        let outline = self.h.get_by_label("Outline");
        outline.get_by_role_and_label(Role::Button, label).click();
        self.h.run();
    }

    fn press(&mut self, modifiers: Modifiers, key: Key) {
        self.h.key_press_modifiers(modifiers, key);
        self.h.run();
    }

    fn text(&self) -> String {
        let ws = self.h.state().workspace().unwrap();
        let file = ws.files().next().unwrap();
        ws.doc(file).unwrap().text().to_string()
    }
}

#[test]
fn starts_with_the_preview_filling_the_middle() {
    let mut t = start();
    assert!(!t.editor());
    assert!(t.h.query_by_label("Tabs").is_none());
    let hidden = t.h.state().preview_rect().expect("the preview").height();
    t.click("Show text");
    assert!(t.editor());
    let shown = t.h.state().preview_rect().expect("the preview").height();
    assert!(hidden > 600.0 && hidden > shown + 200.0, "{hidden} {shown}");
}

#[test]
fn the_button_opens_a_file_when_none_was_open() {
    let mut t = start();
    t.click("Show text");
    assert!(active_text(&t.h).contains("title='one'"));
}

#[test]
fn the_choice_is_saved() {
    let mut t = start();
    t.click("Show text");
    assert!(t.saved());
    t.click("Hide text");
    assert!(!t.saved() && !t.editor());

    t.click("View");
    t.h.get_by_role_and_label(Role::CheckBox, "Text").click();
    t.h.run();
    assert!(t.saved() && t.editor());

    t.press(Modifiers::COMMAND, Key::E);
    assert!(!t.saved() && !t.editor());
    t.press(Modifiers::COMMAND, Key::E);
    assert!(t.saved() && t.editor());

    let again = App::new(None, Some(t.config.path().to_path_buf()));
    assert!(again.text_shown());
}

#[test]
fn asking_for_text_opens_it_without_saving() {
    type Ask = fn(&mut T);
    let asks: [(&str, Ask); 5] = [
        ("tree", |t| open_in_tree(&mut t.h, "shell.nss")),
        ("find", |t| t.press(Modifiers::COMMAND, Key::F)),
        ("problem", |t| {
            let problem = t.h.get_by_label_contains("titel");
            problem.click();
            t.h.run();
        }),
        ("source link", |t| {
            t.h.state_mut().show_key_form("theme");
            t.h.run();
            t.click("shell.nss:4");
        }),
        ("search result", |t| {
            t.press(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::F);
            assert!(!t.editor(), "only the result opens the text");
            t.h.get_by_role_and_label(Role::TextInput, "Find in project")
                .type_text("two");
            t.h.run();
            t.h.get_by_label_contains("title='two'").click();
            t.h.run();
        }),
    ];
    for (name, ask) in asks {
        let mut t = start();
        ask(&mut t);
        assert!(t.editor(), "{name}");
        assert!(!t.saved(), "{name}");
    }
}

#[test]
fn edit_in_text_opens_the_text_at_the_value() {
    // A form can't edit a block of commands.
    let mut t = start_with("item(title='x') { cmd='a' args='b', cmd='c' }\n");
    t.outline("x");
    assert!(!t.editor());
    t.h.get_all_by_label("Edit in text").next().unwrap().click();
    t.h.run();
    assert!(t.editor());
    assert!(t.h.get_by_role(Role::MultilineTextInput).is_focused());
}

#[test]
fn selecting_an_entry_keeps_the_text_hidden() {
    let mut t = start();
    t.outline("two");
    assert!(!t.editor());
    assert!(t.h.state().selection().is_some());
    // Shown later, the text is at the entry.
    t.click("Show text");
    let at = TEXT.find("item(title='two'").unwrap();
    assert_eq!(t.h.state().caret_byte(), Some(at));
    assert!(t.h.state().selection().is_some());
}

#[test]
fn hiding_the_preview_shows_the_text() {
    let mut t = start();
    t.click("View");
    t.h.get_by_role_and_label(Role::CheckBox, "Preview").click();
    t.h.run();
    assert!(t.editor());
    assert!(!t.saved());
}

#[test]
fn entry_shortcuts_use_the_selection_while_hidden() {
    // The caret was in "one" when the text was hidden.
    let mut t = start_with("item(title='one')\nitem(title='two')\n");
    t.click("Show text");
    t.h.get_by_role(Role::MultilineTextInput).focus();
    t.h.run();
    t.press(Modifiers::COMMAND, Key::E);

    t.outline("two");
    t.press(Modifiers::COMMAND, Key::D);
    assert_eq!(t.text().matches("'two'").count(), 2, "{}", t.text());
    t.press(Modifiers::ALT, Key::ArrowUp);
    t.press(Modifiers::ALT, Key::ArrowUp);
    let text = t.text();
    assert!(text.find("'two'") < text.find("'one'"), "{text}");
    t.press(Modifiers::NONE, Key::Delete);
    assert_eq!(t.text().matches("'two'").count(), 1, "{}", t.text());
    assert!(!t.editor());
}

#[test]
fn undo_works_while_hidden() {
    let mut t = start_with("item(title='one')\nitem(title='two')\n");
    t.outline("two");
    t.press(Modifiers::NONE, Key::Delete);
    assert!(!t.text().contains("two"));
    t.press(Modifiers::COMMAND, Key::Z);
    assert!(t.text().contains("two"));
}

#[test]
fn conflicts_and_save_errors_show_while_hidden() {
    let mut t = start();
    t.outline("two");
    t.press(Modifiers::COMMAND, Key::D);
    let file = t.dir.path().join("shell.nss");
    std::fs::write(&file, "item(title='other')\n").unwrap();
    let ws = t.h.state_mut().workspace_mut().unwrap();
    ws.handle_fs_change(FsChange::Modified(file.clone()));
    t.h.run();
    assert!(t.h.query_by_label_contains("changed on disk").is_some());

    let mut t = start();
    t.outline("two");
    t.press(Modifiers::COMMAND, Key::D);
    let file = t.dir.path().join("shell.nss");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    t.press(Modifiers::COMMAND, Key::S);
    assert!(
        status_text(&t.h).contains("shell.nss"),
        "{}",
        status_text(&t.h)
    );
}

#[test]
fn the_layout_fits_1280x800() {
    let mut t = start();
    t.h.set_size(vec2(1280.0, 800.0));
    t.h.run();
    let preview = t.h.state().preview_rect().unwrap();
    assert!(
        preview.width() >= 640.0 && preview.height() >= 600.0,
        "{preview:?}"
    );
    let button = t.h.get_by_label("Show text").rect();
    assert!(button.max.x <= 1280.0 && button.max.y <= 800.0);
    // The errors and notes to its left stay clear of it.
    t.h.state_mut().open_text();
    t.h.run();
    assert!(t.h.get_by_label("Hide text").rect().max.x <= 1280.0);
}

/// At 200 % zoom a 1280 wide window has 640 points.
#[test]
fn the_status_fits_beside_a_long_path() {
    for (width, folder) in [(640.0, 10), (640.0, 60), (1280.0, 170)] {
        let td = tempfile::tempdir().unwrap();
        let root = td.path().join("p".repeat(folder));
        let inst = td.path().join("inst");
        std::fs::create_dir_all(root.join("imports")).unwrap();
        std::fs::create_dir_all(&inst).unwrap();
        std::fs::write(root.join("shell.nss"), TEXT).unwrap();
        let install = Install {
            dir: inst,
            found_by: FoundBy::Manual,
            config_override: None,
        };
        let app = App::new(Some(root), None).with_install(Some(install));
        let mut h = harness_as_started(app);
        h.set_size(vec2(width, 800.0));
        h.run();
        let live = h.get_by_label("Not live: Apply to use it").rect();
        let button = h.get_by_label("Show text").rect();
        assert!(
            live.max.x <= button.min.x,
            "{width} {folder}: {live:?} {button:?}"
        );
        assert!(live.width() > 100.0, "{width} {folder}: {live:?}");
        assert!(button.max.x <= width, "{width} {folder}: {button:?}");
    }
}
