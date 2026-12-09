//! The editor's edit path: model-planned edits on the live document text, one
//! undo step per action, the selection kept on its entry.

mod common;

use std::time::{Duration, Instant};

use common::*;
use nss_editor::app::Selection;
use nss_editor::document::EditKind;
use nss_model::edit::{NewValue, TextEdit, set_property};
use nss_model::{Entry, Root};
use rowan::TextRange;

fn develop_menu(root: &Root) -> Entry {
    root.entries()
        .find(|e| matches!(e, Entry::Menu(_)))
        .expect("a menu")
}

fn set_menu_title(root: &Root) -> Vec<TextEdit> {
    let Entry::Menu(m) = develop_menu(root) else {
        unreachable!()
    };
    set_property(&m, "title", NewValue::Raw("'Dev'".into()))
}

#[test]
fn form_edit_right_after_typing() {
    let (td, mut harness) = fixture();
    open_develop(&mut harness);
    harness.state_mut().set_cursor_byte(0);
    harness.run();
    type_in_editor(&mut harness, "item(title='x')\n");
    let path = develop(&td);
    // No frame step in between: the workspace refresh has not run.
    assert!(harness.state().workspace().unwrap().refresh_pending());
    harness
        .state_mut()
        .edit_file(&path, EditKind::Other, set_menu_title)
        .unwrap();
    let text = active_text(&harness);
    assert!(text.starts_with("item(title='x')\n"), "{text:?}");
    assert!(text.contains("menu(mode=\"multiple\" title='Dev' sep=sep.bottom"));
}

#[test]
fn form_edit_undo_is_exact() {
    let (td, mut harness) = fixture();
    open_develop(&mut harness);
    let path = develop(&td);
    let before = active_text(&harness);
    harness
        .state_mut()
        .edit_file(&path, EditKind::Other, set_menu_title)
        .unwrap();
    assert_ne!(active_text(&harness), before);
    let ws = harness.state_mut().workspace_mut().unwrap();
    assert!(ws.doc_mut(&path).unwrap().undo());
    assert_eq!(active_text(&harness), before);

    // Five typing edits within one second are one undo step.
    let t0 = Instant::now();
    let doc = harness
        .state_mut()
        .workspace_mut()
        .unwrap()
        .doc_mut(&path)
        .unwrap();
    for i in 0..5u64 {
        let edit = TextEdit {
            range: TextRange::empty(0.into()),
            insert: "a".into(),
        };
        doc.apply_as(
            &[edit],
            EditKind::Typing,
            t0 + Duration::from_millis(100 * i),
        )
        .unwrap();
    }
    assert!(doc.text().starts_with("aaaaa"));
    assert!(doc.undo());
    assert_eq!(doc.text(), before);
}

#[test]
fn selection_follows_entry() {
    let (td, mut harness) = fixture();
    open_develop(&mut harness);
    let path = develop(&td);
    let app = harness.state_mut();
    let sel = {
        let doc = app.workspace_mut().unwrap().doc_mut(&path).unwrap();
        develop_menu(&doc.parsed().root).syntax().text_range()
    };
    app.select(Selection {
        file: path.clone(),
        range: sel,
    });
    app.edit_file(&path, EditKind::Other, |_| {
        vec![TextEdit {
            range: TextRange::empty(0.into()),
            insert: "// new first line\n".into(),
        }]
    })
    .unwrap();
    let moved = app.selection().unwrap().range;
    assert_eq!(
        moved,
        TextRange::at(sel.start() + rowan::TextSize::new(18), sel.len())
    );
    let (_, entry) = app.current_entry().unwrap();
    assert_eq!(entry.syntax().text_range(), moved);

    // An edit replacing the selection's start selects the entry at the edit.
    app.edit_file(&path, EditKind::Other, |root| {
        let r = develop_menu(root).syntax().text_range();
        vec![TextEdit {
            range: TextRange::at(r.start(), 4.into()),
            insert: "menu".into(),
        }]
    })
    .unwrap();
    let (_, entry) = app.current_entry().unwrap();
    assert!(matches!(entry, Entry::Menu(_)));
}

#[test]
fn edit_file_edge_cases() {
    let (td, mut harness) = fixture();
    open_develop(&mut harness);
    let path = develop(&td);
    let before = active_text(&harness);
    let app = harness.state_mut();
    // Empty edits are a no-op with no undo step.
    app.edit_file(&path, EditKind::Other, |_| Vec::new())
        .unwrap();
    assert!(!app.workspace_mut().unwrap().doc_mut(&path).unwrap().undo());
    // An unknown file is an error, not a panic.
    let nowhere = td.path().join("nope.nss");
    assert!(
        app.edit_file(&nowhere, EditKind::Other, |_| Vec::new())
            .is_err()
    );
    assert_eq!(active_text(&harness), before);
}

#[test]
fn edit_two_files_undoes_the_first_half_when_the_second_fails() {
    let (td, mut harness) = fixture();
    open_develop(&mut harness);
    let path = develop(&td);
    let before = active_text(&harness);
    let insert = |text: &str| TextEdit {
        range: TextRange::empty(0.into()),
        insert: text.into(),
    };
    let mv = nss_model::edit_entries::FileMove {
        source: vec![insert("// moved\n")],
        target: vec![insert("x")],
    };
    let nowhere = td.path().join("nope.nss");
    let app = harness.state_mut();
    assert!(app.edit_two_files(mv, &path, &nowhere).is_err());
    assert_eq!(active_text(&harness), before);
}
