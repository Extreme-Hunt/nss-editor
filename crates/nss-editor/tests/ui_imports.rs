//! Import checkboxes in the Files tab and the inspector, and every editing action on a CRLF file
//! with a BOM.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use common::*;
use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::{Selection, Tab};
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

const USED: &str = "Shell uses this file";

/// Clicks the checkbox of the file `path` (`themes/x.nss`).
fn check(harness: &mut H, path: &str) {
    show_file(harness, path);
    toggle(harness, USED);
}

fn toggle(harness: &mut H, label: &str) {
    let checkbox = |h: &H, act: fn(&egui_kittest::Node<'_>)| {
        act(&h
            .get_by_label("File")
            .get_by_role_and_label(Role::CheckBox, label));
    };
    checkbox(harness, |n| n.scroll_to_me());
    harness.run();
    checkbox(harness, |n| n.click());
    harness.run();
    settle(harness);
}

/// The checkbox `label` of what is shown in Files.
fn state(harness: &H, label: &str) -> Option<bool> {
    let file = harness.get_by_label("File");
    let row = file.query_by_role_and_label(Role::CheckBox, label)?;
    Some(row.accesskit_node().toggled() == Some(Toggled::True))
}

fn checked(harness: &mut H, path: &str) -> bool {
    show_file(harness, path);
    state(harness, USED).expect("a checkbox")
}

/// The row of the chosen file.
fn row<'h>(harness: &'h H, name: &'h str) -> egui_kittest::Node<'h> {
    harness.get_by_role_and_label(Role::ListBoxOption, name)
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
    show_file(harness, file);
    row(harness, file.rsplit('/').next().unwrap()).focus();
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
    go_to_import(&mut harness, MACCHIATO);
    let (file, entry) = harness.state_mut().current_entry().expect("selected");
    assert_eq!(file, shell);
    assert!(entry.syntax().text().to_string().contains(MACCHIATO));
    harness
        .get_by_label("Details panel")
        .get_by_role_and_label(Role::CheckBox, "Enabled");
}

/// An import that is off is only a comment: it is shown in the text, but it is no entry.
#[test]
fn a_file_row_leads_to_its_switched_off_import() {
    let (_td, mut harness, shell) = fixture_shell();
    go_to_import(&mut harness, MOCHA);
    assert!(harness.state().selection().is_none());
    assert_eq!(harness.state().active(), Some(shell.as_path()));
    let at = text_of(&harness, &shell).find("// import 'themes/catppuccin-mocha");
    assert_eq!(harness.state().caret_byte(), at);
}

#[test]
fn escape_closes_a_file_rows_menu_and_goes_back_to_the_row() {
    let (_td, mut harness, _) = fixture_shell();
    let focused = |h: &H| h.ctx.memory(|m| m.focused());
    show_file(&mut harness, "imports/goto.nss");
    row(&harness, "goto.nss").focus();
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
    for (file, on) in [("a.nss", Some(true)), ("shell.nss", None), ("b.nss", None)] {
        show_file(&mut harness, file);
        assert_eq!(state(&harness, USED), on, "{file}");
    }
    let left = |name: &str| row(&harness, name).rect().left();
    assert_eq!(left("a.nss"), left("shell.nss"));
    assert_eq!(left("a.nss"), left("b.nss"));
}

