//! The recovery copy of unsaved texts, the prompt that offers it, and the crash report.

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::*;
use eframe::egui::{Key, Modifiers};
use egui_kittest::kittest::Queryable;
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
        Recovery::new(&self.data).left_behind().len()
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
    let left = Recovery::new(&s.data).left_behind();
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
    h.run();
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
    h.run();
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
    h.run();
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
    h.run();
    assert!(status_text(&h).contains("Could not open"));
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
