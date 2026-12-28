//! The recovery copy of unsaved texts, the prompt that offers it, and the crash report.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::*;
use eframe::egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT, Queryable};
use nss_editor::app::App;
use nss_editor::document::EditKind;
use nss_editor::recovery::{DELAY, Recovery};
use nss_editor::workspace::Workspace;

struct Setup {
    _td: tempfile::TempDir,
    proj: PathBuf,
    data: PathBuf,
}

fn setup() -> Setup {
    let td = tempfile::tempdir().unwrap();
    let (proj, data) = (td.path().join("proj"), td.path().join("data"));
    std::fs::create_dir(&proj).unwrap();
    std::fs::write(proj.join("shell.nss"), "// one\n").unwrap();
    Setup {
        _td: td,
        proj,
        data,
    }
}

impl Setup {
    fn shell(&self) -> PathBuf {
        self.proj.join("shell.nss")
    }

    fn app(&self, project: Option<PathBuf>) -> H {
        harness_for(App::new(project, None).with_data_dir(self.data.clone()))
    }

    /// The unsaved text `text` of shell.nss left behind by a session that ended.
    fn crash_with(&self, text: &str) {
        let mut ws = Workspace::open(&self.proj).unwrap();
        edit(&mut ws, &self.shell(), text);
        let mut r = Recovery::new(&self.data);
        r.write(Some(&ws), Instant::now()).unwrap();
    }

    fn left(&self) -> usize {
        Recovery::new(&self.data).left_behind().0.len()
    }

    /// The copies on disk, also those of running sessions.
    fn copies(&self) -> usize {
        std::fs::read_dir(self.data.join("recovery")).map_or(0, |d| {
            d.filter(|e| e.as_ref().unwrap().path().extension().unwrap() == "json")
                .count()
        })
    }
}

fn edit(ws: &mut Workspace, path: &Path, text: &str) {
    let now = Instant::now();
    let doc = ws.doc_mut(path).unwrap();
    doc.set_text(text.into(), EditKind::Other, now);
    ws.edited(now);
}

fn shell_text(h: &H, s: &Setup) -> String {
    let ws = h.state().workspace().unwrap();
    ws.doc(&s.shell()).unwrap().text().to_string()
}

#[test]
fn copy_is_written_soon_after_an_edit_and_removed_after_the_save() {
    let s = setup();
    let mut ws = Workspace::open(&s.proj).unwrap();
    let mut r = Recovery::new(&s.data);
    let t0 = Instant::now();
    r.tick(Some(&ws), t0).unwrap();
    assert!(!r.pending());
    edit(&mut ws, &s.shell(), "// a\n");
    r.tick(Some(&ws), t0).unwrap();
    assert!(r.pending() && s.copies() == 0);
    // Typing on does not put it off.
    edit(&mut ws, &s.shell(), "// ab\n");
    r.tick(Some(&ws), t0 + DELAY).unwrap();
    assert!(!r.pending() && s.copies() == 1);
    assert_eq!(s.left(), 0, "its session is still running");

    ws.save(&s.shell()).unwrap();
    r.tick(Some(&ws), t0 + DELAY).unwrap();
    assert_eq!(
        std::fs::read_dir(s.data.join("recovery")).unwrap().count(),
        0
    );

    edit(&mut ws, &s.shell(), "// abc\n");
    r.write(Some(&ws), t0).unwrap();
    drop(r);
    let left = Recovery::new(&s.data).left_behind().0;
    assert_eq!(left.len(), 1);
    let kept = &left[0].1.files[0];
    assert_eq!(
        (kept.text.as_str(), kept.base.as_deref()),
        ("// abc\n", Some("// ab\n"))
    );
}

/// eframe runs no more than `App::logic` for a minimised window.
#[test]
fn an_edit_right_before_the_window_is_minimised_is_kept() {
    let s = setup();
    let mut h = s.app(Some(s.proj.clone()));
    type_in_editor(&mut h, "// mine");
    let kept = (0..50).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        tick_minimised(&mut h, Vec::new());
        s.copies() == 1
    });
    assert!(kept, "no copy was written");
}

