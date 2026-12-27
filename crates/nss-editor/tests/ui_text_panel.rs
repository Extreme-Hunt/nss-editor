//! The menu is the main view; the text is a tab of its own, and what works without it.

mod common;

use common::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{Key, Modifiers, vec2};
use egui_kittest::kittest::Queryable;
use nss_editor::app::{App, Tab};
use nss_editor::workspace::FsChange;

const TEXT: &str = "item(title='one' cmd='a')\nitem(title='two' cmd='b' where=1+1)\nitem(titel='three' title='three')\ntheme { name = 'modern' }\n";

struct T {
    h: H,
    dir: tempfile::TempDir,
}

fn start_with(text: &str) -> T {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("shell.nss"), text).unwrap();
    let app = App::new(Some(dir.path().to_path_buf()), None);
    T {
        h: harness_as_started(app),
        dir,
    }
}

fn start() -> T {
    start_with(TEXT)
}

impl T {
    fn editor(&self) -> bool {
        self.h.query_by_role(Role::MultilineTextInput).is_some()
    }

    /// A click on the Text tab, whose name has the number of problems.
    fn open_text(&mut self) {
        let mut tabs = self.h.query_all_by_role(Role::Tab);
        tabs.next_back().unwrap().click();
        drop(tabs);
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
fn starts_without_text_and_the_preview_fills_its_tab() {
    let mut t = start();
    assert!(!t.editor());
    assert!(t.h.query_by_label("Tabs").is_none());
    open_tab(&mut t.h, Tab::Preview);
    assert!(!t.editor());
    let height = t.h.state().preview_rect().expect("the preview").height();
    assert!(height > 600.0, "{height}");
    t.open_text();
    assert!(t.editor());
}

#[test]
fn the_tab_opens_a_file_when_none_was_open() {
    let mut t = start();
    t.open_text();
    assert!(active_text(&t.h).contains("title='one'"));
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
fn selecting_an_entry_stays_in_the_tab() {
    let mut t = start();
    t.outline("two");
    assert!(!t.editor());
    assert!(t.h.state().selection().is_some());
    // Shown later, the text is at the entry.
    t.open_text();
    let at = TEXT.find("item(title='two'").unwrap();
    assert_eq!(t.h.state().caret_byte(), Some(at));
    assert!(t.h.state().selection().is_some());
}

#[test]
fn undo_works_without_the_text() {
    let mut t = start_with("item(title='one')\nitem(title='two')\n");
    t.outline("two");
    t.press(Modifiers::NONE, Key::Delete);
    assert!(!t.text().contains("two"));
    t.press(Modifiers::COMMAND, Key::Z);
    assert!(t.text().contains("two"));
}

#[test]
fn conflicts_and_save_errors_show_without_the_text() {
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
    open_tab(&mut t.h, Tab::Preview);
    let preview = t.h.state().preview_rect().unwrap();
    assert!(
        preview.width() >= 640.0 && preview.height() >= 600.0,
        "{preview:?}"
    );
}

/// At 200 % zoom a 1280 wide window has 640 points.
#[test]
fn a_long_path_fits_the_status_line() {
    for (width, folder) in [(640.0, 10), (640.0, 60), (1280.0, 170)] {
        let td = tempfile::tempdir().unwrap();
        let root = td.path().join("p".repeat(folder));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("shell.nss"), TEXT).unwrap();
        let mut h = harness_as_started(App::new(Some(root), None));
        h.set_size(vec2(width, 800.0));
        h.run();
        let path = h
            .get_by_label("Status bar")
            .get_by_label_contains("ppp")
            .rect();
        assert!(
            path.min.x >= 0.0 && path.max.x <= width,
            "{width} {folder}: {path:?}"
        );
        assert!(path.max.y <= 800.0, "{width} {folder}: {path:?}");
    }
}
