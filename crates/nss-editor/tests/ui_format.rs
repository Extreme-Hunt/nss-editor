//! Edit -> Format document (Shift+Alt+F), Format all project files, and format on save.

mod common;

use std::path::Path;
use std::time::Instant;

use common::*;
use eframe::egui::{Event, Key, Modifiers};
use nss_editor::app::App;
use nss_editor::config::{IndentSetting, Settings, load_settings, save_settings};
use nss_editor::document::EditKind;
use nss_model::edit::apply_edits;
use nss_model::format::{FormatError, FormatOptions, Indent, format};

/// Trailing spaces and two extra blank lines: not in the house style.
const MESSY: &str = "menu(title='m')\n{\n\titem(title='a')   \n\n\n\n\titem(title='b')\n}\n";
/// An unclosed `menu(`: a parse error.
const BROKEN: &str = "menu(title='m'\n{\n\titem(title='a')   \n}\n";

fn formatted(src: &str, indent: Indent) -> String {
    let edits = format(src, &FormatOptions { indent }).unwrap();
    apply_edits(src, &edits).unwrap()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn doc_text(h: &H, path: &Path) -> String {
    h.state()
        .workspace()
        .unwrap()
        .doc(path)
        .unwrap()
        .text()
        .to_string()
}

fn is_dirty(h: &H, path: &Path) -> bool {
    h.state().workspace().unwrap().doc(path).unwrap().is_dirty()
}

fn open_shell(src: &str) -> (tempfile::TempDir, H, std::path::PathBuf) {
    let (td, mut h) = project(&[("shell.nss", src.as_bytes())]);
    open_in_tree(&mut h, "shell.nss");
    let file = td.path().join("shell.nss");
    (td, h, file)
}

/// Presses Shift+Alt+F as a real window does: egui-winit sends the key and its text `F` in one
/// frame (it holds text back only for Ctrl/Cmd). The harness's own key presses carry no text.
fn format_key(h: &mut H) {
    let modifiers = Modifiers::SHIFT.plus(Modifiers::ALT);
    let key = |pressed| Event::Key {
        key: Key::F,
        physical_key: Some(Key::F),
        pressed,
        repeat: false,
        modifiers,
    };
    h.input_mut()
        .events
        .extend([key(true), Event::Text("F".into()), key(false)]);
    h.run();
}

fn save_key(h: &mut H) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run();
}

#[test]
fn shift_alt_f_formats_in_one_undo_step() {
    let (_td, mut h, file) = open_shell(MESSY);
    let want = formatted(MESSY, Indent::Detect);
    assert_ne!(want, MESSY);
    // With the editor focused: the TextEdit sees neither the key nor its text.
    type_in_editor(&mut h, "");
    format_key(&mut h);
    assert_eq!(doc_text(&h, &file), want);
    assert!(is_dirty(&h, &file));

    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(doc_text(&h, &file).as_bytes(), MESSY.as_bytes());
    assert!(!is_dirty(&h, &file));
}

#[test]
fn an_already_formatted_file_is_left_alone() {
    let clean = formatted(MESSY, Indent::Detect);
    let (_td, mut h, file) = open_shell(&clean);
    format_key(&mut h);
    assert!(!is_dirty(&h, &file));
    assert!(
        !h.state()
            .workspace()
            .unwrap()
            .doc(&file)
            .unwrap()
            .can_undo()
    );
}

#[test]
fn the_indent_setting_is_used() {
    let spaces = MESSY.replace('\t', "    ");
    let (_td, mut h, file) = open_shell(&spaces);
    h.state_mut().set_indent(IndentSetting::Tabs);
    format_key(&mut h);
    assert_eq!(doc_text(&h, &file), formatted(&spaces, Indent::Tabs));
    assert!(doc_text(&h, &file).contains("\titem(title='b')"));
}

#[test]
fn parse_errors_change_nothing_and_say_why() {
    let (_td, mut h, file) = open_shell(BROKEN);
    format_key(&mut h);
    assert_eq!(doc_text(&h, &file), BROKEN);
    assert!(!is_dirty(&h, &file));
    assert!(
        !h.state()
            .workspace()
            .unwrap()
            .doc(&file)
            .unwrap()
            .can_undo()
    );
    let status = status_text(&h);
    assert!(status.contains("before formatting"), "{status}");
}

#[test]
fn format_on_save_is_off_by_default() {
    assert!(!Settings::default().format_on_save);
    let (_td, mut h, file) = open_shell(MESSY);
    assert!(!h.state().format_on_save());
    save_key(&mut h);
    assert_eq!(read(&file), MESSY);
    assert_eq!(doc_text(&h, &file), MESSY);
}