#[test]
fn restore_brings_the_text_back_unsaved() {
    let s = setup();
    s.crash_with("// mine\n");
    // Started without a project.
    let mut h = s.app(None);
    h.get_by_label("Restore").click();
    common::wait(&mut h);
    assert_eq!(shell_text(&h, &s), "// mine\n");
    assert_eq!(std::fs::read_to_string(s.shell()).unwrap(), "// one\n");
    assert!(h.query_by_label("Restore").is_none());
    assert_eq!(s.left(), 0);
    assert_eq!(s.copies(), 1, "kept for this session");
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run();
    assert_eq!(std::fs::read_to_string(s.shell()).unwrap(), "// mine\n");
    assert_eq!(s.copies(), 0);
}

#[test]
fn restore_over_a_newer_file_asks() {
    let s = setup();
    s.crash_with("// mine\n");
    std::fs::write(s.shell(), "// theirs\n").unwrap();
    let mut h = s.app(Some(s.proj.clone()));
    h.get_by_label("Restore").click();
    common::wait(&mut h);
    h.get_by_label("Keep mine");
    h.get_by_label("Reload").click();
    h.run();
    assert_eq!(shell_text(&h, &s), "// theirs\n");
}

#[test]
fn a_deleted_file_comes_back_unsaved() {
    let s = setup();
    let gone = s.proj.join("sub").join("gone.nss");
    std::fs::create_dir(s.proj.join("sub")).unwrap();
    std::fs::write(&gone, "// g\n").unwrap();
    let mut ws = Workspace::open(&s.proj).unwrap();
    edit(&mut ws, &gone, "// mine\n");
    Recovery::new(&s.data)
        .write(Some(&ws), Instant::now())
        .unwrap();
    std::fs::remove_dir_all(s.proj.join("sub")).unwrap();
    let mut h = s.app(None);
    h.get_by_label("Restore").click();
    common::wait(&mut h);
    assert!(!gone.exists());
    let ws = h.state_mut().workspace_mut().unwrap();
    ws.save(&gone).unwrap();
    assert_eq!(std::fs::read_to_string(&gone).unwrap(), "// mine\n");
}

#[test]
fn not_now_asks_again_and_discard_does_not() {
    let s = setup();
    s.crash_with("// mine\n");
    let mut h = s.app(Some(s.proj.clone()));
    h.get_by_label("Not now").click();
    h.run();
    assert_eq!(shell_text(&h, &s), "// one\n");
    drop(h);
    let mut h = s.app(Some(s.proj.clone()));
    h.get_by_label("Discard").click();
    h.run();
    drop(h);
    assert!(s.app(None).query_by_label("Restore").is_none());
}

#[test]
fn a_project_that_is_gone_keeps_the_copy() {
    let s = setup();
    s.crash_with("// mine\n");
    std::fs::rename(&s.proj, s.proj.with_file_name("moved")).unwrap();
    let mut h = s.app(None);
    h.get_by_label("Restore").click();
    common::wait(&mut h);
    let said = status_text(&h);
    assert!(said.contains("Could not open"));
    assert_eq!(s.left(), 1);
    let (copy, _) = Recovery::new(&s.data).left_behind().0.remove(0);
    let place = format!("The unsaved text is still in {}", copy.display());
    assert!(said.contains(&place), "{said}");
    assert!(
        said.contains(&format!("back to {}", s.proj.display())),
        "{said}"
    );
    // In the error, which wraps: a note is cut off at the end of its line.
    let error = h
        .get_all_by_label_contains("Could not open")
        .next()
        .unwrap();
    let error = error.accesskit_node();
    let error = error.label().or_else(|| error.value()).unwrap();
    assert!(error.contains(&place), "{error}");
}

