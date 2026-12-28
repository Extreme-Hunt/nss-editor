//! What runs beside the window: choosing files, opening projects, copies. The window goes on and
//! nothing behind can be changed; what comes too late is dropped.

mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use common::{
    H, close_minimised, harness_for, open_more, open_project, request_close, sent_commands,
    status_text, tick_minimised, wait,
};
use eframe::egui::{Key, Modifiers, ViewportCommand};
use egui_kittest::kittest::Queryable;
use nss_editor::app::App;
use nss_editor::ask::{AskPath, Question};
use nss_editor::document::EditKind;
use nss_editor::install::{FoundBy, Install, build_plan};
use nss_editor::workspace::{FsChange, Workspace};

/// Waits for its answer, as Windows' window does for the user.
struct FakeAsk {
    answers: Mutex<Receiver<Option<PathBuf>>>,
    asked: Arc<Mutex<Vec<Question>>>,
}

impl AskPath for FakeAsk {
    fn ask(&self, question: Question, _: Option<isize>) -> Option<PathBuf> {
        self.asked.lock().unwrap().push(question);
        self.answers.lock().unwrap().recv().ok().flatten()
    }
}

struct Setup {
    h: H,
    answer: Sender<Option<PathBuf>>,
    asked: Arc<Mutex<Vec<Question>>>,
    /// The open project, another one, and an empty folder.
    first: PathBuf,
    second: PathBuf,
    empty: PathBuf,
    _td: tempfile::TempDir,
}

fn setup() -> Setup {
    setup_with(|app, _| app)
}

/// `change` gets the folder all is in.
fn setup_with(change: impl FnOnce(App, &Path) -> App) -> Setup {
    let td = tempfile::tempdir().unwrap();
    let folder = |name: &str| {
        let dir = td.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        dir
    };
    let (first, second, empty) = (folder("first"), folder("second"), folder("empty"));
    for dir in [&first, &second] {
        std::fs::write(dir.join("shell.nss"), "item(title='a')\n").unwrap();
    }
    let (answer, answers) = channel();
    let asked = Arc::default();
    let ask = FakeAsk {
        answers: Mutex::new(answers),
        asked: Arc::clone(&asked),
    };
    let app = App::new(Some(first.clone()), None).with_ask(Box::new(ask));
    let app = change(app, td.path());
    Setup {
        h: harness_for(app),
        answer,
        asked,
        first,
        second,
        empty,
        _td: td,
    }
}

fn root(h: &H) -> PathBuf {
    h.state().workspace().unwrap().root().to_path_buf()
}

fn edit(h: &mut H) {
    let file = root(h).join("shell.nss");
    let ws = h.state_mut().workspace_mut().unwrap();
    let doc = ws.doc_mut(&file).unwrap();
    doc.set_text(
        "// mine\n".into(),
        EditKind::Other,
        std::time::Instant::now(),
    );
    ws.edited(std::time::Instant::now());
    h.run();
}

fn is_dirty(h: &H) -> bool {
    !h.state().workspace().unwrap().dirty_files().is_empty()
}

fn count(dir: &Path) -> usize {
    std::fs::read_dir(dir).unwrap().count()
}

#[test]
fn the_window_goes_on_while_a_folder_is_chosen() {
    let mut s = setup();
    edit(&mut s.h);
    open_more(&mut s.h, &["File", "Open folder…"]);
    assert!(s.h.state().is_busy());
    // Frames are drawn, but nothing behind can be changed.
    s.h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    s.h.key_press_modifiers(Modifiers::COMMAND, Key::S);
    s.h.run();
    assert!(is_dirty(&s.h));
    let text = std::fs::read_to_string(s.first.join("shell.nss")).unwrap();
    assert_eq!(text, "item(title='a')\n");
    // No second one either.
    s.h.state_mut().open_project(&s.empty);
    s.answer.send(Some(s.second.clone())).unwrap();
    wait(&mut s.h);
    assert_eq!(*s.asked.lock().unwrap(), [Question::Folder]);
    assert_eq!(root(&s.h), s.first);
    s.h.get_by_label("Discard changes").click();
    wait(&mut s.h);
    assert_eq!(root(&s.h), s.second);
}

#[test]
fn choosing_nothing_changes_nothing() {
    let mut s = setup();
    for path in [
        ["File", "New project…"],
        ["File", "Copy project…"],
        ["File", "Export to zip…"],
    ] {
        open_more(&mut s.h, &path);
        s.answer.send(None).unwrap();
        wait(&mut s.h);
        assert!(!s.h.state().is_busy());
        assert_eq!(root(&s.h), s.first);
    }
    assert_eq!(s.asked.lock().unwrap().len(), 3);
    assert_eq!(count(&s.empty), 0);
}

