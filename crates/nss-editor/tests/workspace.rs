mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use nss_editor::config::{load_recent, push_recent};
use nss_editor::document::EditKind;
use nss_editor::watcher::{WatchDirs, Watcher};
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

/// As the app has it.
fn dirs_after(ws: &Workspace, before: &WatchDirs) -> WatchDirs {
    let unreadable = ws.unreadable().keys().map(|p| p.as_path());
    let files: Vec<_> = ws
        .files()
        .chain(unreadable)
        .map(Path::to_path_buf)
        .collect();
    WatchDirs::of(ws.root(), &files, before)
}

fn watch_dirs(ws: &Workspace) -> WatchDirs {
    dirs_after(ws, &WatchDirs::default())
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

    ws.resolve(&p, Resolution::KeepMine).unwrap();
    assert!(ws.conflicts().is_empty());
    assert_eq!(ws.doc(&p).unwrap().text(), mine);
    assert!(ws.doc(&p).unwrap().is_dirty());

    std::fs::write(&p, "// theirs again\n").unwrap();
    ws.handle_fs_change(FsChange::Modified(p.clone()));
    assert_eq!(ws.conflicts().len(), 1);
    ws.resolve(&p, Resolution::Reload).unwrap();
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
    ws.resolve(&q, Resolution::KeepMine).unwrap();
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
    ws.resolve(&p, Resolution::KeepMine).unwrap();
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
    ws.resolve(&p, Resolution::KeepMine).unwrap();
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
    ws.resolve(&p, Resolution::KeepMine).unwrap();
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
    ws.resolve(&q, Resolution::KeepMine).unwrap();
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
fn poll_dedups() {
    let (_td, ws) = fixture();
    let w = Watcher::new(&watch_dirs(&ws), || {}).unwrap();
    assert!(w.failed().is_empty());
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

#[test]
fn settings_that_cannot_be_read_are_not_saved_over() {
    use nss_editor::app::App;
    use nss_editor::config::{Settings, load_settings, save_settings};
    let td = tempfile::tempdir().unwrap();
    let file = td.path().join("settings.json");
    let picked = Settings {
        install_dir: Some("C:/picked".into()),
        ..Settings::default()
    };
    save_settings(td.path(), &picked).unwrap();

    // A byte order mark an editor added is no reason to lose the settings.
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("\u{feff}{text}")).unwrap();
    let mut app = App::new(None, Some(td.path().to_path_buf()));
    app.set_format_on_save(true);
    let saved = load_settings(td.path());
    assert_eq!(saved.install_dir, picked.install_dir);
    assert!(saved.format_on_save);

    let broken = text.replace('}', "");
    std::fs::write(&file, &broken).unwrap();
    let mut app = App::new(None, Some(td.path().to_path_buf()));
    app.set_format_on_save(true);
    // Damaged, it is kept under another name, and what is chosen from then on is saved.
    let kept = td.path().join("settings.json.bad");
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), broken);
    assert!(load_settings(td.path()).format_on_save);

    // Damaged while the app runs, too.
    std::fs::write(&file, "x").unwrap();
    app.set_format_on_save(false);
    let kept = td.path().join("settings.json.bad.1");
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), "x");
    assert_eq!(load_settings(td.path()), Settings::default());
}

/// One that is only in use says nothing about what is in it.
#[cfg(windows)]
#[test]
fn settings_in_use_are_left_alone() {
    use nss_editor::app::App;
    use std::os::windows::fs::OpenOptionsExt;
    let td = tempfile::tempdir().unwrap();
    let file = td.path().join("settings.json");
    std::fs::write(&file, "{}").unwrap();
    let lock = std::fs::File::options()
        .write(true)
        .share_mode(2 | 4)
        .open(&file)
        .unwrap();
    let mut app = App::new(None, Some(td.path().to_path_buf()));
    app.set_format_on_save(true);
    drop(lock);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
    assert!(!td.path().join("settings.json.bad").exists());
}

#[cfg(windows)]
#[test]
fn locked_recent_list_is_not_replaced() {
    use std::os::windows::fs::OpenOptionsExt;
    let td = tempfile::tempdir().unwrap();
    push_recent(td.path(), Path::new("C:/a")).unwrap();
    // Others may write and delete, but not read.
    let lock = std::fs::File::options()
        .write(true)
        .share_mode(2 | 4)
        .open(td.path().join("recent.json"))
        .unwrap();
    assert!(push_recent(td.path(), Path::new("C:/b")).is_err());
    drop(lock);
    assert_eq!(load_recent(td.path()), [PathBuf::from("C:/a")]);
}

#[test]
fn opening_removes_the_temp_file_of_a_crashed_save() {
    let (td, ws) = fixture();
    drop(ws);
    let temp = td.path().join("imports").join(".develop.nss.1.0.nss-tmp");
    let f = std::fs::File::create(&temp).unwrap();
    f.set_modified(std::time::SystemTime::now() - Duration::from_secs(3600))
        .unwrap();
    drop(f);
    Workspace::open(td.path()).unwrap();
    assert!(!temp.exists());
}

