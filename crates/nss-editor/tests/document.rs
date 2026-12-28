use std::path::Path;
use std::time::{Duration, Instant};

use nss_editor::document::{DiskChange, Document, EditKind, keep_crlf};
use nss_model::AstNode;
use nss_model::edit::TextEdit;
use nss_model::project::{Encoding, SourceFile};
use rowan::TextRange;

fn doc(text: &str) -> Document {
    Document::from_source(&disk(text))
}

/// `text` as read from a UTF-8 file.
fn disk(text: &str) -> SourceFile {
    SourceFile {
        path: "x.nss".into(),
        text: text.into(),
        encoding: Encoding::Utf8,
    }
}

fn ms(t0: Instant, n: u64) -> Instant {
    t0 + Duration::from_millis(n)
}

#[test]
fn typing_coalesces_within_one_second() {
    let t0 = Instant::now();
    let mut d = doc("");
    d.set_text("a".into(), EditKind::Typing, ms(t0, 0));
    d.set_text("ab".into(), EditKind::Typing, ms(t0, 300));
    d.set_text("abc".into(), EditKind::Typing, ms(t0, 600));
    assert!(d.undo());
    assert_eq!(d.text(), "");
    assert!(!d.undo());
    assert!(d.redo());
    assert_eq!(d.text(), "abc");
}

#[test]
fn typing_after_pause_is_new_step() {
    let t0 = Instant::now();
    let mut d = doc("");
    d.set_text("a".into(), EditKind::Typing, ms(t0, 0));
    d.set_text("ab".into(), EditKind::Typing, ms(t0, 1500));
    assert!(d.undo());
    assert_eq!(d.text(), "a");
    assert!(d.undo());
    assert_eq!(d.text(), "");
    assert!(!d.undo());
}

#[test]
fn apply_is_its_own_step() {
    let t0 = Instant::now();
    let mut d = doc("");
    d.set_text("ab".into(), EditKind::Typing, ms(t0, 0));
    let e = TextEdit {
        range: TextRange::empty(2.into()),
        insert: "Z".into(),
    };
    d.apply(&[e], ms(t0, 100)).unwrap();
    assert_eq!(d.text(), "abZ");
    assert!(d.undo());
    assert_eq!(d.text(), "ab");
}

#[test]
fn dirty_tracks_saved_text() {
    let t0 = Instant::now();
    let mut d = doc("one");
    assert!(!d.is_dirty());
    d.set_text("two".into(), EditKind::Other, t0);
    assert!(d.is_dirty());
    d.undo();
    assert!(!d.is_dirty());
}

fn bom_copy(dir: &Path) -> std::path::PathBuf {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../nss-syntax/tests/fixtures/user/imports/theme.nss");
    let dst = dir.join("theme.nss");
    std::fs::copy(src, &dst).unwrap();
    dst
}

#[test]
fn save_preserves_bom_and_clears_dirty() {
    let dir = tempfile::tempdir().unwrap();
    let path = bom_copy(dir.path());
    let sf = SourceFile::load(&path).unwrap();
    let mut d = Document::from_source(&sf);
    let new = format!("{}\n// edited\n", d.text());
    d.set_text(new, EditKind::Other, Instant::now());
    assert!(d.is_dirty());
    d.save().unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(&bytes[..3], &[0xEF, 0xBB, 0xBF]);
    assert!(!d.is_dirty());
}

#[test]
fn own_save_echo_is_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let path = bom_copy(dir.path());
    let mut d = Document::from_source(&SourceFile::load(&path).unwrap());
    let new = format!("{}\n// edited\n", d.text());
    d.set_text(new, EditKind::Other, Instant::now());
    d.save().unwrap();
    let saved = d.text().to_string();
    let v = d.version();
    assert_eq!(d.on_disk_change(disk(&saved)), DiskChange::Unchanged);
    assert_eq!(d.version(), v);
    assert!(d.undo());
    assert!(!d.undo(), "no extra undo step from the echo");
}

#[test]
fn clean_file_reloads_silently_and_undo_restores() {
    let mut d = doc("old");
    assert_eq!(d.on_disk_change(disk("new")), DiskChange::Reloaded);
    assert_eq!(d.text(), "new");
    assert!(!d.is_dirty());
    assert!(d.undo());
    assert_eq!(d.text(), "old");
    assert!(d.is_dirty());
}

#[test]
fn dirty_file_conflicts() {
    let mut d = doc("old");
    d.set_text("mine".into(), EditKind::Other, Instant::now());
    assert_eq!(d.on_disk_change(disk("other")), DiskChange::Conflict);
    assert_eq!(d.text(), "mine");
}

#[test]
fn parsed_is_lazy() {
    let mut d = doc("a = 1");
    let v1 = d.parsed().version;
    let v2 = d.parsed().version;
    assert_eq!(v1, v2);
    d.set_text("a = 2".into(), EditKind::Other, Instant::now());
    let v = d.version();
    assert_eq!(d.parsed().version, v);
}

