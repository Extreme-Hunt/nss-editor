//! Import checkboxes in the outline and the inspector, and every editing action on a CRLF file
//! with a BOM.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::Selection;
use nss_eval::Rgba;
use nss_model::locate::entry_at;
use rowan::TextSize;

const MOCHA: &str = "themes/catppuccin-mocha-blue.nss";
const MACCHIATO: &str = "themes/catppuccin-macchiato-blue.nss";

fn text_of(harness: &H, path: &Path) -> String {
    harness
        .state()
        .workspace()
        .unwrap()
        .doc(path)
        .unwrap()
        .text()
        .to_string()
}

/// Waits out the workspace refresh (and the preview rebuild after it).
fn settle(harness: &mut H) {
    std::thread::sleep(Duration::from_millis(200));
    harness.run();
}

/// The fixture with `shell.nss` open and the outline showing that file.
fn shell_file_mode() -> (tempfile::TempDir, H, PathBuf) {
    let (td, mut harness) = fixture();
    open_in_tree(&mut harness, "shell.nss");
    harness.get_by_label("Outline").get_by_label("File").click();
    harness.run();
    let path = td.path().join("shell.nss");
    (td, harness, path)
}

fn check(harness: &mut H, path: &str) {
    harness
        .get_by_label("Outline")
        .get_by_role_and_label(Role::CheckBox, path)
        .click();
    harness.run();
    settle(harness);
}

fn checked(harness: &H, path: &str) -> bool {
    harness
        .get_by_label("Outline")
        .get_by_role_and_label(Role::CheckBox, path)
        .accesskit_node()
        .toggled()
        == Some(Toggled::True)
}

fn item_text_normal(harness: &H) -> Rgba {
    harness
        .state()
        .preview()
        .theme
        .as_ref()
        .expect("a theme")
        .item_text
        .normal
}

#[test]
fn switch_theme_by_toggles() {
    let (_td, mut harness, shell) = shell_file_mode();
    let before = text_of(&harness, &shell);
    assert_eq!(item_text_normal(&harness), Rgba::parse("#cad3f5").unwrap());
    assert!(checked(&harness, MACCHIATO));
    assert!(!checked(&harness, MOCHA));
    check(&mut harness, MACCHIATO);
    check(&mut harness, MOCHA);
    let on = format!("import '{MOCHA}'");
    let off = format!("import '{MACCHIATO}'");
    let expected = before
        .replace(&format!("// {on}"), &on)
        .replace(&off, &format!("// {off}"));
    assert_ne!(expected, before);
    assert_eq!(text_of(&harness, &shell), expected);
    assert!(!checked(&harness, MACCHIATO));
    assert!(checked(&harness, MOCHA));
    settle(&mut harness);
    assert_eq!(item_text_normal(&harness), Rgba::parse("#cdd6f4").unwrap());
}

#[test]
fn one_undo_step_per_toggle() {
    let (_td, mut harness, shell) = shell_file_mode();
    let before = text_of(&harness, &shell);
    check(&mut harness, MOCHA);
    assert_ne!(text_of(&harness, &shell), before);
    let doc = harness
        .state_mut()
        .workspace_mut()
        .unwrap()
        .doc_mut(&shell)
        .unwrap();
    assert!(doc.undo());
    assert_eq!(doc.text(), before);
}

#[test]
fn clicking_a_disabled_imports_text_selects_nothing() {
    let (_td, mut harness, _shell) = shell_file_mode();
    assert!(harness.state().selection().is_none());
    harness
        .get_by_label("Outline")
        .get_by_role_and_label(Role::Button, MOCHA)
        .click();
    harness.run();
    assert!(harness.state().selection().is_none());
}

#[test]
fn clicking_an_enabled_imports_text_selects_it() {
    let (_td, mut harness, shell) = shell_file_mode();
    harness
        .get_by_label("Outline")
        .get_by_role_and_label(Role::Button, MACCHIATO)
        .click();
    harness.run();
    let (file, entry) = harness.state_mut().current_entry().expect("selected");
    assert_eq!(file, shell);
    assert!(entry.syntax().text().to_string().contains(MACCHIATO));
}

#[test]
fn a_toggle_for_another_import_does_nothing() {
    let (_td, mut harness, shell) = shell_file_mode();
    let before = text_of(&harness, &shell);
    // Index 0 holds the mocha import, not macchiato.
    harness
        .state_mut()
        .toggle_import(&shell, 0, MACCHIATO, false);
    harness.run();
    assert_eq!(text_of(&harness, &shell), before);
    assert!(status_text(&harness).contains("The file changed"));
}