fn edit(ws: &mut Workspace, path: &Path, text: &str) {
    let now = Instant::now();
    let doc = ws.doc_mut(path).unwrap();
    doc.set_text(text.into(), EditKind::Other, now);
    ws.edited(now);
}

fn small(files: &[(&str, &[u8])]) -> (tempfile::TempDir, Workspace) {
    let td = tempfile::tempdir().unwrap();
    for (rel, bytes) in files {
        let path = td.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    let ws = Workspace::open(td.path()).unwrap();
    (td, ws)
}

#[test]
fn save_refuses_to_overwrite_a_change_nobody_reported() {
    let (_td, mut ws) = small(&[("shell.nss", b"// one\n")]);
    let p = shell(&ws);
    edit(&mut ws, &p, "// mine\n");
    std::fs::write(&p, "// theirs\n").unwrap();
    let e = ws.save(&p).unwrap_err();
    assert!(e.to_string().contains("another program changed it"), "{e}");
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "// theirs\n");
    assert_eq!(ws.conflicts(), &[(p.clone(), ConflictKind::Modified)]);
    ws.resolve(&p, Resolution::KeepMine).unwrap();
    ws.save(&p).unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "// mine\n");
}

#[test]
fn saving_a_clean_file_never_writes() {
    let (_td, mut ws) = small(&[("shell.nss", b"// one\n")]);
    let p = shell(&ws);
    std::fs::write(&p, "// theirs\n").unwrap();
    ws.save(&p).unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "// theirs\n");
    assert_eq!(ws.doc(&p).unwrap().text(), "// theirs\n");
}

#[test]
fn saving_a_file_whose_folder_was_deleted_asks_then_recreates_it() {
    let (td, mut ws) = small(&[("shell.nss", b""), ("imports/b.nss", b"// b\n")]);
    let b = td.path().join("imports").join("b.nss");
    edit(&mut ws, &b, "// mine\n");
    std::fs::remove_dir_all(td.path().join("imports")).unwrap();
    assert!(ws.save(&b).is_err());
    assert_eq!(ws.conflicts(), &[(b.clone(), ConflictKind::Deleted)]);
    assert!(!b.exists());
    ws.resolve(&b, Resolution::KeepMine).unwrap();
    // Looking again does not ask again.
    common::rescan(&mut ws);
    assert!(ws.conflicts().is_empty());
    ws.save(&b).unwrap();
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "// mine\n");
}

#[test]
fn unreadable_content_is_shown_and_overwritten_only_on_request() {
    let (_td, mut ws) = small(&[("shell.nss", b"// one\n")]);
    let p = shell(&ws);
    let ansi = b"// caf\xe9\n";
    std::fs::write(&p, ansi).unwrap();
    ws.handle_fs_change(FsChange::Modified(p.clone()));
    assert!(ws.unreadable()[&p].error.contains("UTF-8"));
    assert!(ws.conflicts().is_empty());

    edit(&mut ws, &p, "// mine\n");
    assert!(ws.save(&p).is_err());
    assert_eq!(std::fs::read(&p).unwrap(), ansi);
    assert_eq!(ws.conflicts(), &[(p.clone(), ConflictKind::Modified)]);
    assert!(ws.resolve(&p, Resolution::Reload).is_err());
    assert_eq!(ws.conflicts().len(), 1, "still to be decided");

    ws.resolve(&p, Resolution::KeepMine).unwrap();
    ws.handle_fs_change(FsChange::Modified(p.clone()));
    assert!(ws.conflicts().is_empty(), "the trailing event is an echo");
    std::fs::write(&p, b"// other caf\xe9\n").unwrap();
    assert!(ws.save(&p).is_err(), "not what was decided on");
    ws.resolve(&p, Resolution::KeepMine).unwrap();
    ws.save(&p).unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "// mine\n");
    assert!(ws.unreadable().is_empty());
}

#[cfg(windows)]
#[test]
fn a_file_held_by_another_program_is_read_once_it_is_free() {
    use std::os::windows::fs::OpenOptionsExt;
    let (_td, mut ws) = small(&[("shell.nss", b"// one\n")]);
    let p = shell(&ws);
    std::fs::write(&p, "// two\n").unwrap();
    let lock = std::fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&p)
        .unwrap();
    ws.handle_fs_change(FsChange::Modified(p.clone()));
    assert!(ws.unreadable().contains_key(&p) && ws.retry_pending());
    edit(&mut ws, &p, "// mine\n");
    assert!(ws.save(&p).is_err());
    assert!(ws.conflicts().is_empty());
    assert!(ws.doc_mut(&p).unwrap().undo());
    drop(lock);
    ws.tick(Instant::now() + Duration::from_secs(5));
    assert!(ws.unreadable().is_empty() && !ws.retry_pending());
    assert_eq!(ws.doc(&p).unwrap().text(), "// two\n");
}

