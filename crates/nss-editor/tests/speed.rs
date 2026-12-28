//! How long a frame takes with the largest project there is, as a user would feel it. Run it on a
//! quiet machine, a few times, against another version:
//! `cargo test --release -p nss-editor --test speed -- --ignored --nocapture`

mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use common::copy_dir;
use eframe::egui::{self, Event, Pos2, RawInput, Rect, Shape, pos2, vec2};
use nss_editor::app::{App, Selection, Tab};
use nss_editor::document::EditKind;
use nss_editor::workspace::REFRESH_DELAY;
use nss_eval::FakeSystem;
use nss_preview::columns::RowKey;

const HEIGHT: f32 = 800.0;

/// What is open; for the scroll, where the pointer is and how high the window. The menu needs a low
/// one to have something to scroll. In a version without tabs this is all of the window, scrolled at
/// another place.
const SCREENS: [(&str, Tab, Pos2, f32); 3] = [
    ("Menu", Tab::Menu, pos2(100.0, 300.0), 480.0),
    ("Preview", Tab::Preview, pos2(200.0, 300.0), 480.0),
    ("Text", Tab::Text, pos2(500.0, 300.0), HEIGHT),
];

/// How far the wheel goes in a frame, little enough for egui not to smooth it, and after how many
/// frames it turns around: before the end is reached.
const STEP: f32 = 6.0;
const TURN: usize = 10;

fn open(app: &mut App, tab: Tab) {
    app.set_tab(tab);
}

struct Window {
    ctx: egui::Context,
    app: App,
    time: f64,
    height: f32,
    /// Where the texts of the last frame are, by what they start with.
    texts: Vec<(String, Pos2)>,
}

/// Adds the texts in `shape`.
fn texts_in(shape: &Shape, to: &mut Vec<(String, Pos2)>) {
    match shape {
        Shape::Text(t) => to.push((t.galley.text().chars().take(40).collect(), t.pos)),
        Shape::Vec(all) => all.iter().for_each(|s| texts_in(s, to)),
        _ => {}
    }
}

impl Window {
    /// One frame with what is drawn made into triangles, as the app does.
    fn frame(&mut self, events: Vec<Event>) -> Duration {
        self.time += 1.0 / 60.0;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, self.height))),
            time: Some(self.time),
            events,
            ..RawInput::default()
        };
        let start = Instant::now();
        let mut frame = eframe::Frame::_new_kittest();
        let mut out = self.ctx.run_ui(input, |ui| {
            eframe::App::logic(&mut self.app, ui.ctx(), &mut frame);
            self.app.show(ui);
        });
        let shapes = std::mem::take(&mut out.shapes);
        let drawn = start.elapsed();
        self.texts.clear();
        for s in &shapes {
            texts_in(&s.shape, &mut self.texts);
        }
        let start = Instant::now();
        std::hint::black_box(self.ctx.tessellate(shapes, out.pixels_per_point));
        let took = drawn + start.elapsed();
        // There is no GPU to give them to.
        out.textures_delta.clear();
        took
    }

    /// A frame in which the wheel turns by `by`, and what the one before it scrolled is drawn.
    fn scrolled(&mut self, by: f32) -> Duration {
        self.frame(vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Wheel,
            delta: vec2(0.0, by),
            phase: egui::TouchPhase::Move,
            modifiers: egui::Modifiers::NONE,
        }])
    }

    /// Whether the last frame drew a text a step up or down from where it was in `before`.
    fn has_moved(&self, before: &[(String, Pos2)]) -> bool {
        before.iter().any(|(text, at)| {
            let is_it = |(t, p): &(String, Pos2)| {
                t == text && ((p.y - at.y).abs() - STEP).abs() < 0.6 && p.x == at.x
            };
            !text.is_empty() && self.texts.iter().any(is_it)
        })
    }

    /// The frames until nothing moves.
    fn frames(&mut self) -> Duration {
        (0..4).map(|_| self.frame(Vec::new())).sum()
    }
}

