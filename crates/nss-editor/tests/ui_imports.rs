//! Import checkboxes in the file tree and the inspector, and every editing action on a CRLF file
//! with a BOM.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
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

/// The fixture, and its `shell.nss`.
fn fixture_shell() -> (tempfile::TempDir, H, PathBuf) {
    let (td, harness) = fixture();
    let path = td.path().join("shell.nss");
    (td, harness, path)
}

/// The checkbox of the file `path` names (`themes/x.nss`).
fn check(harness: &mut H, path: &str) {
    let name = path.rsplit('/').next().unwrap();
    toggle(harness, &format!("Import {name}"));
}

fn toggle(harness: &mut H, label: &str) {
    let checkbox = |h: &H, act: fn(&egui_kittest::Node<'_>)| {
        act(&h
            .get_by_label("Project files")
            .get_by_role_and_label(Role::CheckBox, label));
    };
    // The list may be longer than its share of the panel.
    checkbox(harness, |n| n.scroll_to_me());
    harness.run();
    checkbox(harness, |n| n.click());
    harness.run();
    settle(harness);
}

fn state(harness: &mut H, label: &str) -> Option<bool> {
    let row = region(harness, "Project files").query_by_role_and_label(Role::CheckBox, label)?;
    Some(row.accesskit_node().toggled() == Some(Toggled::True))
}

fn checked(harness: &mut H, path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap();
    state(harness, &format!("Import {name}")).expect("a checkbox")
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
    let (_td, mut harness, shell) = fixture_shell();
    let before = text_of(&harness, &shell);
    assert_eq!(item_text_normal(&harness), Rgba::parse("#cad3f5").unwrap());
    assert!(checked(&mut harness, MACCHIATO));
    assert!(!checked(&mut harness, MOCHA));
    check(&mut harness, MACCHIATO);
    check(&mut harness, MOCHA);
    let on = format!("import '{MOCHA}'");
    let off = format!("import '{MACCHIATO}'");
    let expected = before
        .replace(&format!("// {on}"), &on)
        .replace(&off, &format!("// {off}"));
    assert_ne!(expected, before);
    assert_eq!(text_of(&harness, &shell), expected);
    assert!(!checked(&mut harness, MACCHIATO));
    assert!(checked(&mut harness, MOCHA));
    settle(&mut harness);
    assert_eq!(item_text_normal(&harness), Rgba::parse("#cdd6f4").unwrap());
}