#[test]
fn imports_without_one_file_have_their_place() {
    let shell = "import 'a.nss'\nimport 'twice.nss'\n// import \"TWICE.nss\"\nimport app.dir\nimport 'notes.txt'\n// import 'gone.nss'\n";
    let (td, mut harness) = project(&[
        ("shell.nss", shell.as_bytes()),
        ("a.nss", b""),
        ("twice.nss", b""),
        ("notes.txt", b""),
    ]);
    let file = td.path().join("shell.nss");
    show_file(&mut harness, "a.nss");
    assert_eq!(state(&harness, USED), Some(true));
    // Of the file that two lines import, each switches its own.
    show_file(&mut harness, "twice.nss");
    assert_eq!(state(&harness, USED), None);
    let (second, third) = ("Imported in shell.nss:2", "Imported in shell.nss:3");
    assert_eq!(state(&harness, second), Some(true));
    assert_eq!(state(&harness, third), Some(false));
    // Nothing that is on is missing.
    click_in_list(&mut harness, "Project", "Other imports");
    let others = list_rows(&harness, "Files in folder");
    let others: Vec<_> = others.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(others, ["app.dir", "notes.txt", "gone.nss"]);
    for (name, on) in [("app.dir", true), ("notes.txt", true), ("gone.nss", false)] {
        click_in_list(&mut harness, "Files in folder", name);
        assert_eq!(state(&harness, "Import it"), Some(on), "{name}");
    }
    show_file(&mut harness, "twice.nss");
    toggle(&mut harness, third);
    let expected = shell.replace("// import \"TWICE", "import \"TWICE");
    assert_eq!(text_of(&harness, &file), expected);
    // Its place leads to the entry.
    harness.get_by_label("shell.nss:3").click();
    harness.run();
    let (_, entry) = harness.state_mut().current_entry().expect("selected");
    assert_eq!(entry.syntax().text().to_string(), "import \"TWICE.nss\"");
}

#[test]
fn a_missing_import_is_marked_in_its_folder() {
    let (_td, mut harness) = project(&[("shell.nss", b"import 'gone.nss'\n")]);
    show_file(&mut harness, "gone.nss");
    let rows = list_rows(&harness, "Project");
    assert!(rows[1].1.starts_with("Missing"), "{rows:?}");
    assert_eq!(state(&harness, "Import it"), Some(true));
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
    check(&mut harness, "a.nss");
    assert_eq!(
        text_of(&harness, &td.path().join("shell.nss")),
        "// import 'a.nss'\n"
    );
    assert!(!checked(&mut harness, "a.nss"));
    assert!(checked(&mut harness, "b.nss"));
    assert!(harness.query_by_label("Other imports").is_none());
}

#[test]
fn the_menus_and_the_files_show_in_a_small_window() {
    let (_td, mut harness, _) = fixture_shell();
    harness.set_size(vec2(760.0, 560.0));
    harness.run();
    for label in ["Open, Windows", "Open with, Windows"] {
        region(&mut harness, "Columns");
        above_status(&harness, label);
    }
    open_tab(&mut harness, Tab::Files);
    click_in_list(&mut harness, "Project", "imports");
    above_status(&harness, "develop.nss");
}

fn above_status(harness: &H, label: &str) {
    let row = harness.get_by_label(label).rect();
    let status = harness.get_by_label("Status bar");
    let status = status.get_by_role(Role::Label).rect();
    assert!(row.bottom() <= status.top(), "{label}: {row:?} {status:?}");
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
        .get_by_label("Details panel")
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

fn column_rect(harness: &mut H, label: &str) -> Rect {
    menu_row(harness, label).rect()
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
        .get_by_label("Details panel")
        .get_by_label("title")
        .get_by_label("title value")
        .focus();
    harness.run();
    harness
        .get_by_label("Details panel")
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
    // A move: drag p below q2 (the text is p, q2, New entry, then the menu).
    let p = column_rect(&mut harness, "p");
    let q = column_rect(&mut harness, "q2");
    pointer_to(&mut harness, p.center());
    button(&mut harness, p.center(), true);
    pointer_to(&mut harness, p.center() + vec2(12.0, 0.0));
    let to = Pos2::new(q.center().x, q.bottom() - q.height() * 0.25);
    pointer_to(&mut harness, to);
    button(&mut harness, to, false);
    harness.step();
    // An import toggle.
    settle(&mut harness);
    check(&mut harness, "x.nss");

    let doc = text_of(&harness, &f);
    assert_eq!(
        doc,
        "// import 'x.nss'\r\nitem(title='q2')\r\nitem(title='p')\r\nitem(title='New entry')\r\nmenu(title='m') {\r\n    item(title='a')\r\n}\r\n"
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