/// The window was closed meanwhile, which asked about unsaved changes, and the user went on.
#[test]
fn an_answer_nobody_waits_for_is_dropped() {
    let mut s = setup();
    edit(&mut s.h);
    open_more(&mut s.h, &["File", "Export to folder…"]);
    request_close(&mut s.h);
    s.h.run();
    s.h.get_by_label("Discard changes");
    s.h.get_by_label("Cancel").click();
    s.h.run();
    open_project(&mut s.h, &s.second);
    s.h.get_by_label("Discard changes").click();
    wait(&mut s.h);
    assert_eq!(root(&s.h), s.second);
    s.answer.send(Some(s.empty.clone())).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    wait(&mut s.h);
    assert_eq!(count(&s.empty), 0);
    assert!(!status_text(&s.h).contains("Exported"));
}

#[test]
fn a_project_that_can_not_be_opened_leaves_the_old_one() {
    let mut s = setup();
    edit(&mut s.h);
    open_project(&mut s.h, &s.second);
    std::fs::remove_file(s.second.join("shell.nss")).unwrap();
    s.h.get_by_label("Discard changes").click();
    wait(&mut s.h);
    // Its unsaved changes, too, although they were to be discarded.
    assert_eq!(root(&s.h), s.first);
    assert!(is_dirty(&s.h));
    assert!(status_text(&s.h).contains("Could not open 'second'"));
}

#[test]
fn opening_goes_on_while_the_window_is_minimised() {
    let mut s = setup();
    s.h.state_mut().open_project(&s.second);
    assert_eq!(root(&s.h), s.first);
    while s.h.state().is_busy() {
        tick_minimised(&mut s.h, Vec::new());
    }
    assert_eq!(root(&s.h), s.second);
}

#[test]
fn a_cancelled_copy_leaves_nothing_and_closing_waits_for_it() {
    for name in ["Copy project…", "Export to folder…", "Export to zip…"] {
        let mut s = setup();
        for i in 0..3000 {
            std::fs::write(s.first.join(format!("{i}.txt")), "x").unwrap();
        }
        wait(&mut s.h);
        let zip = name.contains("zip");
        let to = if zip {
            s.empty.join("a.zip")
        } else {
            s.empty.clone()
        };
        s.answer.send(Some(to)).unwrap();
        open_more(&mut s.h, &["File", name]);
        // It is said what is done, and how far it is.
        while s.h.query_by_label_contains(" of 3001 files").is_none() {
            assert!(s.h.state().is_busy(), "{name}: it was done before");
            s.h.step();
        }
        request_close(&mut s.h);
        assert!(
            sent_commands(&s.h).contains(&ViewportCommand::CancelClose),
            "{name}"
        );
        s.h.get_by_label_contains("The window can close once");
        assert!(count(&s.empty) > 0, "{name}");
        s.h.get_by_label("Cancel").click();
        s.h.run();
        assert!(!s.h.state().is_busy());
        assert!(status_text(&s.h).contains("Cancelled"), "{name}");
        assert_eq!(root(&s.h), s.first);
        // The app ends only once the rest is taken away.
        let empty = s.empty.clone();
        drop(s.h);
        assert_eq!(count(&empty), 0, "{name}");
    }
}

/// Closing the minimised window during a copy brings it back to say why it stays.
#[test]
fn a_copy_keeps_the_minimised_window_open() {
    let mut s = setup();
    for i in 0..500 {
        std::fs::write(s.first.join(format!("{i}.txt")), "x").unwrap();
    }
    s.h.state_mut().copy_and_open(&s.empty);
    close_minimised(&mut s.h);
    wait(&mut s.h);
    assert_eq!(root(&s.h), s.empty);
}