/// Each is offered, also when the newest one can't be put back or is to wait.
#[test]
fn an_older_copy_is_not_hidden_behind_a_newer_one() {
    for (answer, left) in [("Restore", 1), ("Not now", 1), ("Discard", 0)] {
        let mut s = setup();
        s.crash_with("// older\n");
        std::thread::sleep(Duration::from_millis(1100));
        let older = s.proj.clone();
        s.proj = older.with_file_name("newer");
        std::fs::create_dir(&s.proj).unwrap();
        std::fs::write(s.shell(), "// two\n").unwrap();
        s.crash_with("// newer\n");
        std::fs::remove_dir_all(&s.proj).unwrap();
        let mut h = s.app(None);
        h.get_by_label_contains(&s.proj.display().to_string());
        h.get_by_label(answer).click();
        common::wait(&mut h);
        h.get_by_label_contains(&older.display().to_string());
        h.get_by_label("Restore").click();
        common::wait(&mut h);
        s.proj = older;
        assert_eq!(shell_text(&h, &s), "// older\n", "{answer}");
        assert!(h.query_by_label("Restore").is_none());
        assert_eq!(s.left(), left, "{answer}");
    }
}

/// The next one waits for the next start: opening its project would close this one.
#[test]
fn after_a_text_is_put_back_no_other_is_offered() {
    let s = setup();
    s.crash_with("// older\n");
    std::thread::sleep(Duration::from_millis(1100));
    s.crash_with("// newer\n");
    let mut h = s.app(None);
    h.get_by_label("Restore").click();
    common::wait(&mut h);
    assert_eq!(shell_text(&h, &s), "// newer\n");
    assert!(h.query_by_label("Restore").is_none());
    assert_eq!(s.left(), 1);
}

#[test]
fn edits_in_the_app_are_kept_until_closing_with_discard() {
    let s = setup();
    let mut h = s.app(Some(s.proj.clone()));
    h.state_mut().open_file(&s.shell());
    h.run();
    type_in_editor(&mut h, "x");
    std::thread::sleep(DELAY + Duration::from_millis(100));
    h.step();
    assert_eq!(s.copies(), 1);
    request_close(&mut h);
    h.run();
    h.get_by_label("Discard changes").click();
    h.step();
    h.step();
    assert_eq!(s.copies(), 0);
}

#[test]
fn a_panic_leaves_a_report() {
    let s = setup();
    nss_editor::crash::install_hook(s.data.clone());
    assert!(std::panic::catch_unwind(|| panic!("the test's panic")).is_err());
    let _ = std::panic::take_hook();
    let log = std::fs::read_to_string(nss_editor::crash::log_path(&s.data)).unwrap();
    for part in [
        "the test's panic",
        "recovery.rs:",
        concat!("NSS Editor ", env!("CARGO_PKG_VERSION")),
    ] {
        assert!(log.contains(part), "{part} missing in {log}");
    }
    assert!(!log.contains("LOCALAPPDATA") && log.lines().count() > 5);
}

#[test]
fn what_is_typed_in_the_frame_of_the_close_is_asked_about() {
    let s = setup();
    let mut h = s.app(Some(s.proj.clone()));
    type_in_editor(&mut h, "y");
    h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    h.run();
    assert!(
        !h.state()
            .workspace()
            .unwrap()
            .doc(&s.shell())
            .unwrap()
            .is_dirty()
    );
    h.event(eframe::egui::Event::Text("x".into()));
    request_close(&mut h);
    assert!(sent_commands(&h).contains(&eframe::egui::ViewportCommand::CancelClose));
    h.run();
    h.get_by_label("Save before closing?");
}

#[test]
fn a_copy_that_cannot_be_read_is_said_once() {
    let s = setup();
    let dir = s.data.join("recovery");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("1-1.json"), "{ half").unwrap();
    std::fs::write(dir.join("1-1.lock"), "").unwrap();
    s.crash_with("// mine\n");
    let h = s.app(None);
    let said = status_text(&h);
    assert!(said.contains("1-1.json.bad"), "{said}");
    h.get_by_label("Restore");
    drop(h);
    let kept = std::fs::read_to_string(dir.join("1-1.json.bad")).unwrap();
    assert_eq!(kept, "{ half");
    let h = s.app(None);
    assert!(!status_text(&h).contains("1-1"));
}