#[test]
fn format_on_save_saves_formatted_text_as_one_undo_step() {
    let (_td, mut h, file) = open_shell(MESSY);
    h.state_mut().set_format_on_save(true);
    save_key(&mut h);
    let want = formatted(MESSY, Indent::Detect);
    assert_eq!(read(&file), want);
    assert_eq!(doc_text(&h, &file), want);
    assert!(!is_dirty(&h, &file));

    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(doc_text(&h, &file), MESSY);
}

#[test]
fn format_on_save_with_errors_saves_unformatted() {
    let (_td, mut h, file) = open_shell(BROKEN);
    h.state_mut().set_format_on_save(true);
    let typed = format!("{BROKEN}// x\n");
    h.state_mut()
        .workspace_mut()
        .unwrap()
        .doc_mut(&file)
        .unwrap()
        .set_text(typed.clone(), EditKind::Typing, Instant::now());
    save_key(&mut h);
    assert_eq!(read(&file), typed);
    assert!(!is_dirty(&h, &file));
    let status = status_text(&h);
    assert!(!status.contains("Could not save"), "{status}");
    let Err(FormatError::ParseErrors { errors }) = format(&typed, &FormatOptions::default()) else {
        panic!("the text has parse errors");
    };
    let why = format!("Not formatted: fix {errors} errors first");
    assert!(status.contains(&why), "{status}");
}

#[test]
fn format_all_formats_open_and_closed_files_and_lists_the_skipped() {
    let ok = formatted(MESSY, Indent::Detect);
    let (td, mut h) = project(&[
        ("shell.nss", MESSY.as_bytes()),
        ("imports/closed.nss", MESSY.as_bytes()),
        ("imports/broken.nss", BROKEN.as_bytes()),
        ("imports/done.nss", ok.as_bytes()),
    ]);
    let shell = td.path().join("shell.nss");
    let closed = td.path().join("imports").join("closed.nss");
    let broken = td.path().join("imports").join("broken.nss");
    open_in_tree(&mut h, "shell.nss");
    // shell.nss has unsaved changes: it is formatted in the editor and left unsaved.
    let typed = format!("{MESSY}item(title='c')\n");
    h.state_mut()
        .workspace_mut()
        .unwrap()
        .doc_mut(&shell)
        .unwrap()
        .set_text(typed.clone(), EditKind::Typing, Instant::now());

    h.state_mut().format_all();
    h.run();

    assert_eq!(doc_text(&h, &shell), formatted(&typed, Indent::Detect));
    assert!(is_dirty(&h, &shell));
    assert_eq!(read(&shell), MESSY);
    // A file without unsaved changes ends formatted on disk.
    assert_eq!(read(&closed), ok);
    assert!(!is_dirty(&h, &closed));
    assert_eq!(read(&broken), BROKEN);
    assert_eq!(doc_text(&h, &broken), BROKEN);

    let status = status_text(&h);
    assert!(status.contains("Formatted 2 files"), "{status}");
    assert!(status.contains("skipped 1"), "{status}");
    assert!(status.contains("broken.nss"), "{status}");

    // The open file's format is one undo step on top of the unsaved text.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(doc_text(&h, &shell), typed);
}

#[test]
fn format_all_skips_a_file_changed_on_disk() {
    let (td, mut h) = project(&[
        ("shell.nss", MESSY.as_bytes()),
        ("imports/other.nss", MESSY.as_bytes()),
    ]);
    let other = td.path().join("imports").join("other.nss");
    // Rewritten behind the editor's back as something it cannot read (not UTF-8), with no
    // watcher event delivered: the document still holds the old text and looks clean.
    let foreign: &[u8] = b"item(title='caf\xe9')\n";
    std::fs::write(&other, foreign).unwrap();

    h.state_mut().format_all();
    h.run();

    assert_eq!(std::fs::read(&other).unwrap(), foreign);
    let status = status_text(&h);
    assert!(status.contains("other.nss (changed on disk)"), "{status}");
    assert!(status.contains("Formatted 1 file"), "{status}");
}

#[test]
fn a_note_survives_a_clean_save_with_format_on_save() {
    let clean = formatted(MESSY, Indent::Detect);
    let (_td, mut h, file) = open_shell(&clean);
    // Any passing remark: a stale import toggle leaves one.
    h.state_mut().toggle_import(&file, 99, "nope.nss", true);
    h.run();
    let note = status_text(&h);
    assert!(note.contains("try again"), "{note}");
    h.state_mut().set_format_on_save(true);
    save_key(&mut h);
    let status = status_text(&h);
    assert!(status.contains("try again"), "{status}");
}