#[test]
fn history_is_bounded() {
    let t0 = Instant::now();
    let mut d = doc("");
    for i in 0..600 {
        d.set_text(i.to_string(), EditKind::Other, t0);
    }
    let mut n = 0;
    while d.undo() {
        n += 1;
    }
    assert!(n <= 500, "{n}");
    assert!(n > 0);
}

/// The steps that can be undone, each checked with the text before it.
fn undo_all(d: &mut Document, before: &[String]) -> usize {
    let mut n = 0;
    while d.undo() {
        n += 1;
        assert!(d.text() == before[before.len() - n], "step {n} back");
    }
    n
}

#[test]
fn history_is_bounded_in_bytes() {
    let t0 = Instant::now();
    let mut texts = vec!["0".repeat(1 << 20)];
    let mut d = doc(&texts[0]);
    // Each step replaces the whole megabyte.
    for i in 1..40 {
        let new = char::from(b'0' + i).to_string().repeat(1 << 20);
        d.set_text(new.clone(), EditKind::Other, t0);
        texts.push(new);
    }
    texts.pop();
    let n = undo_all(&mut d, &texts);
    assert_eq!(n, 8, "16 MiB, and each step has the text before and after");
    // What was undone all comes back.
    for _ in 0..n {
        assert!(d.redo());
    }
    assert!(!d.redo());
    assert!(d.text().starts_with('W'), "{}", &d.text()[..1]);
}

#[test]
fn a_step_larger_than_the_history_can_be_undone() {
    let mut d = doc("old");
    d.set_text("n".repeat(20 << 20), EditKind::Other, Instant::now());
    assert!(d.undo());
    assert_eq!(d.text(), "old");
    assert!(d.redo());
    assert_eq!(d.text().len(), 20 << 20);
}

#[test]
fn small_steps_in_a_large_file_are_all_kept() {
    let t0 = Instant::now();
    let mut text = "é\r\n".repeat(1 << 14);
    let mut d = doc(&text);
    let mut texts = Vec::new();
    for i in 0..400 {
        texts.push(text.clone());
        text.insert_str((i * 4) % 1000, "ü");
        d.set_text(text.clone(), EditKind::Other, t0);
    }
    assert_eq!(undo_all(&mut d, &texts), 400);
    while d.redo() {}
    assert!(d.text() == text);
}

#[test]
fn undo_restores_any_edit_byte_for_byte() {
    // Edits that share a part of a character, repeat what is beside them or change several places.
    let texts = [
        "", "é", "è", "aa", "aaa", "aabaa", "aaaabaa", "x\r\ny", "x\ny", "€€", "€", "₭€", "", "z",
    ];
    let t0 = Instant::now();
    let mut d = doc("start");
    let mut before = vec!["start".to_string()];
    for t in texts {
        d.set_text(t.into(), EditKind::Other, t0);
        before.push(t.into());
    }
    before.pop();
    assert_eq!(undo_all(&mut d, &before), before.len());
    for t in texts {
        assert!(d.redo());
        assert_eq!(d.text(), t);
    }
}

#[test]
fn typing_in_several_places_is_one_step() {
    let t0 = Instant::now();
    let mut d = doc("one two three");
    d.set_text("One two three".into(), EditKind::Typing, ms(t0, 0));
    d.set_text("One two Three".into(), EditKind::Typing, ms(t0, 100));
    d.set_text("One Three".into(), EditKind::Typing, ms(t0, 200));
    assert!(d.undo());
    assert_eq!(d.text(), "one two three");
    assert!(!d.undo());
    assert!(d.redo());
    assert_eq!(d.text(), "One Three");
}

#[test]
fn the_parse_is_always_of_the_text_there_is() {
    let t0 = Instant::now();
    let mut d = doc("a = 1");
    let check = |d: &mut Document| {
        let text = d.text().to_string();
        assert_eq!(d.parsed().root.syntax().to_string(), text);
        assert_eq!(d.source().root().syntax().to_string(), text);
    };
    check(&mut d);
    d.set_text("a = 12".into(), EditKind::Typing, t0);
    check(&mut d);
    let e = TextEdit {
        range: TextRange::empty(0.into()),
        insert: "b".into(),
    };
    d.apply(&[e], t0).unwrap();
    check(&mut d);
    d.undo();
    check(&mut d);
    d.redo();
    check(&mut d);
    d.on_disk_change(disk("c = 3"));
    check(&mut d);
}