/// The month it stays counts from then on, however old the copy is.
#[test]
fn an_old_damaged_copy_stays_for_a_month_too() {
    let s = setup();
    let dir = s.data.join("recovery");
    std::fs::create_dir_all(&dir).unwrap();
    let copy = dir.join("1-1.json");
    std::fs::write(&copy, "{ half").unwrap();
    let file = std::fs::File::options().write(true).open(&copy).unwrap();
    let day = Duration::from_secs(24 * 3600);
    file.set_modified(std::time::SystemTime::now() - day * 40)
        .unwrap();
    drop(file);
    for _ in 0..2 {
        drop(s.app(None));
        assert!(dir.join("1-1.json.bad").exists());
    }
}

/// The project opens after the app said what it found at the start.
#[test]
fn what_is_said_at_the_start_stays_when_the_project_opens() {
    let s = setup();
    let dir = s.data.join("recovery");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("1-1.json"), "{ half").unwrap();
    let h = s.app(Some(s.proj.clone()));
    assert!(status_text(&h).contains("1-1.json.bad"));
}

#[test]
fn what_is_left_over_goes_at_the_next_start() {
    let s = setup();
    let make = |folder: &str, name: &str, days: u64| {
        let path = s.data.join(folder).join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{}").unwrap();
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        let day = Duration::from_secs(24 * 3600);
        let then = std::time::SystemTime::now() - day * u32::try_from(days).unwrap();
        file.set_modified(then).unwrap();
        path
    };
    let gone = [
        make("plans", "20260101-000000.json", 2),
        make("plans", "20260101-000000.result.json", 2),
        make("recovery", "1-1.lock", 2),
        make("recovery", "1-2.json.77.tmp", 2),
        make("recovery", ".1-2.json.77.0.nss-tmp", 2),
        make("recovery", "1-3.json.bad", 40),
    ];
    let stays = [
        // Another window may be applying right now.
        make("plans", "20260102-000000.json", 0),
        make("plans", "notes.txt", 2),
        make("recovery", "1-4.lock", 0),
        make("recovery", "1-5.json.bad", 2),
        make("backups/20260101-000000", "shell.nss", 400),
    ];
    drop(s.app(None));
    for path in gone {
        assert!(!path.exists(), "{} is still there", path.display());
    }
    for path in stays {
        assert!(path.exists(), "{} is gone", path.display());
    }
}

#[test]
fn a_deleted_file_comes_back_in_its_encoding() {
    let utf16 = |text: &str| -> Vec<u8> {
        let units = std::iter::once(0xFEFF).chain(text.encode_utf16());
        units.flat_map(u16::to_le_bytes).collect()
    };
    let bom = |text: &str| [b"\xEF\xBB\xBF", text.as_bytes()].concat();
    for encode in [&utf16 as &dyn Fn(&str) -> Vec<u8>, &bom] {
        let s = setup();
        std::fs::write(s.shell(), "import 'a.nss'\n").unwrap();
        let file = s.proj.join("a.nss");
        std::fs::write(&file, encode("// a\n")).unwrap();
        let mut ws = Workspace::open(&s.proj).unwrap();
        edit(&mut ws, &file, "// \u{e9}\n");
        Recovery::new(&s.data)
            .write(Some(&ws), Instant::now())
            .unwrap();
        std::fs::remove_file(&file).unwrap();
        let mut h = s.app(None);
        h.get_by_label("Restore").click();
        common::wait(&mut h);
        h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, Key::S);
        h.run();
        assert_eq!(std::fs::read(&file).unwrap(), encode("// \u{e9}\n"));
    }
}