#[test]
fn encoding_changed_elsewhere_is_kept() {
    let bom = "\u{feff}// one\n";
    let (_td, mut ws) = small(&[("shell.nss", b"// one\n")]);
    let p = shell(&ws);
    // Same text (clean file), and taken in by the save itself (edited file).
    for reported in [true, false] {
        std::fs::write(&p, bom).unwrap();
        if reported {
            ws.handle_fs_change(FsChange::Modified(p.clone()));
        }
        edit(&mut ws, &p, "// mine\n");
        ws.save(&p).unwrap();
        let saved = std::fs::read_to_string(&p).unwrap();
        assert_eq!(saved, "\u{feff}// mine\n", "reported: {reported}");
        std::fs::write(&p, "// one\n").unwrap();
        ws.handle_fs_change(FsChange::Modified(p.clone()));
    }
    // A reload brings the encoding along.
    std::fs::write(&p, "\u{feff}// theirs\n").unwrap();
    ws.handle_fs_change(FsChange::Modified(p.clone()));
    edit(&mut ws, &p, "// mine\n");
    ws.save(&p).unwrap();
    assert_eq!(std::fs::read_to_string(&p).unwrap(), "\u{feff}// mine\n");
}

#[test]
fn rescan_finds_what_changed_joined_and_left() {
    let (td, mut ws) = small(&[
        ("shell.nss", b"// one\n"),
        ("old/a.nss", b"// a\n"),
        ("old/dirty.nss", b"// d\n"),
    ]);
    let p = shell(&ws);
    let dirty = td.path().join("old").join("dirty.nss");
    edit(&mut ws, &dirty, "// mine\n");
    std::fs::rename(td.path().join("old"), td.path().join("new")).unwrap();
    std::fs::write(&p, "// two\n").unwrap();
    assert!(ws.handle_fs_change(FsChange::Rescan));
    common::rescan(&mut ws);
    assert_eq!(ws.doc(&p).unwrap().text(), "// two\n");
    let a = td.path().join("new").join("a.nss");
    assert!(ws.doc(&a).is_some());
    assert!(ws.doc(&td.path().join("old").join("a.nss")).is_none());
    assert_eq!(ws.doc(&dirty).unwrap().text(), "// mine\n");
    assert_eq!(ws.conflicts(), &[(dirty, ConflictKind::Deleted)]);
}

#[cfg(windows)]
#[test]
fn a_folder_also_reached_through_a_link_is_listed_once() {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), "").unwrap();
    let real = td.path().join("real");
    std::fs::create_dir(&real).unwrap();
    std::fs::write(real.join("x.nss"), "// 1\n").unwrap();
    let link = td.path().join("a_link");
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .args([&link, &real])
        .output()
        .unwrap();
    assert!(made.status.success());
    let mut ws = Workspace::open(td.path()).unwrap();
    assert_eq!(ws.files().count(), 2);
    std::fs::write(real.join("x.nss"), "// 2\n").unwrap();
    // Reported under the path the project does not list.
    ws.handle_fs_change(FsChange::Modified(real.join("x.nss")));
    assert_eq!(ws.files().count(), 2);
    assert_eq!(ws.doc(&link.join("x.nss")).unwrap().text(), "// 2\n");
}

#[test]
#[ignore = "needs the symlink privilege (Developer Mode)"]
fn watcher_follows_a_linked_file() {
    let td = tempfile::tempdir().unwrap();
    let (proj, dots) = (td.path().join("proj"), td.path().join("dots"));
    std::fs::create_dir(&proj).unwrap();
    std::fs::create_dir(&dots).unwrap();
    let (link, real) = (proj.join("shell.nss"), dots.join("shell.nss"));
    std::fs::write(&real, "// 1\n").unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(&real, &link).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let ws = Workspace::open(&proj).unwrap();
    let dirs = watch_dirs(&ws);
    let w = Watcher::new(&dirs, || {}).unwrap();
    assert!(w.failed().is_empty(), "{:?}", w.failed());
    std::fs::write(&real, "// 2\n").unwrap();
    assert!(poll_until(&w, &FsChange::Modified(link.clone())));
    // The target replaced, as an atomic save does.
    std::fs::write(dots.join("tmp"), "// 3\n").unwrap();
    std::fs::rename(dots.join("tmp"), &real).unwrap();
    assert!(poll_until(&w, &FsChange::Created(link)));
    // While the target is away the watch on its folder stays.
    std::fs::remove_file(&real).unwrap();
    assert_eq!(dirs_after(&ws, &dirs), dirs);
}

/// However many changes come before anybody looks, few are kept: that all is to be looked at.
#[test]
fn thousands_of_changes_become_one_look() {
    let (td, ws) = fixture();
    let sub = td.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let w = Watcher::new(&watch_dirs(&ws), || {}).unwrap();
    for i in 0..3000 {
        std::fs::write(sub.join(format!("{i}.txt")), "x").unwrap();
    }
    // The last of them has come in.
    std::thread::sleep(Duration::from_millis(500));
    let changes = w.poll();
    assert_eq!(changes, [FsChange::Rescan], "{} changes", changes.len());
    // And it goes on as before.
    std::thread::sleep(Duration::from_millis(200));
    w.poll();
    std::fs::write(shell(&ws), "// changed\n").unwrap();
    assert!(poll_until(&w, &FsChange::Modified(shell(&ws))));
}
