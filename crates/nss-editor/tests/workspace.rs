use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use nss_editor::document::EditKind;
use nss_editor::recent::{load_recent, push_recent};
use nss_editor::watcher::{Watcher, watch_dirs};
use nss_editor::workspace::{ConflictKind, FsChange, Resolution, Workspace};
use nss_model::AstNode;
use nss_model::diagnostics::DiagCode;

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            std::fs::copy(e.path(), dest).unwrap();
        }
    }
}

fn fixture() -> (tempfile::TempDir, Workspace) {
    let td = tempfile::tempdir().unwrap();
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user"),
        td.path(),
    );
    let ws = Workspace::open(td.path()).unwrap();
    (td, ws)
}

fn shell(ws: &Workspace) -> PathBuf {
    ws.root().join("shell.nss")
}

fn ms(t0: Instant, n: u64) -> Instant {
    t0 + Duration::from_millis(n)
}

fn unknown_props(ws: &Workspace) -> usize {
    ws.diagnostics()
        .iter()
        .filter(|d| d.code == DiagCode::UnknownProperty)
        .count()
}

fn type_at_end(ws: &mut Workspace, path: &Path, extra: &str, now: Instant) {
    let d = ws.doc_mut(path).unwrap();
    let new = format!("{}{extra}", d.text());
    d.set_text(new, EditKind::Other, now);
    ws.edited(now);
}

fn poll_until(w: &Watcher, want: &FsChange) -> bool {
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        if w.poll().contains(want) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    false
}

#[test]
fn tick_debounces() {
    let (_td, mut ws) = fixture();
    let before = unknown_props(&ws);
    let t0 = Instant::now();
    let p = shell(&ws);
    type_at_end(&mut ws, &p, "\nitem(titel='x')\n", t0);
    assert!(!ws.tick(ms(t0, 100)));
    assert_eq!(unknown_props(&ws), before);
    assert!(ws.tick(ms(t0, 150)));
    assert_eq!(unknown_props(&ws), before + 1);
    assert!(!ws.tick(ms(t0, 400)), "nothing pending any more");
}

#[test]
fn refresh_pending_tracks_debounce() {
    let (_td, mut ws) = fixture();
    assert!(!ws.refresh_pending());
    let t0 = Instant::now();
    let p = shell(&ws);
    type_at_end(&mut ws, &p, "\n", t0);
    assert!(ws.refresh_pending());
    assert!(!ws.tick(ms(t0, 100)));
    assert!(ws.refresh_pending());
    assert!(ws.tick(ms(t0, 150)));
    assert!(!ws.refresh_pending());
}

#[test]
fn own_save_is_not_an_external_change() {
    let (_td, mut ws) = fixture();
    let p = shell(&ws);
    type_at_end(&mut ws, &p, "\n// mine\n", Instant::now());
    ws.save(&p).unwrap();
    let text = ws.doc(&p).unwrap().text().to_string();
    ws.handle_fs_change(FsChange::Modified(p.clone()));
    assert!(ws.conflicts().is_empty());
    assert_eq!(ws.doc(&p).unwrap().text(), text);
    assert!(ws.doc_mut(&p).unwrap().undo(), "one undo step: my edit");
    assert!(!ws.doc_mut(&p).unwrap().undo(), "no reload step was added");
}

#[test]
fn external_change_on_clean_file_reloads() {
    let (_td, mut ws) = fixture();
    let p = shell(&ws);
    std::fs::write(&p, "settings{priority=2}\n").unwrap();
    ws.handle_fs_change(FsChange::Modified(p.clone()));
    assert_eq!(ws.doc(&p).unwrap().text(), "settings{priority=2}\n");
    assert!(ws.conflicts().is_empty());
}

#[test]
fn external_change_on_dirty_file_conflicts() {
    let (_td, mut ws) = fixture();
    let p = shell(&ws);
    type_at_end(&mut ws, &p, "\n// mine\n", Instant::now());
    let mine = ws.doc(&p).unwrap().text().to_string();
    std::fs::write(&p, "// theirs\n").unwrap();
    ws.handle_fs_change(FsChange::Modified(p.clone()));
    assert_eq!(ws.conflicts(), &[(p.clone(), ConflictKind::Modified)]);
    assert_eq!(ws.doc(&p).unwrap().text(), mine);

    ws.resolve(&p, Resolution::KeepMine);
    assert!(ws.conflicts().is_empty());
    assert_eq!(ws.doc(&p).unwrap().text(), mine);
    assert!(ws.doc(&p).unwrap().is_dirty());

    std::fs::write(&p, "// theirs again\n").unwrap();
    ws.handle_fs_change(FsChange::Modified(p.clone()));
    assert_eq!(ws.conflicts().len(), 1);
    ws.resolve(&p, Resolution::Reload);
    assert!(ws.conflicts().is_empty());
    assert_eq!(ws.doc(&p).unwrap().text(), "// theirs again\n");
    assert!(!ws.doc(&p).unwrap().is_dirty());
    assert!(ws.doc_mut(&p).unwrap().undo());
    assert_eq!(ws.doc(&p).unwrap().text(), mine);
}

