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
    set_property(&m, "title", NewValue::Raw("'Dev'".into())).unwrap()
}

#[test]
fn form_edit_right_after_typing() {
    let (td, mut harness) = fixture();
    open_develop(&mut harness);
    harness.state_mut().set_cursor_byte(0);
    harness.run();
    hold_refresh(&mut harness);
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
            range: TextRange::at(r.start(), 5.into()),
            insert: "menu (".into(),
        }]
    })
    .unwrap();
    let (_, entry) = app.current_entry().unwrap();
    assert!(matches!(entry, Entry::Menu(_)));
    // The selection is the re-selected entry: same start, one byte longer.
    let after = app.selection().unwrap().range;
    assert_eq!(
        after,
        TextRange::at(moved.start(), moved.len() + rowan::TextSize::new(1))
    );
    assert_eq!(entry.syntax().text_range(), after);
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
fn edit_two_files_changes_nothing_when_a_half_fails() {
    let (td, mut harness) = project(&[
        (
            "shell.nss",
            b"item(title='a')
import 'imports/b.nss'
",
        ),
        (
            "imports/b.nss",
            b"item(title='b')
",
        ),
    ]);
    let (a, b) = (
        td.path().join("shell.nss"),
        td.path().join("imports").join("b.nss"),
    );
    let at = |start: u32, end: u32, text: &str| TextEdit {
        range: TextRange::new(start.into(), end.into()),
        insert: text.into(),
    };
    let app = harness.state_mut();
    app.open_file(&a);
    let range = TextRange::new(0.into(), 15.into());
    let sel = Selection {
        file: a.clone(),
        range,
    };
    app.select(sel.clone());
    let text_of = |app: &nss_editor::app::App, p: &std::path::Path| {
        app.workspace().unwrap().doc(p).unwrap().text().to_string()
    };
    let (ta, tb) = (text_of(app, &a), text_of(app, &b));
    let nowhere = td.path().join("nope.nss");
    let failing = [
        // The target is not a document.
        (vec![at(0, 15, "")], vec![at(0, 0, "x")], nowhere),
        // A target edit past the end of the text.
        (vec![at(0, 15, "")], vec![at(100, 101, "x")], b.clone()),
        // Overlapping target edits.
        (
            vec![at(0, 15, "")],
            vec![at(0, 5, "x"), at(3, 8, "y")],
            b.clone(),
        ),
    ];
    for (source, target, target_path) in failing {
        let mv = nss_model::edit_entries::FileMove { source, target };
        assert!(app.edit_two_files(mv, &a, &target_path).is_err());
        assert_eq!(text_of(app, &a), ta);
        assert_eq!(text_of(app, &b), tb);
        let ws = app.workspace_mut().unwrap();
        // Nothing to undo and, above all, nothing to redo into a half-applied move.
        assert!(!ws.doc_mut(&a).unwrap().undo());
        assert!(!ws.doc_mut(&a).unwrap().redo());
        assert!(!ws.doc_mut(&b).unwrap().redo());
        assert_eq!(app.selection(), Some(&sel));
    }

    // Both halves valid: applied, one undo step in each file.
    let mv = nss_model::edit_entries::FileMove {
        source: vec![at(0, 15, "")],
        target: vec![at(
            16,
            16,
            "item(title='a')
",
        )],
    };
    app.edit_two_files(mv, &a, &b).unwrap();
    assert_eq!(
        text_of(app, &a),
        "
import 'imports/b.nss'
"
    );
    assert_eq!(
        text_of(app, &b),
        "item(title='b')
item(title='a')
"
    );
    let ws = app.workspace_mut().unwrap();
    assert!(ws.doc_mut(&a).unwrap().undo() && ws.doc_mut(&b).unwrap().undo());
    assert_eq!(text_of(app, &a), ta);
    assert_eq!(text_of(app, &b), tb);
}
