//! Project files changing behind the editor's back with the real watcher, unreadable files, and
//! undo and save of an entry moved between two files.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::*;
use eframe::egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
use nss_editor::document::EditKind;
use nss_model::Root;
use nss_model::edit::TextEdit;
use nss_model::edit_entries::{Container, move_entry_between};

const SHELL: &str = "import 'imports/b.nss'\nitem(title='a' cmd='x')\n";
const B: &str = "item(title='b' cmd='y')\n";

fn two_files() -> (tempfile::TempDir, H, PathBuf, PathBuf) {
    let (td, h) = project(&[
        ("shell.nss", SHELL.as_bytes()),
        ("imports/b.nss", B.as_bytes()),
    ]);
    let shell = td.path().join("shell.nss");
    let b = td.path().join("imports").join("b.nss");
    (td, h, shell, b)
}

fn text(h: &H, file: &Path) -> Option<String> {
    let doc = h.state().workspace().unwrap().doc(file)?;
    Some(doc.text().to_string())
}

fn disk_text(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap()
}

fn ctrl(h: &mut H, key: Key) {
    h.key_press_modifiers(Modifiers::COMMAND, key);
    h.step();
}

/// Runs frames until `done` or for at most five seconds.
fn wait(h: &mut H, what: &str, done: impl Fn(&H) -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !done(h) {
        assert!(Instant::now() < end, "timed out: {what}");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_replaced_folder_is_still_watched() {
    let (td, mut h, _, b) = two_files();
    let imports = td.path().join("imports");
    std::fs::remove_dir_all(&imports).unwrap();
    std::fs::create_dir(&imports).unwrap();
    std::fs::write(&b, "// two\n").unwrap();
    wait(&mut h, "the new folder", |h| {
        text(h, &b).as_deref() == Some("// two\n")
    });
    std::fs::write(&b, "// three\n").unwrap();
    wait(&mut h, "a later change", |h| {
        text(h, &b).as_deref() == Some("// three\n")
    });
}

#[test]
fn renamed_and_new_folders_are_followed() {
    let (td, mut h, _, b) = two_files();
    std::fs::rename(td.path().join("imports"), td.path().join("imports2")).unwrap();
    let moved = td.path().join("imports2").join("b.nss");
    wait(&mut h, "the renamed folder", |h| {
        text(h, &b).is_none() && text(h, &moved).is_some()
    });
    let deep = td.path().join("x").join("y");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("n.nss"), "// n\n").unwrap();
    wait(&mut h, "a file in a new folder", |h| {
        text(h, &deep.join("n.nss")).is_some()
    });
    std::fs::write(deep.join("n.nss"), "// n2\n").unwrap();
    wait(&mut h, "a change there", |h| {
        text(h, &deep.join("n.nss")).as_deref() == Some("// n2\n")
    });
}

#[test]
fn unreadable_file_is_in_problems_and_the_tree() {
    let (_td, mut h) = project(&[
        ("shell.nss", b"import 'b.nss'\n"),
        ("b.nss", b"item(title='caf\xe9')\n"),
    ]);
    h.get_by_label("Problems")
        .get_by_label_contains("b.nss  error  can't be read: file is not valid UTF-8");
    region(&mut h, "Project files")
        .get_by_label("b.nss")
        .click();
    h.run();
    assert!(h.state().active().is_none(), "nothing to open");
}

#[test]
fn ctrl_s_asks_about_a_change_nobody_reported() {
    let (_td, mut h, shell, _) = two_files();
    h.state_mut().open_file(&shell);
    h.run();
    type_in_editor(&mut h, "// mine\n");
    // Written and saved over before any event could arrive.
    std::fs::write(&shell, "// theirs\n").unwrap();
    ctrl(&mut h, Key::S);
    h.run();
    assert_eq!(disk_text(&shell), "// theirs\n");
    h.get_by_label("Keep mine").click();
    h.run();
    ctrl(&mut h, Key::S);
    assert!(disk_text(&shell).contains("// mine"));
}

/// The item of shell.nss moved to the end of b.nss, as a drop does.
fn move_a_to_b(h: &mut H, shell: &Path, b: &Path) {
    let source = Root::parse(SHELL).0;
    let entry = source.entries().last().unwrap();
    let mv = move_entry_between(&entry, &Container::Root(Root::parse(B).0), 1).unwrap();
    h.state_mut().edit_two_files(mv, shell, b).unwrap();
    h.run();
    assert!(!text(h, shell).unwrap().contains("title='a'"));
    assert!(text(h, b).unwrap().contains("title='a'"));
}

#[test]
fn a_move_is_undone_and_redone_in_both_files() {
    for active_is_source in [true, false] {
        let (_td, mut h, shell, b) = two_files();
        move_a_to_b(&mut h, &shell, &b);
        let moved = (text(&h, &shell), text(&h, &b));
        let active = if active_is_source { &shell } else { &b };
        h.state_mut().open_file(active);
        h.run();
        ctrl(&mut h, Key::Z);
        assert_eq!(text(&h, &shell).as_deref(), Some(SHELL));
        assert_eq!(text(&h, &b).as_deref(), Some(B));
        ctrl(&mut h, Key::Y);
        assert_eq!((text(&h, &shell), text(&h, &b)), moved);
        ctrl(&mut h, Key::Z);
        assert_eq!(text(&h, &shell).as_deref(), Some(SHELL));
    }
}

#[test]
fn undoing_a_move_waits_for_later_edits_of_the_other_file() {
    let (_td, mut h, shell, b) = two_files();
    move_a_to_b(&mut h, &shell, &b);
    let edit = |_: &Root| {
        vec![TextEdit {
            range: rowan::TextRange::empty(0.into()),
            insert: "// later\n".into(),
        }]
    };
    h.state_mut()
        .edit_file(&shell, EditKind::Other, edit)
        .unwrap();
    let before = (text(&h, &shell), text(&h, &b));
    h.state_mut().open_file(&b);
    h.run();
    ctrl(&mut h, Key::Z);
    assert_eq!((text(&h, &shell), text(&h, &b)), before);
    h.run();
    assert!(status_text(&h).contains("undo the later changes in shell.nss first"));
    // In the other file that change is next, then the move, in both.
    h.state_mut().open_file(&shell);
    h.run();
    ctrl(&mut h, Key::Z);
    ctrl(&mut h, Key::Z);
    assert_eq!(text(&h, &shell).as_deref(), Some(SHELL));
    assert_eq!(text(&h, &b).as_deref(), Some(B));
}

#[test]
fn undo_never_loses_an_entry_whose_other_file_is_gone() {
    // The file it came from is gone: undoing here would delete the entry.
    let (_td, mut h, shell, b) = two_files();
    move_a_to_b(&mut h, &shell, &b);
    let ws = h.state_mut().workspace_mut().unwrap();
    ws.save(&shell).unwrap();
    std::fs::remove_file(&shell).unwrap();
    ws.rescan();
    assert!(ws.doc(&shell).is_none());
    h.state_mut().open_file(&b);
    h.run();
    ctrl(&mut h, Key::Z);
    assert!(text(&h, &b).unwrap().contains("title='a'"));
    // The file it went to is gone: undoing here brings it back.
    let (_td, mut h, shell, b) = two_files();
    move_a_to_b(&mut h, &shell, &b);
    let ws = h.state_mut().workspace_mut().unwrap();
    ws.save(&b).unwrap();
    std::fs::remove_file(&b).unwrap();
    ws.rescan();
    h.state_mut().open_file(&shell);
    h.run();
    ctrl(&mut h, Key::Z);
    assert_eq!(text(&h, &shell).as_deref(), Some(SHELL));
}

#[test]
fn saving_one_side_of_a_move_never_loses_the_entry_on_disk() {
    let (_td, mut h, shell, b) = two_files();
    move_a_to_b(&mut h, &shell, &b);
    h.state_mut().open_file(&shell);
    h.run();
    ctrl(&mut h, Key::S);
    assert!(disk_text(&b).contains("title='a'"), "saved first");
    assert!(!disk_text(&shell).contains("title='a'"));
    // Undone, it is the other way round.
    ctrl(&mut h, Key::Z);
    h.state_mut().open_file(&b);
    h.run();
    ctrl(&mut h, Key::S);
    assert_eq!(
        (disk_text(&shell).as_str(), disk_text(&b).as_str()),
        (SHELL, B)
    );
}

#[test]
fn the_source_of_a_move_is_not_saved_when_the_target_cannot_be() {
    let (_td, mut h, shell, b) = two_files();
    move_a_to_b(&mut h, &shell, &b);
    std::fs::write(&b, "// theirs\n").unwrap();
    let ws = h.state_mut().workspace_mut().unwrap();
    let e = ws.save(&shell).unwrap_err().to_string();
    assert!(e.contains("b.nss"), "{e}");
    assert_eq!(disk_text(&shell), SHELL);
    assert_eq!(ws.save_all().len(), 2);
    assert_eq!(disk_text(&shell), SHELL);
}