#[test]
fn deleted_file() {
    let (_td, mut ws) = fixture();
    let p = ws.root().join("imports").join("goto.nss");
    std::fs::remove_file(&p).unwrap();
    ws.handle_fs_change(FsChange::Removed(p.clone()));
    assert!(ws.doc(&p).is_none());
    assert!(!ws.files().any(|f| f == p));
    assert!(ws.conflicts().is_empty());

    let q = ws.root().join("imports").join("theme.nss");
    type_at_end(&mut ws, &q, "\n// mine\n", Instant::now());
    std::fs::remove_file(&q).unwrap();
    ws.handle_fs_change(FsChange::Removed(q.clone()));
    assert_eq!(ws.conflicts(), &[(q.clone(), ConflictKind::Deleted)]);
    ws.resolve(&q, Resolution::KeepMine);
    assert!(ws.conflicts().is_empty());
    assert!(ws.doc(&q).is_some());
    ws.save(&q).unwrap();
    assert!(q.exists());
}

#[test]
fn created_file_joins_project() {
    let (_td, mut ws) = fixture();
    let n = ws.root().join("imports").join("new.nss");
    std::fs::write(&n, "x=1\n").unwrap();
    ws.handle_fs_change(FsChange::Created(n.clone()));
    assert!(ws.files().any(|f| f == n));
    assert!(!ws.is_reachable(&n));
    let p = shell(&ws);
    type_at_end(&mut ws, &p, "\nimport 'imports/new.nss'\n", Instant::now());
    ws.refresh();
    assert!(ws.is_reachable(&n));
}

#[test]
fn watcher_reports_modification() {
    let (_td, ws) = fixture();
    let w = Watcher::new(&watch_dirs(&ws), || {}).unwrap();
    let p = shell(&ws);
    std::fs::write(&p, "// changed\n").unwrap();
    assert!(poll_until(&w, &FsChange::Modified(p)));
}

#[cfg(windows)]
#[test]
fn watcher_sees_change_through_junction() {
    use std::os::windows::fs::MetadataExt;
    let td = tempfile::tempdir().unwrap();
    let proj = td.path().join("proj");
    let real = td.path().join("dots").join("imports");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(proj.join("shell.nss"), "import 'imports/x.nss'\n").unwrap();
    std::fs::write(real.join("x.nss"), "a=1\n").unwrap();
    let ok = std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(proj.join("imports"))
        .arg(&real)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        eprintln!("skipping junction test: mklink /J failed");
        return;
    }
    let mut ws = Workspace::open(&proj).unwrap();
    let linked = proj.join("imports").join("x.nss");
    assert!(ws.files().any(|f| f == linked));
    let w = Watcher::new(&watch_dirs(&ws), || {}).unwrap();
    std::fs::write(real.join("x.nss"), "a=2\n").unwrap();
    assert!(poll_until(&w, &FsChange::Modified(linked.clone())));

    ws.handle_fs_change(FsChange::Modified(linked.clone()));
    type_at_end(&mut ws, &linked, "b=3\n", Instant::now());
    ws.save(&linked).unwrap();
    assert_eq!(
        std::fs::read_to_string(real.join("x.nss")).unwrap(),
        "a=2\nb=3\n"
    );
    let meta = std::fs::symlink_metadata(proj.join("imports")).unwrap();
    assert!(meta.file_attributes() & 0x400 != 0, "still a reparse point");
}

#[test]
fn recent_list() {
    let td = tempfile::tempdir().unwrap();
    let a = PathBuf::from("C:/proj/a");
    let b = PathBuf::from("C:/proj/b");
    push_recent(td.path(), &a).unwrap();
    push_recent(td.path(), &b).unwrap();
    let l = push_recent(td.path(), &a).unwrap();
    assert_eq!(l, vec![a.clone(), b.clone()]);
    assert_eq!(load_recent(td.path()), l);
    for i in 0..12 {
        push_recent(td.path(), &PathBuf::from(format!("C:/p/{i}"))).unwrap();
    }
    let l = load_recent(td.path());
    assert_eq!(l.len(), 10);
    assert_eq!(l[0], PathBuf::from("C:/p/11"));
    let l = push_recent(td.path(), &PathBuf::from("c:/P/5")).unwrap();
    assert_eq!(l.len(), 10, "case-insensitive dedupe");
}

fn dirty_with_external(ws: &mut Workspace, p: &Path, theirs: &str) {
    type_at_end(ws, p, "\n// mine\n", Instant::now());
    std::fs::write(p, theirs).unwrap();
    ws.handle_fs_change(FsChange::Modified(p.to_path_buf()));
}

#[test]
fn duplicate_events_give_one_conflict() {
    let (_td, mut ws) = fixture();
    let p = shell(&ws);
    dirty_with_external(&mut ws, &p, "// theirs\n");
    ws.handle_fs_change(FsChange::Modified(p.clone()));
    assert_eq!(ws.conflicts().len(), 1);
}