/// "median (from the 10th to the 90th of 100)", in ms.
fn told(mut all: Vec<Duration>) -> String {
    all.sort();
    let at = |share: usize| all[(all.len() - 1) * share / 100].as_secs_f64() * 1000.0;
    format!("{:6.2} ({:.2} to {:.2})", at(50), at(10), at(90))
}

/// The entry whose text starts at `needle`.
fn entry(app: &App, file: &Path, needle: &str) -> Selection {
    let text = app.workspace().unwrap().doc(file).unwrap().text();
    let from = text.find(needle).unwrap();
    let to = from + text[from..].find(')').unwrap() + 1;
    let at = |i: usize| rowan::TextSize::new(i as u32);
    Selection {
        file: file.to_path_buf(),
        range: rowan::TextRange::new(at(from), at(to)),
    }
}

/// Two of Windows' entries in the right-click menu.
fn windows_entries(app: &App) -> Vec<RowKey> {
    let all = &app.preview().tree.as_ref().unwrap().root;
    let key = |title| all.iter().find(|n| n.title == title).unwrap().key();
    vec![key("Copy").unwrap(), key("Delete").unwrap()]
}

#[test]
#[ignore = "measures time; for a release build on a quiet machine"]
fn frames_of_the_largest_project() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user");
    for (screen, tab, pointer, height) in SCREENS {
        let td = tempfile::tempdir().unwrap();
        copy_dir(&fixture, td.path());
        println!("{screen}");
        let mut app = App::new(Some(td.path().to_path_buf()), None);
        app.finish_work();
        app.set_system(Box::new(FakeSystem::new()));
        app.set_build_budget(None);
        app.set_icon_patience(std::time::Duration::MAX);
        common::draw_svgs();
        let time = 0.0;
        let ctx = egui::Context::default();
        let mut w = Window {
            ctx,
            app,
            time,
            height: HEIGHT,
            texts: Vec::new(),
        };
        w.frames();
        open(&mut w.app, tab);
        let images: PathBuf = td.path().join("imports/images.nss");
        w.app.open_file(&images);
        w.frames();
        let idle: Vec<_> = (0..200).map(|_| w.frame(Vec::new())).collect();

        w.height = height;
        w.frame(vec![Event::PointerMoved(pointer)]);
        w.frames();
        let by = |i: usize| match (i / TURN).is_multiple_of(2) {
            true => -STEP,
            false => STEP,
        };
        w.scrolled(by(0));
        let scroll: Vec<_> = (1..=200)
            .map(|i| {
                let before = w.texts.clone();
                let took = w.scrolled(by(i));
                assert!(w.has_moved(&before), "{screen}: frame {i} stands still");
                took
            })
            .collect();
        w.height = HEIGHT;
        w.frames();

        let develop = td.path().join("imports/develop.nss");
        let entries = [
            entry(&w.app, &develop, "item(title='Notepad'"),
            entry(&w.app, &develop, "item(title='Nvim'"),
        ];
        let select = |w: &mut Window, i: usize| {
            let start = Instant::now();
            w.app.select(entries[i % 2].clone());
            let took = start.elapsed();
            took + w.frames()
        };
        let selection: Vec<_> = (0..60).map(|i| select(&mut w, i)).collect();

        // Typing in the largest file: at first the text alone, then the menu built of it.
        let edit = |w: &mut Window, wait: Duration| {
            let ws = w.app.workspace_mut().unwrap();
            ws.set_refresh_delay(wait);
            let doc = ws.doc_mut(&images).unwrap();
            let text = match doc.text().strip_suffix(" // x") {
                Some(text) => text.to_string(),
                None => format!("{} // x", doc.text()),
            };
            let start = Instant::now();
            doc.set_text(text, EditKind::Typing, start);
            ws.edited(start);
            start.elapsed() + w.frames()
        };
        w.app.open_file(&images);
        w.frames();
        let typing: Vec<_> = (0..40).map(|_| edit(&mut w, Duration::MAX)).collect();
        let builds = w.app.preview().rebuild_count();
        let built: Vec<_> = (0..40).map(|_| edit(&mut w, Duration::ZERO)).collect();
        assert_eq!(w.app.preview().rebuild_count(), builds + 40);

        for (what, all) in [
            ("nothing", idle),
            ("a scroll", scroll),
            ("a selection, 4 frames", selection),
            ("typing, 4 frames", typing),
            ("an edit with its build, 4 frames", built),
        ] {
            println!("  {what:34}{}", told(all));
        }

        // What rules change it is looked up for each.
        if let Tab::Menu = tab {
            w.app
                .workspace_mut()
                .unwrap()
                .set_refresh_delay(REFRESH_DELAY);
            let keys = windows_entries(&w.app);
            let select = |w: &mut Window, i: usize| {
                w.app.select_windows(keys[i % 2].clone());
                w.frames()
            };
            let all = (0..60).map(|i| select(&mut w, i)).collect();
            println!("  {:34}{}", "a Windows entry, 4 frames", told(all));
        }
    }
}