#[test]
fn inspector_checkbox_toggles() {
    let (_td, mut harness, shell) = shell_file_mode();
    let at = text_of(&harness, &shell)
        .find(&format!("import '{MACCHIATO}'"))
        .unwrap();
    let range = {
        let app = harness.state_mut();
        let doc = app.workspace_mut().unwrap().doc_mut(&shell).unwrap();
        entry_at(
            &doc.parsed().root,
            TextSize::new(u32::try_from(at).unwrap()),
        )
        .unwrap()
        .syntax()
        .text_range()
    };
    harness.state_mut().select(Selection {
        file: shell.clone(),
        range,
    });
    harness.run();
    let cb = harness
        .get_by_label("Inspector")
        .get_by_role_and_label(Role::CheckBox, "Enabled");
    assert_eq!(cb.accesskit_node().toggled(), Some(Toggled::True));
    cb.click();
    harness.run();
    assert!(text_of(&harness, &shell).contains(&format!("// import '{MACCHIATO}'")));
}

// ---- RF5: a CRLF file with a BOM keeps both through every editing action ----

const BOM_CRLF: &str = "\u{feff}import 'x.nss'\r\nitem(title='p')\r\nitem(title='q')\r\nmenu(title='m') {\r\n    item(title='a')\r\n    item(title='b')\r\n}\r\n";

fn select_at(harness: &mut H, file: &Path, needle: &str) {
    let app = harness.state_mut();
    let doc = app.workspace_mut().unwrap().doc_mut(file).unwrap();
    let at = doc.text().find(needle).expect(needle);
    let offset = TextSize::new(u32::try_from(at).unwrap());
    let range = entry_at(&doc.parsed().root, offset)
        .unwrap()
        .syntax()
        .text_range();
    app.select(Selection {
        file: file.to_path_buf(),
        range,
    });
    harness.run();
}

fn outline_row(harness: &H, label: &str) -> Rect {
    harness.get_by_label("Outline").get_by_label(label).rect()
}

fn pointer_to(harness: &mut H, pos: Pos2) {
    harness.event(Event::PointerMoved(pos));
    harness.step();
    harness.step();
}

fn button(harness: &mut H, pos: Pos2, pressed: bool) {
    harness.event(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    });
    harness.step();
}

#[test]
fn crlf_bom_actions_keep_encoding() {
    let (td, mut harness) = project(&[
        ("shell.nss", BOM_CRLF.as_bytes()),
        ("x.nss", "\u{feff}item(title='x')\r\n".as_bytes()),
    ]);
    let f = td.path().join("shell.nss");
    // A form edit.
    select_at(&mut harness, &f, "item(title='q')");
    harness
        .get_by_label("Inspector")
        .get_by_label("title")
        .get_by_label("title value")
        .focus();
    harness.run();
    harness
        .get_by_label("Inspector")
        .get_by_label("title")
        .get_by_label("title value")
        .type_text("2");
    harness.run();
    // An add (after the selected q).
    harness
        .state_mut()
        .add_entry(nss_model::templates::NewEntry::Item);
    harness.run();
    settle(&mut harness);
    // A delete.
    select_at(&mut harness, &f, "item(title='b')");
    harness.state_mut().delete_selected();
    harness.run();
    settle(&mut harness);
    // A move: drag p below q2 (the text is p, q2, New item, then the menu).
    let p = outline_row(&harness, "p");
    let q = outline_row(&harness, "q2");
    pointer_to(&mut harness, p.center());
    button(&mut harness, p.center(), true);
    pointer_to(&mut harness, p.center() + vec2(12.0, 0.0));
    let to = Pos2::new(q.center().x, q.bottom() - q.height() * 0.25);
    pointer_to(&mut harness, to);
    button(&mut harness, to, false);
    harness.step();
    // An import toggle.
    settle(&mut harness);
    harness
        .get_by_label("Outline")
        .get_by_role_and_label(Role::CheckBox, "x.nss")
        .click();
    harness.run();
    settle(&mut harness);

    let doc = text_of(&harness, &f);
    assert_eq!(
        doc,
        "// import 'x.nss'\r\nitem(title='q2')\r\nitem(title='p')\r\nitem(title='New item')\r\nmenu(title='m') {\r\n    item(title='a')\r\n}\r\n"
    );
    let errors = harness.state_mut().workspace_mut().unwrap().save_all();
    assert!(errors.is_empty(), "{errors:?}");
    let bytes = std::fs::read(&f).unwrap();
    assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'\n' {
            assert_eq!(bytes[i - 1], b'\r', "bare LF at {i}");
        }
    }
    assert_eq!(&bytes[3..], doc.as_bytes());
    // The untouched file is byte-identical.
    assert_eq!(
        std::fs::read(td.path().join("x.nss")).unwrap(),
        "\u{feff}item(title='x')\r\n".as_bytes()
    );
}