#[test]
fn keep_mine_acknowledges_disk_text() {
    let (_td, mut ws) = fixture();
    let p = shell(&ws);
    dirty_with_external(&mut ws, &p, "// theirs\n");
    ws.resolve(&p, Resolution::KeepMine);
    ws.handle_fs_change(FsChange::Modified(p.clone()));
    assert!(
        ws.conflicts().is_empty(),
        "trailing event must not re-prompt"
    );
    std::fs::write(&p, "// theirs v2\n").unwrap();
    ws.handle_fs_change(FsChange::Modified(p.clone()));
    assert_eq!(ws.conflicts(), &[(p.clone(), ConflictKind::Modified)]);
}

#[test]
fn save_is_refused_while_modified_conflict_pending() {
    let (_td, mut ws) = fixture();
    let p = shell(&ws);
    dirty_with_external(&mut ws, &p, "// theirs\n");
    assert!(ws.save(&p).is_err());
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "// theirs\n");
    assert!(ws.save_all().iter().any(|(q, _)| q == &p));
    assert_eq!(ws.conflicts().len(), 1);
    ws.resolve(&p, Resolution::KeepMine);
    ws.save(&p).unwrap();
    assert!(!ws.doc(&p).unwrap().is_dirty());
    // after the save the acknowledgement is gone: normal rules apply again
    type_at_end(&mut ws, &p, "\n// more\n", Instant::now());
    std::fs::write(&p, "// theirs\n").unwrap();
    ws.handle_fs_change(FsChange::Modified(p.clone()));
    assert_eq!(ws.conflicts().len(), 1);
}

#[test]
fn keep_mine_then_undo_to_old_baseline_stays_dirty() {
    let (_td, mut ws) = fixture();
    let p = shell(&ws);
    let base = ws.doc(&p).unwrap().text().to_string();
    dirty_with_external(&mut ws, &p, "// theirs\n");
    ws.resolve(&p, Resolution::KeepMine);
    assert!(ws.doc_mut(&p).unwrap().undo());
    assert_eq!(ws.doc(&p).unwrap().text(), base);
    assert!(ws.doc(&p).unwrap().is_dirty(), "the disk holds theirs");
    assert!(ws.dirty_files().contains(&p));
    assert!(ws.save_all().is_empty());
    let saved = std::fs::read_to_string(&p).unwrap();
    assert_eq!(saved.trim_start_matches('\u{feff}'), base);
    assert!(!ws.doc(&p).unwrap().is_dirty());
}

#[test]
fn keep_mine_on_deleted_then_undo_stays_dirty_and_save_recreates() {
    let (_td, mut ws) = fixture();
    let q = ws.root().join("imports").join("theme.nss");
    let base = ws.doc(&q).unwrap().text().to_string();
    type_at_end(&mut ws, &q, "\n// mine\n", Instant::now());
    std::fs::remove_file(&q).unwrap();
    ws.handle_fs_change(FsChange::Removed(q.clone()));
    ws.resolve(&q, Resolution::KeepMine);
    assert!(ws.doc_mut(&q).unwrap().undo());
    assert_eq!(ws.doc(&q).unwrap().text(), base);
    assert!(ws.doc(&q).unwrap().is_dirty(), "nothing is on disk");
    assert!(ws.dirty_files().contains(&q));
    ws.save(&q).unwrap();
    assert!(q.exists());
    assert!(!ws.doc(&q).unwrap().is_dirty());
}

#[test]
fn removed_event_for_existing_path_is_a_modification() {
    let (_td, mut ws) = fixture();
    let p = shell(&ws);
    std::fs::write(&p, "// theirs\n").unwrap();
    ws.handle_fs_change(FsChange::Removed(p.clone()));
    assert!(ws.doc(&p).is_some());
    assert_eq!(ws.doc(&p).unwrap().text(), "// theirs\n");
}

#[test]
fn watcher_skips_unwatchable_dir_and_poll_dedups() {
    let (_td, ws) = fixture();
    let mut dirs = watch_dirs(&ws);
    dirs.insert(ws.root().join("does-not-exist"));
    let w = Watcher::new(&dirs, || {}).unwrap();
    let p = shell(&ws);
    std::fs::write(&p, "// one\n").unwrap();
    std::fs::write(&p, "// two\n").unwrap();
    std::thread::sleep(Duration::from_millis(400));
    let got = w.poll();
    let n = got
        .iter()
        .filter(|c| **c == FsChange::Modified(p.clone()))
        .count();
    assert_eq!(n, 1, "got {got:?}");
}

#[test]
fn parsed_is_the_refreshed_parse() {
    let (_td, mut ws) = fixture();
    let path = shell(&ws);
    let t0 = Instant::now();
    let before = ws.parsed(&path).unwrap();
    assert_eq!(before.syntax().to_string(), ws.doc(&path).unwrap().text());
    type_at_end(&mut ws, &path, "item(title='new')", t0);
    // Not refreshed yet: still the parse the diagnostics describe.
    assert_eq!(ws.parsed(&path).unwrap(), before);
    ws.tick(ms(t0, 200));
    let after = ws.parsed(&path).unwrap();
    assert_eq!(after.syntax().to_string(), ws.doc(&path).unwrap().text());
    assert!(ws.parsed(&path.join("missing.nss")).is_none());
}
