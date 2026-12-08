use std::path::Path;
use std::time::{Duration, Instant};

use nss_editor::document::{DiskChange, Document, EditKind};
use nss_model::edit::TextEdit;
use nss_model::project::{Encoding, SourceFile};
use rowan::TextRange;

fn doc(text: &str) -> Document {
    Document::from_source(&SourceFile {
        path: "x.nss".into(),
        text: text.to_string(),
        encoding: Encoding::Utf8,
    })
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
    assert_eq!(d.on_disk_change(saved), DiskChange::Unchanged);
    assert_eq!(d.version(), v);
    assert!(d.undo());
    assert!(!d.undo(), "no extra undo step from the echo");
}

#[test]
fn clean_file_reloads_silently_and_undo_restores() {
    let mut d = doc("old");
    assert_eq!(d.on_disk_change("new".into()), DiskChange::Reloaded);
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
    assert_eq!(d.on_disk_change("other".into()), DiskChange::Conflict);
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
