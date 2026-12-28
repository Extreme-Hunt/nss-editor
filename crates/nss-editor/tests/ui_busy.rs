//! What runs beside the window: choosing files, opening projects, copies. The window goes on and
//! nothing behind can be changed; what comes too late is dropped.

mod common;

use std::collections::BTreeSet;
use std::io;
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
use nss_editor::work::Progress;
use nss_editor::workspace::{FsChange, Workspace};

/// Waits for its answer, as Windows' window does for the user.
struct FakeAsk {
    answers: Mutex<Receiver<Answer>>,
    asked: Arc<Mutex<Vec<Question>>>,
    progress: Sender<Arc<Progress>>,
}

type Answer = io::Result<Option<PathBuf>>;

impl AskPath for FakeAsk {
    fn ask(&self, question: Question, _: Option<isize>, progress: &Arc<Progress>) -> Answer {
        self.asked.lock().unwrap().push(question);
        let _ = self.progress.send(progress.clone());
        let answers = self.answers.lock().unwrap();
        answers.recv().expect("nobody answers any more")
    }
}

struct Setup {
    h: H,
    answer: Sender<Answer>,
    asked: Arc<Mutex<Vec<Question>>>,
    /// Of each question.
    progress: Receiver<Arc<Progress>>,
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
    let (send_progress, progress) = channel();
    let ask = FakeAsk {
        answers: Mutex::new(answers),
        asked: Arc::clone(&asked),
        progress: send_progress,
    };
    let app = App::new(Some(first.clone()), None).with_ask(Box::new(ask));
    let app = change(app, td.path());
    Setup {
        h: harness_for(app),
        answer,
        asked,
        progress,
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

/// 3000 files that take any machine seconds to copy or zip: 600 MB in all. A few on disk, the others
/// are links to them, of which NTFS allows 1023 for each.
fn fill(dir: &Path) {
    // Without a pattern, as text that packs well is packed fast.
    let mut seed = 1_u32;
    let noise = |_| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed.to_be_bytes()[0]
    };
    let content: Vec<u8> = (0..200_000).map(noise).collect();
    for i in 0..3000 {
        let file = |i: usize| dir.join(format!("{i}.txt"));
        match i % 1000 {
            0 => std::fs::write(file(i), &content).unwrap(),
            _ => std::fs::hard_link(file(i / 1000 * 1000), file(i)).unwrap(),
        }
    }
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
    s.answer.send(Ok(Some(s.second.clone()))).unwrap();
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
        s.answer.send(Ok(None)).unwrap();
        wait(&mut s.h);
        assert!(!s.h.state().is_busy());
        assert_eq!(root(&s.h), s.first);
    }
    assert_eq!(s.asked.lock().unwrap().len(), 3);
    assert_eq!(count(&s.empty), 0);
}

#[test]
fn a_dialog_that_can_not_be_opened_is_said() {
    let mut s = setup();
    let said = "Windows could not open its file dialog: ";
    open_more(&mut s.h, &["File", "Open folder…"]);
    s.answer.send(Err(io::Error::other("no class"))).unwrap();
    wait(&mut s.h);
    assert!(status_text(&s.h).contains(&format!("{said}no class")));
    // Where it was asked for: the status bar is behind this dialog.
    open_more(&mut s.h, &["Shell", "Install folder…"]);
    s.h.get_by_label("Choose folder…").click();
    s.h.run();
    // The thread panics.
    drop(s.answer);
    wait(&mut s.h);
    s.h.get_by_label(&format!("{said}it stopped unexpectedly"));
    assert_eq!(root(&s.h), s.first);
}