/// The look at all files may have read a file before it was saved, or before it went.
#[test]
fn a_look_never_brings_back_an_older_text() {
    let td = tempfile::tempdir().unwrap();
    for name in ["shell.nss", "gone.nss", "new.nss"] {
        std::fs::write(td.path().join(name), "// old\n").unwrap();
    }
    let (shell, gone) = (td.path().join("shell.nss"), td.path().join("gone.nss"));
    let new = td.path().join("new.nss");
    let mut ws = Workspace::open(td.path()).unwrap();
    std::fs::remove_file(&new).unwrap();
    ws.handle_fs_change(FsChange::Removed(new.clone()));
    ws.start_look();
    let read = nss_model::project::read_files(td.path());

    let now = std::time::Instant::now();
    let doc = ws.doc_mut(&shell).unwrap();
    doc.set_text("// saved\n".into(), EditKind::Other, now);
    ws.save(&shell).unwrap();
    std::fs::remove_file(&gone).unwrap();
    ws.handle_fs_change(FsChange::Removed(gone.clone()));
    std::fs::write(&new, "// new\n").unwrap();
    ws.handle_fs_change(FsChange::Created(new.clone()));

    ws.take_files(read);
    assert_eq!(ws.doc(&shell).unwrap().text(), "// saved\n");
    assert!(ws.doc(&gone).is_none());
    assert_eq!(ws.doc(&new).unwrap().text(), "// new\n");
    assert!(ws.conflicts().is_empty() && ws.dirty_files().is_empty());
}

/// Written after it was read on its own and before the look read it: only the look has seen that.
#[test]
fn a_change_during_a_look_is_not_missed() {
    let td = tempfile::tempdir().unwrap();
    let shell = td.path().join("shell.nss");
    std::fs::write(&shell, "// old\n").unwrap();
    let mut ws = Workspace::open(td.path()).unwrap();
    ws.start_look();
    ws.handle_fs_change(FsChange::Modified(shell.clone()));
    std::fs::write(&shell, "// theirs\n").unwrap();
    ws.take_files(nss_model::project::read_files(td.path()));
    assert_eq!(ws.doc(&shell).unwrap().text(), "// theirs\n");
}

/// Shell's folder as its installer leaves it, never linked to a project.
fn with_shell(app: App, td: &Path) -> App {
    let dir = td.join("Shell");
    std::fs::create_dir_all(dir.join("imports")).unwrap();
    for (name, text) in [
        ("shell.nss", "import 'imports/a.nss'\nitem(title='mine')\n"),
        ("imports/a.nss", "item(title='more of mine')\n"),
        ("shell.dll", "dll"),
        ("notes.md", "notes"),
    ] {
        std::fs::write(dir.join(name), text).unwrap();
    }
    app.with_install(Some(Install {
        dir,
        found_by: FoundBy::Manual,
        config_override: None,
    }))
}

const FROM_SHELL: &str = "Start from Shell's current menu…";

#[test]
fn shells_current_menu_becomes_a_project() {
    let mut s = setup_with(with_shell);
    let shell = s._td.path().join("Shell");
    open_more(&mut s.h, &["File", FROM_SHELL]);
    s.answer.send(Some(s.empty.clone())).unwrap();
    wait(&mut s.h);
    assert_eq!(*s.asked.lock().unwrap(), [Question::Folder]);
    assert_eq!(root(&s.h), s.empty);
    common::menu_row(&mut s.h, "mine");
    common::menu_row(&mut s.h, "more of mine");
    assert_eq!(count(&s.empty), 2);
    let note = status_text(&s.h);
    assert!(
        note.contains("Shell uses it once you choose Apply"),
        "{note}"
    );
    assert!(note.contains("no part of the menu: notes.md"), "{note}");
    // Shell's own folder is as it was, and still is what Shell loads.
    assert_eq!(count(&shell), 4);
    assert!(!s.h.state().window_title().contains("(active)"));
    // What Apply links is all that Shell has now.
    let install = s.h.state().install().unwrap().clone();
    let plan = build_plan(
        &install,
        &s.empty,
        &BTreeSet::new(),
        SystemTime::now(),
        s._td.path(),
    )
    .unwrap();
    for step in plan.steps {
        let there = |dir: &Path| dir.join(&step.name).exists();
        assert_eq!(there(&install.dir), there(&s.empty), "{}", step.name);
    }
}

#[test]
fn starting_from_shell_can_be_left_and_can_fail() {
    let mut s = setup_with(with_shell);
    open_more(&mut s.h, &["File", FROM_SHELL]);
    s.answer.send(None).unwrap();
    wait(&mut s.h);
    assert_eq!((root(&s.h), count(&s.empty)), (s.first.clone(), 0));
    std::fs::remove_file(s._td.path().join("Shell/shell.nss")).unwrap();
    open_more(&mut s.h, &["File", FROM_SHELL]);
    s.answer.send(Some(s.empty.clone())).unwrap();
    wait(&mut s.h);
    let why = status_text(&s.h);
    assert!(why.contains("Could not copy Shell's current menu"), "{why}");
    assert_eq!((root(&s.h), count(&s.empty)), (s.first.clone(), 0));
}