#[test]
fn one_undo_step_per_toggle() {
    let (_td, mut harness, shell) = fixture_shell();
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

/// Opens the menu of a file row with the keyboard and takes its entry.
fn go_to_import(harness: &mut H, file: &str) {
    region(harness, "Project files").get_by_label(file).focus();
    harness.run();
    harness.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    harness.run();
    harness.get_by_label("Go to import in shell.nss");
    harness.key_press(Key::Enter);
    harness.run();
}

#[test]
fn a_file_row_leads_to_its_import() {
    let (_td, mut harness, shell) = fixture_shell();
    go_to_import(&mut harness, "catppuccin-macchiato-blue.nss");
    let (file, entry) = harness.state_mut().current_entry().expect("selected");
    assert_eq!(file, shell);
    assert!(entry.syntax().text().to_string().contains(MACCHIATO));
    harness
        .get_by_label("Inspector")
        .get_by_role_and_label(Role::CheckBox, "Enabled");
}

/// An import that is off is only a comment: it is shown in the text, but it is no entry.
#[test]
fn a_file_row_leads_to_its_switched_off_import() {
    let (_td, mut harness, shell) = fixture_shell();
    go_to_import(&mut harness, "catppuccin-mocha-blue.nss");
    assert!(harness.state().selection().is_none());
    assert_eq!(harness.state().active(), Some(shell.as_path()));
    let at = text_of(&harness, &shell).find("// import 'themes/catppuccin-mocha");
    assert_eq!(harness.state().caret_byte(), at);
}

#[test]
fn escape_closes_a_file_rows_menu_and_goes_back_to_the_row() {
    let (_td, mut harness, _) = fixture_shell();
    let focused = |h: &H| h.ctx.memory(|m| m.focused());
    region(&mut harness, "Project files")
        .get_by_label("goto.nss")
        .focus();
    harness.run();
    let row = focused(&harness);
    harness.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    harness.run();
    harness.key_press(Key::Escape);
    harness.run();
    assert!(
        harness
            .query_by_label("Go to import in shell.nss")
            .is_none()
    );
    assert_eq!(focused(&harness), row);
}

#[test]
fn shell_nss_has_no_checkbox_and_the_names_line_up() {
    let (_td, mut harness) = project(&[
        ("shell.nss", b"import 'a.nss'\n"),
        ("a.nss", b"import 'shell.nss'\n"),
        ("b.nss", b""),
    ]);
    assert_eq!(state(&mut harness, "Import a.nss"), Some(true));
    assert_eq!(state(&mut harness, "Import shell.nss"), None);
    assert_eq!(state(&mut harness, "Import b.nss"), None);
    let left = |name: &str| {
        let row = harness.get_by_label("Project files").get_by_label(name);
        row.rect().left()
    };
    assert_eq!(left("a.nss"), left("shell.nss"));
    assert_eq!(left("a.nss"), left("b.nss"));
}

#[test]
fn imports_without_one_file_are_in_a_group() {
    let shell = "import 'a.nss'\nimport 'twice.nss'\n// import \"TWICE.nss\"\nimport app.dir\nimport 'notes.txt'\n// import 'gone.nss'\n";
    let (td, mut harness) = project(&[
        ("shell.nss", shell.as_bytes()),
        ("a.nss", b""),
        ("twice.nss", b""),
        ("notes.txt", b""),
    ]);
    let file = td.path().join("shell.nss");
    assert_eq!(state(&mut harness, "Import a.nss"), Some(true));
    assert_eq!(state(&mut harness, "Import twice.nss"), None);
    // Nothing that is on is missing: closed.
    assert_eq!(
        state(&mut harness, "Import twice.nss (shell.nss, line 2)"),
        None
    );
    harness.get_by_label("other imports (5)").click();
    harness.run();
    let all = [
        ("Import twice.nss (shell.nss, line 2)", true),
        ("Import TWICE.nss (shell.nss, line 3)", false),
        ("Import app.dir (shell.nss, line 4)", true),
        ("Import notes.txt (shell.nss, line 5)", true),
        ("Import gone.nss (shell.nss, line 6)", false),
    ];
    for (label, on) in all {
        assert_eq!(state(&mut harness, label), Some(on), "{label}");
    }
    // Each switches its own line.
    toggle(&mut harness, "Import TWICE.nss (shell.nss, line 3)");
    let expected = shell.replace("// import \"TWICE", "import \"TWICE");
    assert_eq!(text_of(&harness, &file), expected);
    // Its name leads to the entry.
    let files = region(&mut harness, "Project files");
    files
        .get_by_role_and_label(Role::Button, "TWICE.nss (line 3)")
        .click();
    harness.run();
    let (_, entry) = harness.state_mut().current_entry().expect("selected");
    assert_eq!(entry.syntax().text().to_string(), "import \"TWICE.nss\"");
}

#[test]
fn a_missing_import_opens_the_group_and_is_marked() {
    let (_td, mut harness) = project(&[("shell.nss", b"import 'gone.nss'\n")]);
    harness
        .get_by_label("Project files")
        .get_by_label("other imports (1, 1 missing)");
    assert_eq!(
        state(&mut harness, "Import gone.nss (shell.nss, line 1)"),
        Some(true)
    );
    harness
        .get_by_label("Project files")
        .get_by_label("gone.nss (missing)");
}

/// What a switched-off file imports keeps its checkbox, and a stray copy of `shell.nss` takes
/// none away.
#[test]
fn imports_of_files_shell_does_not_reach() {
    let (td, mut harness) = project(&[
        ("shell.nss", b"import 'a.nss'\n"),
        ("a.nss", b"import 'b.nss'\n"),
        ("b.nss", b""),
        ("copy.nss", b"import 'a.nss'\nimport 'gone.nss'\n"),
    ]);
    toggle(&mut harness, "Import a.nss");
    assert_eq!(
        text_of(&harness, &td.path().join("shell.nss")),
        "// import 'a.nss'\n"
    );
    assert_eq!(state(&mut harness, "Import a.nss"), Some(false));
    assert_eq!(state(&mut harness, "Import b.nss"), Some(true));
    assert!(harness.query_by_label_contains("other imports").is_none());
}

#[test]
fn the_menus_and_the_files_show_in_a_small_window() {
    let (_td, mut harness, _) = fixture_shell();
    harness.set_size(vec2(760.0, 560.0));
    harness.run();
    for (part, rows) in [
        ("Outline", &["menus", "Pin/Unpin", "More options"][..]),
        ("Project files", &["develop.nss"][..]),
    ] {
        for label in rows {
            let row = region(&mut harness, part).get_by_label(label).rect();
            let status = harness.get_by_label("Status bar");
            let status = status.get_by_role(Role::Label).rect();
            assert!(row.bottom() <= status.top(), "{label}: {row:?} {status:?}");
        }
    }
}

#[test]
fn a_toggle_for_another_import_does_nothing() {
    let (_td, mut harness, shell) = fixture_shell();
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
    let (_td, mut harness, shell) = fixture_shell();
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

fn outline_row(harness: &mut H, label: &str) -> Rect {
    region(harness, "Outline").get_by_label(label).rect()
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
    let p = outline_row(&mut harness, "p");
    let q = outline_row(&mut harness, "q2");
    pointer_to(&mut harness, p.center());
    button(&mut harness, p.center(), true);
    pointer_to(&mut harness, p.center() + vec2(12.0, 0.0));
    let to = Pos2::new(q.center().x, q.bottom() - q.height() * 0.25);
    pointer_to(&mut harness, to);
    button(&mut harness, to, false);
    harness.step();
    // An import toggle.
    settle(&mut harness);
    region(&mut harness, "Project files")
        .get_by_role_and_label(Role::CheckBox, "Import x.nss")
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