#[test]
fn format_all_never_writes_through_a_link_out_of_the_project() {
    // A linked folder (a junction on Windows, which needs no privilege) holding a file outside.
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("linked.nss");
    std::fs::write(&target, MESSY).unwrap();
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), MESSY).unwrap();
    let link = td.path().join("elsewhere");
    #[cfg(windows)]
    assert!(make_junction(outside.path(), &link));
    #[cfg(unix)]
    make_link(outside.path(), &link, true);
    let mut h = harness(td.path());
    let linked = link.join("linked.nss");
    assert!(h.state().workspace().unwrap().doc(&linked).is_some());

    h.state_mut().format_all();
    h.run();

    assert_eq!(read(&target), MESSY);
    assert_eq!(
        read(&td.path().join("shell.nss")),
        formatted(MESSY, Indent::Detect)
    );
    let status = status_text(&h);
    assert!(status.contains("skipped 1"), "{status}");
    assert!(status.contains("linked.nss"), "{status}");
}

#[test]
fn format_settings_are_saved_and_old_files_load() {
    let td = tempfile::tempdir().unwrap();
    let cfg = td.path().join("cfg");
    std::fs::create_dir_all(&cfg).unwrap();
    // A settings file from before these settings existed.
    std::fs::write(cfg.join("settings.json"), r#"{"preview_pos":"Left"}"#).unwrap();
    let old = load_settings(&cfg);
    assert!(!old.format_on_save);
    assert_eq!(old.indent, IndentSetting::Detect);
    // An unknown indent is the default, not a failure to read the rest.
    std::fs::write(
        cfg.join("settings.json"),
        r#"{"preview_pos":"Left","indent":"Spaces7","format_on_save":true}"#,
    )
    .unwrap();
    let odd = load_settings(&cfg);
    assert_eq!(odd.indent, IndentSetting::Detect);
    assert!(odd.format_on_save);

    save_settings(&cfg, &Settings::default()).unwrap();
    let mut app = App::new(None, Some(cfg.clone()));
    app.set_indent(IndentSetting::Spaces4);
    app.set_format_on_save(true);
    let again = App::new(None, Some(cfg));
    assert_eq!(again.indent(), IndentSetting::Spaces4);
    assert!(again.format_on_save());
}

#[test]
fn indent_settings_map_to_the_formatter() {
    assert_eq!(IndentSetting::Detect.indent(), Indent::Detect);
    assert_eq!(IndentSetting::Tabs.indent(), Indent::Tabs);
    assert_eq!(IndentSetting::Spaces2.indent(), Indent::Spaces(2));
    assert_eq!(IndentSetting::Spaces4.indent(), Indent::Spaces(4));
    let labels: Vec<&str> = IndentSetting::ALL.iter().map(|i| i.label()).collect();
    assert_eq!(labels, ["Detect", "Tabs", "2 spaces", "4 spaces"]);
}

/// The line (0-based) the active editor's caret is on.
fn caret_line(h: &H, path: &Path) -> usize {
    let byte = h.state().caret_byte().expect("a caret");
    doc_text(h, path)[..byte].matches('\n').count()
}

/// MESSY indented with spaces, the caret at column 0 of its re-indented `item(title='b')` line.
fn caret_on_reindented_line() -> (tempfile::TempDir, H, std::path::PathBuf, usize) {
    let spaces = MESSY.replace('\t', "    ");
    let (td, mut h, file) = open_shell(&spaces);
    h.state_mut().set_indent(IndentSetting::Tabs);
    let col0 = spaces.find("    item(title='b')").unwrap();
    h.state_mut().set_cursor_byte(col0);
    h.run();
    let line = spaces[..col0].matches('\n').count();
    assert_eq!(caret_line(&h, &file), line);
    (td, h, file, line)
}

#[test]
fn the_caret_stays_on_its_line_through_format_document() {
    let (_td, mut h, file, line) = caret_on_reindented_line();
    format_key(&mut h);
    // Two blank lines went above it.
    assert_eq!(caret_line(&h, &file), line - 2);
    assert!(
        doc_text(&h, &file)
            .lines()
            .nth(line - 2)
            .unwrap()
            .contains("item(title='b')")
    );
}

#[test]
fn the_caret_stays_on_its_line_through_format_on_save() {
    let (_td, mut h, file, line) = caret_on_reindented_line();
    h.state_mut().set_format_on_save(true);
    save_key(&mut h);
    assert_eq!(caret_line(&h, &file), line - 2);
}

#[test]
fn a_mistyped_format_on_save_is_off_and_keeps_the_rest() {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(
        td.path().join("settings.json"),
        r#"{"preview_pos":"Left","indent":"Tabs","format_on_save":"yes"}"#,
    )
    .unwrap();
    let s = load_settings(td.path());
    assert!(!s.format_on_save);
    assert_eq!(s.indent, IndentSetting::Tabs);
    assert_eq!(s.preview_pos, nss_editor::config::PreviewPos::Left);
}