#[test]
fn save_ends_the_typing_burst() {
    let dir = tempfile::tempdir().unwrap();
    let path = bom_copy(dir.path());
    let mut d = Document::from_source(&SourceFile::load(&path).unwrap());
    let t0 = Instant::now();
    let typed = format!("{}a", d.text());
    d.set_text(typed, EditKind::Typing, ms(t0, 0));
    d.save().unwrap();
    let saved = d.text().to_string();
    d.set_text(format!("{saved}b"), EditKind::Typing, ms(t0, 100));
    assert!(d.undo());
    assert_eq!(d.text(), saved, "the save split the burst");
}

#[test]
fn acknowledged_disk_text_is_the_new_baseline() {
    let t0 = Instant::now();
    let mut d = doc("base");
    d.set_text("mine".into(), EditKind::Other, t0);
    d.acknowledge_disk(Some(disk("theirs")));
    assert!(d.is_dirty());
    assert!(d.undo());
    assert_eq!(d.text(), "base");
    assert!(d.is_dirty(), "the disk holds theirs, not the old baseline");
    // The trailing watcher event for the acknowledged text is an echo.
    assert_eq!(d.on_disk_change(disk("theirs")), DiskChange::Unchanged);
    assert_eq!(d.on_disk_change(disk("v2")), DiskChange::Conflict);
}

#[test]
fn acknowledged_deletion_is_always_dirty() {
    let t0 = Instant::now();
    let mut d = doc("base");
    d.set_text("mine".into(), EditKind::Other, t0);
    d.acknowledge_disk(None);
    assert!(d.is_dirty());
    assert!(d.undo());
    assert_eq!(d.text(), "base");
    assert!(d.is_dirty(), "nothing is on disk");
}

#[test]
fn keep_crlf_converts_inserted_newline_and_moves_cursor() {
    // Enter after "a": egui inserts a bare "\n" and puts the cursor after it.
    let (text, cursor) = keep_crlf("a\r\nb", "a\n\r\nb", 2);
    assert_eq!(text, "a\r\n\r\nb");
    assert_eq!(cursor, 3);
    // Enter at the start of "b".
    let (text, cursor) = keep_crlf("a\r\nb", "a\r\n\nb", 4);
    assert_eq!(text, "a\r\n\r\nb");
    assert_eq!(cursor, 5);
    // A pasted LF block.
    let (text, cursor) = keep_crlf("a\r\nb", "ax\ny\r\nb", 4);
    assert_eq!(text, "ax\r\ny\r\nb");
    assert_eq!(cursor, 5);
}

#[test]
fn keep_crlf_backspace_and_delete_join_lines() {
    // Backspace at the start of "b" deletes only the "\n".
    let (text, cursor) = keep_crlf("a\r\nb", "a\rb", 2);
    assert_eq!(text, "ab");
    assert_eq!(cursor, 1);
    // Delete at the end of "a" deletes only the "\r".
    let (text, cursor) = keep_crlf("a\r\nb", "a\nb", 1);
    assert_eq!(text, "ab");
    assert_eq!(cursor, 1);
    // Typing over a selection that starts between "\r" and "\n".
    let (text, cursor) = keep_crlf("a\r\nb", "a\rx", 3);
    assert_eq!(text, "ax");
    assert_eq!(cursor, 2);
}

#[test]
fn keep_crlf_leaves_lf_files_and_untouched_text_alone() {
    assert_eq!(keep_crlf("a\nb", "a\n\nb", 2), ("a\n\nb".to_string(), 2));
    assert_eq!(keep_crlf("a\nb", "ab", 1), ("ab".to_string(), 1));
    // A lone CR and a bare LF elsewhere in a CRLF file are not the edit's.
    let old = "a\r\nb\rc\nd";
    assert_eq!(
        keep_crlf(old, "a\r\nb\rc\ndx", 9),
        ("a\r\nb\rc\ndx".to_string(), 9)
    );
}

#[test]
fn keep_crlf_pure_insertion_never_drops_a_neighbour() {
    // Typed with the cursor between "\r" and "\n" (the editor snaps the
    // cursor away from there, so this is the helper's last line of defence):
    // the line break is not joined away.
    let (text, cursor) = keep_crlf("a\r\nb", "a\rx\nb", 3);
    assert!(text.contains('x') && text.contains('\n'), "{text:?}");
    assert_eq!(text, "a\rx\nb");
    assert_eq!(cursor, 3);
}

#[test]
fn keep_crlf_at_the_snapped_line_end() {
    // The editor's cursor sits before the "\r" at the end of a line.
    // Typing "x" there.
    assert_eq!(
        keep_crlf("a\r\nb", "ax\r\nb", 2),
        ("ax\r\nb".to_string(), 2)
    );
    // Backspace there deletes the last visible char.
    assert_eq!(keep_crlf("a\r\nb", "\r\nb", 0), ("\r\nb".to_string(), 0));
    // Enter over "b" (the selection "b\r" snapped to before the "\r").
    assert_eq!(
        keep_crlf("ab\r\ncd", "a\n\r\ncd", 2),
        ("a\r\n\r\ncd".to_string(), 3)
    );
}
