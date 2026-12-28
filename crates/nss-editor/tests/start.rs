//! The app as `main` starts it: what an earlier session left behind is offered, a crash is
//! reported, and the Shell install and the folder for Apply's backups are known.

mod common;

use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use common::*;
use eframe::egui;
use egui_kittest::kittest::{NodeT as _, Queryable};
use nss_editor::app::App;
use nss_editor::config::{Settings, load_settings, save_settings};
use nss_editor::document::EditKind;
use nss_editor::install::{FoundBy, Install};
use nss_editor::recovery::Recovery;
use nss_editor::workspace::Workspace;

/// The hook that reports crashes is there once for the whole process.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// The folders of a user, with an install that the settings name and one that is found without.
struct Setup {
    _td: tempfile::TempDir,
    config: PathBuf,
    data: PathBuf,
    project: PathBuf,
    chosen: PathBuf,
    found: PathBuf,
    _alone: MutexGuard<'static, ()>,
}

fn install(dir: &Path, found_by: FoundBy) -> Option<Install> {
    Some(Install {
        dir: dir.to_path_buf(),
        found_by,
        config_override: None,
    })
}

fn setup() -> Setup {
    let alone = ONE_AT_A_TIME.lock();
    let td = tempfile::tempdir().unwrap();
    let folder = |name: &str| {
        let dir = td.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        dir
    };
    let s = Setup {
        config: folder("config"),
        data: folder("data"),
        project: folder("project"),
        chosen: folder("chosen"),
        found: folder("found"),
        _td: td,
        _alone: alone.unwrap_or_else(PoisonError::into_inner),
    };
    std::fs::write(s.shell(), "// one\n").unwrap();
    for dir in [&s.chosen, &s.found] {
        std::fs::write(dir.join("shell.dll"), "dll").unwrap();
        // Apply moves it to the backups.
        std::fs::write(dir.join("shell.nss"), "// Shell's\n").unwrap();
    }
    let settings = Settings {
        install_dir: Some(s.chosen.clone()),
        ..Settings::default()
    };
    save_settings(&s.config, &settings).unwrap();
    s
}

impl Drop for Setup {
    /// Takes the hook back: it would write its report into this folder again once that is gone.
    fn drop(&mut self) {
        // Not allowed while the test fails.
        if !std::thread::panicking() {
            let _ = std::panic::take_hook();
        }
    }
}

impl Setup {
    fn shell(&self) -> PathBuf {
        self.project.join("shell.nss")
    }

    fn start(&self) -> H {
        harness_as_started(self.app(egui::Context::default()))
    }

    /// The app with the project named on the command line.
    fn app(&self, ctx: egui::Context) -> App {
        let (found, for_helper) = (self.found.clone(), self.chosen.clone());
        let build = nss_editor::start::app(
            Some(self.config.clone()),
            Some(self.data.clone()),
            Some(self.project.clone()),
            move |settings| match &settings.install_dir {
                Some(dir) => install(dir, FoundBy::Manual),
                None => install(&found, FoundBy::Registry),
            },
            move || install(&for_helper, FoundBy::Registry),
        );
        build(ctx)
    }
}

#[test]
fn unsaved_text_that_a_crash_left_behind_is_offered() {
    let s = setup();
    let mut ws = Workspace::open(&s.project).unwrap();
    let now = Instant::now();
    let doc = ws.doc_mut(&s.shell()).unwrap();
    doc.set_text("// mine\n".into(), EditKind::Other, now);
    ws.edited(now);
    let mut session = Recovery::new(&s.data);
    session.write(Some(&ws), now).unwrap();
    drop(session);

    let mut h = s.start();
    h.get_by_label("Restore").click();
    wait(&mut h);
    let ws = h.state().workspace().unwrap();
    assert_eq!(ws.doc(&s.shell()).unwrap().text(), "// mine\n");
}

/// The project is read from before the first frame on, and the window has to draw what was found.
/// Until that frame egui passes on only the first of the requests for one.
#[test]
fn reading_the_project_wakes_the_window() {
    let s = setup();
    let ctx = egui::Context::default();
    let (wake, woken) = channel();
    ctx.set_request_repaint_callback(move |_| {
        let _ = wake.send(());
    });
    let mut app = s.app(ctx);
    app.finish_work();
    assert!(app.workspace().is_some());
    assert!(
        woken.try_recv().is_ok(),
        "nothing asks the window for a frame"
    );
}

#[test]
fn a_crash_is_reported() {
    let s = setup();
    let _h = s.start();
    let crash = std::panic::catch_unwind(|| panic!("the test's crash"));
    assert!(crash.is_err());
    let log = std::fs::read_to_string(nss_editor::crash::log_path(&s.data)).unwrap();
    assert!(log.contains("the test's crash"), "{log}");
}

#[test]
fn the_install_is_known_and_found_again() {
    let s = setup();
    let mut h = s.start();
    let known = |h: &H| h.state().install().map(|i| i.dir.clone());
    assert_eq!(known(&h), Some(s.chosen.clone()));
    open_more(&mut h, &["Shell", "Install folder…"]);
    h.get_by_label("Reset").click();
    h.run();
    assert_eq!(load_settings(&s.config).install_dir, None);
    assert_eq!(known(&h), Some(s.found.clone()));
}

/// Apply needs the install that the elevated helper finds, and the app's folder for the backups.
#[test]
fn apply_is_ready_with_a_folder_for_the_backups() {
    let s = setup();
    let mut h = s.start();
    let ws = h.state().workspace().expect("the project is open");
    assert_eq!(ws.root(), s.project);
    h.get_by_label("Apply…").click();
    h.run();
    click_in_list(&mut h, "Parts", "Changes");
    h.get_by_label_contains(&s.data.join("backups").display().to_string());
    let apply = h.get_by_label("Apply (administrator)");
    assert!(!apply.accesskit_node().is_disabled());
}