/// Windows can take for ever to open its dialog, and takes no input for the window meanwhile.
#[test]
fn a_dialog_that_does_not_come_is_said_and_can_be_given_up() {
    let mut s = setup();
    let title = "Waiting for Windows";
    let start = std::time::Instant::now();
    open_more(&mut s.h, &["File", "Export to folder…"]);
    s.h.step();
    assert!(s.h.query_by_label(title).is_none());
    while s.h.query_by_label(title).is_none() {
        assert!(start.elapsed().as_secs() < 30);
        std::thread::sleep(std::time::Duration::from_millis(50));
        s.h.step();
    }
    assert!(start.elapsed().as_secs() >= 5);
    // It comes after all, and is in sight itself.
    let progress = s.progress.recv().unwrap();
    progress.set_in_sight(true);
    s.h.step();
    assert!(s.h.query_by_label(title).is_none() && s.h.state().is_busy());
    progress.set_in_sight(false);
    s.h.step();
    s.h.get_by_label(title);
    assert!(progress.go_on().is_ok());
    s.h.get_by_label("Cancel").click();
    s.h.step();
    s.h.step();
    assert!(!s.h.state().is_busy());
    assert!(progress.go_on().is_err(), "the dialog is not told to close");
    // Too late.
    s.answer.send(Ok(Some(s.empty.clone()))).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    wait(&mut s.h);
    assert_eq!(count(&s.empty), 0);
    // And another try works.
    open_more(&mut s.h, &["File", "Open folder…"]);
    s.answer.send(Ok(Some(s.second.clone()))).unwrap();
    wait(&mut s.h);
    assert_eq!(root(&s.h), s.second);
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
    s.answer.send(Ok(Some(s.empty.clone()))).unwrap();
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
        fill(&s.first);
        wait(&mut s.h);
        let zip = name.contains("zip");
        let to = if zip {
            s.empty.join("a.zip")
        } else {
            s.empty.clone()
        };
        s.answer.send(Ok(Some(to))).unwrap();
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

/// A long copy isn't thrown away by a click beside the dialog, but Escape cancels it.
#[test]
fn escape_cancels_a_copy_and_a_click_beside_it_does_not() {
    let mut s = setup();
    fill(&s.first);
    wait(&mut s.h);
    s.h.state_mut().copy_and_open(&s.empty);
    while s.h.query_by_label_contains(" of 3001 files").is_none() {
        assert!(s.h.state().is_busy(), "it was done before");
        s.h.step();
    }
    let corner = eframe::egui::pos2(3.0, 3.0);
    s.h.hover_at(corner);
    s.h.drag_at(corner);
    s.h.drop_at(corner);
    s.h.step();
    assert!(s.h.state().is_busy());
    s.h.key_press(Key::Escape);
    s.h.step();
    assert!(!s.h.state().is_busy());
    assert!(status_text(&s.h).contains("Cancelled"));
    assert_eq!(root(&s.h), s.first);
}

/// A new project is made once it is clear that it will be opened.
#[test]
fn a_new_project_that_is_given_up_leaves_nothing() {
    let mut s = setup();
    edit(&mut s.h);
    let new = |s: &mut Setup| {
        open_more(&mut s.h, &["File", "New project…"]);
        s.answer.send(Ok(Some(s.empty.clone()))).unwrap();
        wait(&mut s.h);
    };
    new(&mut s);
    s.h.get_by_label("Cancel").click();
    wait(&mut s.h);
    assert_eq!(count(&s.empty), 0);
    assert_eq!(root(&s.h), s.first);
    new(&mut s);
    s.h.get_by_label("Discard changes").click();
    wait(&mut s.h);
    assert_eq!(root(&s.h), s.empty);
    assert!(s.empty.join("shell.nss").exists());
    // It is refused before the question about what is unsaved.
    edit(&mut s.h);
    let full = s.second.clone();
    open_more(&mut s.h, &["File", "New project…"]);
    s.answer.send(Ok(Some(full))).unwrap();
    wait(&mut s.h);
    assert!(status_text(&s.h).contains("Could not create a project"));
    assert!(s.h.query_by_label("Discard changes").is_none());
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
    s.answer.send(Ok(Some(s.empty.clone()))).unwrap();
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
    s.answer.send(Ok(None)).unwrap();
    wait(&mut s.h);
    assert_eq!((root(&s.h), count(&s.empty)), (s.first.clone(), 0));
    std::fs::remove_file(s._td.path().join("Shell/shell.nss")).unwrap();
    open_more(&mut s.h, &["File", FROM_SHELL]);
    s.answer.send(Ok(Some(s.empty.clone()))).unwrap();
    wait(&mut s.h);
    let why = status_text(&s.h);
    assert!(why.contains("Could not copy Shell's current menu"), "{why}");
    assert_eq!((root(&s.h), count(&s.empty)), (s.first.clone(), 0));
}

/// Shell reads `file` in the folder "home", as the registry's `config` value says. It has private
/// files beside it, and a file it imports with what that needs.
fn with_config_value(file: &'static str) -> impl FnOnce(App, &Path) -> App {
    move |app, td| {
        let home = td.join("home");
        for (name, text) in [
            (
                file,
                "import 'menus/a.nss'\nitem(title='mine' image='pics/a.png' cmd='notes.txt')\n",
            ),
            (
                "menus/a.nss",
                "import 'b.nss'\nitem(title='more of mine' image='pics/none.png')\n",
            ),
            ("menus/b.nss", "item(title='most of mine')\n"),
            ("menus/private.txt", "private"),
            ("pics/a.png", "png"),
            ("pics/private.png", "private"),
            ("private.nss", "private"),
        ] {
            let path = home.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        std::fs::write(td.join("shell.dll"), "dll").unwrap();
        app.with_install(Some(Install {
            dir: td.to_path_buf(),
            found_by: FoundBy::Registry,
            config_override: Some(home.join(file)),
        }))
    }
}

/// Has Shell's current menu copied to the empty folder.
fn start_from_shell(s: &mut Setup) {
    open_more(&mut s.h, &["File", FROM_SHELL]);
    s.answer.send(Ok(Some(s.empty.clone()))).unwrap();
    wait(&mut s.h);
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(at) = dirs.pop() {
        for entry in std::fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else {
                let rel = path.strip_prefix(dir).unwrap();
                found.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    found
}

/// What stands beside that file can be all of the user's documents.
#[test]
fn a_config_elsewhere_is_copied_with_only_what_it_reaches() {
    for file in ["shell.nss", "work.nss"] {
        let mut s = setup_with(with_config_value(file));
        start_from_shell(&mut s);
        assert_eq!(root(&s.h), s.empty, "{}", status_text(&s.h));
        assert_eq!(
            files_in(&s.empty),
            ["menus/a.nss", "menus/b.nss", "pics/a.png", "shell.nss"]
        );
        for title in ["mine", "more of mine", "most of mine"] {
            common::menu_row(&mut s.h, title);
        }
        let note = status_text(&s.h);
        let config = s._td.path().join("home").join(file);
        assert!(note.contains(&config.display().to_string()), "{note}");
        assert!(!note.contains("Apply"), "{note}");
        let not_all = "Only the files that the config names by a relative path were copied; \
                       others it needs may be missing";
        assert!(note.contains(not_all), "{note}");
    }
}

#[test]
fn a_config_elsewhere_that_can_not_be_a_project_is_refused_by_name() {
    type Change = fn(&Path);
    let cases: [(Change, &str); 4] = [
        (
            |home| std::fs::remove_file(home.join("work.nss")).unwrap(),
            "is not there",
        ),
        (
            |home| std::fs::write(home.join("work.nss"), b"\xff\xfe\xff").unwrap(),
            "can't be read",
        ),
        // It would have to be the copy's shell.nss, too.
        (
            |home| {
                std::fs::write(home.join("shell.nss"), "item(title='other')\n").unwrap();
                std::fs::write(home.join("work.nss"), "import 'shell.nss'\n").unwrap();
            },
            "shell.nss",
        ),
        (
            |home| {
                std::fs::write(home.join("../common.nss"), "item(title='other')\n").unwrap();
                std::fs::write(home.join("work.nss"), "import '../common.nss'\n").unwrap();
            },
            "../common.nss",
        ),
    ];
    for (change, why) in cases {
        let mut s = setup_with(with_config_value("work.nss"));
        let home = s._td.path().join("home");
        change(&home);
        start_from_shell(&mut s);
        assert_eq!((root(&s.h), count(&s.empty)), (s.first.clone(), 0));
        let said = status_text(&s.h);
        let config = home.join("work.nss").display().to_string();
        assert!(said.contains(&config) && !said.contains(r"\\?\"), "{said}");
        assert!(said.contains("config value"), "{said}");
        assert!(said.replace(&config, "").contains(why), "{why}: {said}");
    }
}

/// The note of an opened copy would be taken for the project that is still there.
#[test]
fn a_copy_of_shells_menu_that_is_not_opened_says_where_it_is() {
    for fails in [false, true] {
        let mut s = setup_with(with_shell);
        if fails {
            let shell = s._td.path().join("Shell").join("shell.nss");
            std::fs::write(shell, b"\xff\xfe\xff").unwrap();
        } else {
            edit(&mut s.h);
        }
        start_from_shell(&mut s);
        if !fails {
            s.h.get_by_label("Cancel").click();
            wait(&mut s.h);
        }
        assert_eq!(root(&s.h), s.first);
        let said = status_text(&s.h);
        let place = format!("copied to {}, which is not open", s.empty.display());
        assert!(said.contains(&place), "{said}");
        assert!(!said.contains("This is a copy"), "{said}");
        assert_eq!(said.contains("Could not open"), fails, "{said}");
    }
}

#[test]
fn a_copy_of_shells_menu_names_folders_from_elsewhere() {
    let mut s = setup_with(with_shell);
    let other = s._td.path().join("other");
    std::fs::create_dir(&other).unwrap();
    std::fs::write(other.join("x.nss"), "// x\n").unwrap();
    let shell = s._td.path().join("Shell");
    for link in [shell.join("themes"), shell.join("imports").join("x")] {
        assert!(common::make_junction(&other, &link));
    }
    start_from_shell(&mut s);
    let note = status_text(&s.h);
    assert!(note.contains("these link to: imports\\x, themes"), "{note}");
}