/// Opening and looking at a project whose folder holds 10,000 other files: no frame waits for the
/// disk. Printed are the longest frame, and how long it takes beside the window.
#[test]
#[ignore = "measures time; for a release build on a quiet machine"]
fn frames_beside_a_large_folder() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user");
    let (first, large) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    copy_dir(&fixture, first.path());
    copy_dir(&fixture, large.path());
    for i in 0..100 {
        let dir = large.path().join(format!("other{i}"));
        std::fs::create_dir(&dir).unwrap();
        for j in 0..100 {
            std::fs::write(dir.join(format!("{j}.txt")), "x").unwrap();
        }
    }
    let mut app = App::new(Some(first.path().to_path_buf()), None);
    app.finish_work();
    app.set_system(Box::new(FakeSystem::new()));
    let mut w = Window {
        ctx: egui::Context::default(),
        app,
        time: 0.0,
        height: HEIGHT,
        texts: Vec::new(),
    };
    w.frames();
    w.app.finish_work();
    // Frames until `is_done`, and a second more.
    let watch = |w: &mut Window, what: &str, is_done: &dyn Fn(&App) -> bool| {
        let start = Instant::now();
        let (mut done, mut longest) = (None, Duration::ZERO);
        while done.is_none_or(|at: Instant| at.elapsed() < Duration::from_secs(1)) {
            longest = longest.max(w.frame(Vec::new()));
            if done.is_none() && is_done(&w.app) {
                done = Some(Instant::now());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let took = done.unwrap() - start;
        println!("  {what:34}longest frame {longest:?}, done after {took:?}");
    };
    let start = Instant::now();
    w.app.open_project(large.path());
    println!("  {:34}{:?}", "asking to open it", start.elapsed());
    watch(&mut w, "opening", &|app| {
        app.workspace().unwrap().root() == large.path()
    });
    let new = large.path().join("new").join("joined.nss");
    std::fs::create_dir(new.parent().unwrap()).unwrap();
    std::fs::write(&new, "// new\n").unwrap();
    watch(&mut w, "a folder that joins", &|app| {
        app.workspace().unwrap().doc(&new).is_some()
    });
}

/// 20,000 files that another program writes into the open project's folder, in the window's sight and
/// while it is minimised: the longest frame.
#[test]
#[ignore = "measures time; for a release build on a quiet machine"]
fn frames_while_thousands_of_files_join() {
    const FILES: usize = 20_000;
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user");
    for minimised in [false, true] {
        let td = tempfile::tempdir().unwrap();
        copy_dir(&fixture, td.path());
        let mut app = App::new(Some(td.path().to_path_buf()), None);
        app.finish_work();
        app.set_system(Box::new(FakeSystem::new()));
        let mut w = Window {
            ctx: egui::Context::default(),
            app,
            time: 0.0,
            height: HEIGHT,
            texts: Vec::new(),
        };
        w.frames();
        w.app.finish_work();
        let dir = td.path().join("new");
        std::fs::create_dir(&dir).unwrap();
        let mut write = Some(std::thread::spawn(move || {
            for i in 0..FILES {
                std::fs::write(dir.join(format!("{i}.txt")), "x").unwrap();
            }
        }));
        if minimised {
            // No frame until it comes back.
            write.take().unwrap().join().unwrap();
        }
        let (mut longest, mut quiet) = (Duration::ZERO, Instant::now());
        while quiet.elapsed() < Duration::from_secs(1) {
            longest = longest.max(w.frame(Vec::new()));
            if write.as_ref().is_some_and(|w| !w.is_finished()) {
                quiet = Instant::now();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        println!("  minimised: {minimised:5} longest frame {longest:?}");
    }
}

/// `n` entries with all that one usually has: about 240 bytes each.
fn entries(n: usize, more: &str) -> String {
    let entry = |i: usize| {
        format!(
            "\titem(mode=\"single\" type='file|dir|back.dir|drive' title='Open entry {i} with the editor'\n\t\timage=\\uE1{:02X} tip='The tip of entry number {i}'\n\t\tcmd='C:\\Program Files\\Made up\\bin\\editor.exe' args='--entry {i} \"@sel.path\"' {more})\n",
            i % 100
        )
    };
    (0..n).map(entry).collect()
}

/// A project folder with these files.
fn project(files: &[(&str, String)]) -> tempfile::TempDir {
    let td = tempfile::tempdir().unwrap();
    for (name, text) in files {
        let path = td.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    td
}

fn in_a_submenu(entries: &str) -> tempfile::TempDir {
    project(&[("shell.nss", format!("menu(title='Many') {{\n{entries}}}\n"))])
}

/// Projects of ten times the largest there is, each with much of one thing, and how many it has.
fn large(times: usize) -> Vec<(&'static str, tempfile::TempDir)> {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user");
    let copies = tempfile::tempdir().unwrap();
    let mut shell = String::new();
    for i in 0..10 * times {
        copy_dir(&fixture, &copies.path().join(format!("copy{i}")));
        shell += &format!("import 'copy{i}/shell.nss'\n");
    }
    std::fs::write(copies.path().join("shell.nss"), shell).unwrap();
    let rule = |i| format!("modify(find='Entry {i}' where=sel.count>0 title='Named {i}')\n");
    let rules: String = (0..2000 * times).map(rule).collect();
    let imported = |i: usize| format!("import 'parts/p{i}.nss'\n");
    let imports: String = (0..100 * times).map(imported).collect();
    let mut parts: Vec<(String, String)> = (0..100 * times)
        .map(|i| (format!("parts/p{i}.nss"), entries(1, "")))
        .collect();
    parts.push(("shell.nss".into(), imports));
    let parts: Vec<(&str, String)> = parts.iter().map(|(n, t)| (&**n, t.clone())).collect();
    vec![
        ("entries", in_a_submenu(&entries(1000 * times, ""))),
        (
            "entries at the top level",
            project(&[("shell.nss", entries(1000 * times, ""))]),
        ),
        ("copies of the largest project", copies),
        (
            "unknown properties",
            in_a_submenu(&entries(1000 * times, "foo=1")),
        ),
        ("rules", project(&[("shell.nss", rules)])),
        ("imports", project(&parts)),
    ]
}

const TABS: [Tab; 4] = [Tab::Menu, Tab::Preview, Tab::Files, Tab::Text];

/// The longest frame after an edit, with and without its build.
fn measure_edits(projects: Vec<(&str, tempfile::TempDir)>, tabs: &[Tab], rounds: usize) {
    for (what, td) in projects {
        for &tab in tabs {
            let mut app = App::new(Some(td.path().to_path_buf()), None);
            app.set_system(Box::new(FakeSystem::new()));
            app.set_build_budget(None);
            let mut w = Window {
                ctx: egui::Context::default(),
                app,
                time: 0.0,
                height: HEIGHT,
                texts: Vec::new(),
            };
            w.app.finish_work();
            w.frames();
            w.app.finish_work();
            open(&mut w.app, tab);
            let file = td.path().join("shell.nss");
            w.app.open_file(&file);
            w.frames();
            let mut edit = |wait: Duration| {
                let ws = w.app.workspace_mut().unwrap();
                ws.set_refresh_delay(wait);
                let doc = ws.doc_mut(&file).unwrap();
                let text = match doc.text().strip_suffix(" // x") {
                    Some(text) => text.to_string(),
                    None => format!("{} // x", doc.text()),
                };
                let now = Instant::now();
                doc.set_text(text, EditKind::Typing, now);
                ws.edited(now);
                (0..4).map(|_| w.frame(Vec::new())).max().unwrap()
            };
            let typing = (0..rounds).map(|_| edit(Duration::MAX)).collect();
            let built = (0..rounds).map(|_| edit(Duration::ZERO)).collect();
            let idle = (0..rounds).map(|_| w.frame(Vec::new())).collect();
            println!("{what}, {tab:?}");
            println!("  {:34}{}", "typing, longest frame", told(typing));
            println!("  {:34}{}", "its build, longest frame", told(built));
            println!("  {:34}{}", "nothing", told(idle));
        }
    }
}

#[test]
#[ignore = "measures time; for a release build on a quiet machine"]
fn edits_in_ten_times_the_largest_project() {
    measure_edits(large(1), &TABS, 20);
}

/// Nothing may hang here; it need not be quick.
#[test]
#[ignore = "measures time; for a release build on a quiet machine"]
fn edits_in_a_hundred_times_the_largest_project() {
    measure_edits(large(10), &TABS, 3);
}

/// Text that runs from right to left takes more to lay out, but no more for each entry in a larger
/// file.
#[test]
#[ignore = "measures time; for a release build on a quiet machine"]
fn edits_in_text_from_right_to_left() {
    let hebrew = |n| {
        let all = entries(n, "").replace("Open entry", "פתח ערך");
        in_a_submenu(&all.replace("with the editor", "בעורך"))
    };
    for (n, rounds) in [(1000, 20), (10_000, 3)] {
        println!("{n} entries");
        let latin = in_a_submenu(&entries(n, ""));
        let both = vec![("Latin titles", latin), ("Hebrew titles", hebrew(n))];
        measure_edits(both, &[Tab::Text], rounds);
    }
}

/// Taking in a look at 500 files in 50 folders when nothing changed, as every few seconds while a
/// linked folder is gone: this is done in a frame.
#[test]
#[ignore = "measures time; for a release build on a quiet machine"]
fn a_look_at_many_files() {
    let td = tempfile::tempdir().unwrap();
    for i in 0..50 {
        let dir = td.path().join(format!("folder{i}"));
        std::fs::create_dir(&dir).unwrap();
        for j in 0..10 {
            std::fs::write(dir.join(format!("{j}.nss")), "// x\n").unwrap();
        }
    }
    std::fs::write(td.path().join("shell.nss"), "// x\n").unwrap();
    let mut ws = nss_editor::workspace::Workspace::open(td.path()).unwrap();
    let mut all: Vec<Duration> = (0..20)
        .map(|_| {
            ws.start_look();
            let found = nss_model::project::read_files(ws.root());
            let start = Instant::now();
            ws.take_files(found);
            start.elapsed()
        })
        .collect();
    all.sort();
    println!("  median {:?}, longest {:?}", all[10], all[19]);
}
