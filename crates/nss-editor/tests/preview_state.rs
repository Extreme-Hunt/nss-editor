use nss_editor::document::EditKind;
use nss_editor::preview_state::PreviewState;
use nss_editor::workspace::Workspace;
use nss_eval::{FakeSystem, System, Value};
use nss_preview::columns::Row;
use rowan::{TextRange, TextSize};
use std::time::Instant;

/// A system whose every query panics, standing in for a bug deep in a build.
struct Panicky;

impl System for Panicky {
    fn path_exists(&self, _: &str) -> bool {
        panic!("path_exists")
    }
    fn is_dir(&self, _: &str) -> bool {
        panic!("is_dir")
    }
    fn attributes(&self, _: &str) -> Option<u32> {
        panic!("attributes")
    }
    fn package_path(&self, _: &str) -> Option<String> {
        panic!("package_path")
    }
    fn reg_get(&self, _: &str, _: &str) -> Option<Value> {
        panic!("reg_get")
    }
    fn font_exists(&self, _: &str) -> bool {
        panic!("font_exists")
    }
    fn env(&self, _: &str) -> Option<String> {
        panic!("env")
    }
    fn known_folder(&self, _: &str) -> Option<String> {
        panic!("known_folder")
    }
    fn which(&self, _: &str) -> Option<String> {
        panic!("which")
    }
}

fn open(shell: &str) -> (tempfile::TempDir, Workspace) {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), shell).unwrap();
    let ws = Workspace::open(td.path()).unwrap();
    (td, ws)
}

fn user_titles(p: &PreviewState) -> Vec<String> {
    let tree = p.tree.as_ref().expect("a tree");
    tree.root
        .iter()
        .filter(|n| n.source.is_some())
        .map(|n| n.title.clone())
        .collect()
}

#[test]
fn a_panicking_build_keeps_the_previous_tree_and_says_so() {
    let (_td, ws) = open("item(title='a' where=sys.name != '')");
    let mut p = PreviewState::new(Some(ws.root()));
    p.rebuild(&ws, &FakeSystem::new().with_env("COMPUTERNAME", "pc"));
    assert_eq!(user_titles(&p), ["a"]);
    let built = p.rebuild_count();

    p.rebuild(&ws, &Panicky);
    assert_eq!(user_titles(&p), ["a"], "the previous tree stays");
    assert!(
        p.notes.iter().any(|n| n.contains("preview build failed")),
        "{:?}",
        p.notes
    );
    assert!(
        !p.needs_rebuild(&ws),
        "a failed build is not retried every frame"
    );
    assert_eq!(p.rebuild_count(), built);
}

#[test]
fn after_a_failed_build_the_rows_are_still_of_the_old_text() {
    let (td, mut ws) = open("item(title='a' where=sys.name != '')");
    let mut p = PreviewState::new(Some(ws.root()));
    p.rebuild(&ws, &FakeSystem::new().with_env("COMPUTERNAME", "pc"));
    let built_for = p.built_for;
    assert_eq!(built_for, ws.generation());

    let text = "item(title='b')\nitem(title='a' where=sys.name != '')".to_string();
    let file = td.path().join("shell.nss");
    ws.doc_mut(&file)
        .unwrap()
        .set_text(text, EditKind::Other, Instant::now());
    ws.refresh();
    p.rebuild(&ws, &Panicky);
    assert_eq!(p.built_for, built_for);
    assert!(!p.needs_rebuild(&ws), "nor is it retried");
}

#[test]
fn a_column_is_worked_out_once_per_build_from_the_text_of_the_build() {
    let (td, mut ws) = open("menu(title='m' where=sys.name != '') { item(title='a') }");
    let system = FakeSystem::new().with_env("COMPUTERNAME", "pc");
    let mut p = PreviewState::new(Some(ws.root()));
    assert_eq!(p.column(&[]), None, "nothing is built yet");
    p.rebuild(&ws, &system);
    let find = |rows: &[Row]| rows.iter().find(|r| r.title == "m").cloned();
    let menu = find(p.column(&[]).unwrap()).unwrap();
    let path = [menu.key.unwrap()];
    let inside = |p: &mut PreviewState| {
        let rows = p.column(&path).expect("m is there");
        let titles: Vec<String> = rows.iter().map(|r| r.title.clone()).collect();
        (rows.as_ptr(), titles)
    };
    let first = inside(&mut p);
    assert_eq!(first.1, ["a"]);
    assert_eq!(inside(&mut p), first, "kept until the next build");
    let of_menu = p
        .tree
        .as_ref()
        .unwrap()
        .root
        .iter()
        .find(|n| n.title == "m");
    let source = of_menu.unwrap().source.clone().unwrap();
    assert_eq!(p.path_to(&source).as_deref(), Some(&path[..]));

    let text = "item(title='b' where=sys.name != '')".to_string();
    let file = td.path().join("shell.nss");
    ws.doc_mut(&file)
        .unwrap()
        .set_text(text, EditKind::Other, Instant::now());
    ws.refresh();
    p.rebuild(&ws, &Panicky);
    assert_eq!(inside(&mut p).1, ["a"], "a failed build keeps the menu");
    assert_eq!(p.path_to(&source).as_deref(), Some(&path[..]));
    p.rebuild(&ws, &system);
    assert_eq!(p.column(&path), None, "m is gone");
    let now = p.path_to(&source).unwrap();
    assert_ne!(now, path, "b starts where m did");
}

#[test]
fn font_note_is_not_duplicated() {
    let (_td, ws) = open("item(title='a')");
    let mut p = PreviewState::new(Some(ws.root()));
    p.rebuild(&ws, &FakeSystem::new());
    // Failed rebuilds keep the previous notes, so each one used to add the note again.
    for _ in 0..2 {
        p.invalidate();
        p.rebuild(&ws, &Panicky);
        p.note_fonts_pending();
    }
    let n = p
        .notes
        .iter()
        .filter(|n| n.contains("font list is still loading"))
        .count();
    assert_eq!(n, 1, "{:?}", p.notes);
}

#[test]
fn entries_inside_a_hidden_menu_are_explained_by_it() {
    let text = "menu(title='m' where=0)\n{\n\titem(title='c')\n}\nitem(title='d')";
    let (_td, ws) = open(text);
    let mut p = PreviewState::new(Some(ws.root()));
    p.rebuild(&ws, &FakeSystem::new());
    let tree = p.tree.as_ref().unwrap();
    let menu = tree
        .hidden
        .iter()
        .find(|h| h.title == "m")
        .expect("m hidden");
    let file = menu.source.file.clone();
    let at = |needle: &str| {
        let start = TextSize::from(text.find(needle).unwrap() as u32);
        TextRange::new(start, start + TextSize::from(needle.len() as u32))
    };
    let mut explained = |needle: &str| p.explain(&file, at(needle)).expect("explained").clone();
    assert!(!explained("menu(").shown);
    let child = explained("item(title='c')");
    assert!(!child.shown);
    assert_eq!(
        child.reasons,
        ["the submenu 'm' is left out by its `where`"]
    );
    let other = explained("item(title='d')");
    assert!(other.shown);
    assert_eq!(other.reasons, [""; 0]);
}

fn broken_scenarios(root: &std::path::Path) -> std::path::PathBuf {
    let dir = root.join(".nss-editor");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("scenarios.toml"), "[[scenario\nbroken").unwrap();
    dir
}

#[test]
fn bad_backup_is_never_overwritten() {
    let (_td, ws) = open("item(title='a')");
    let dir = broken_scenarios(ws.root());
    let mut p = PreviewState::new(Some(ws.root()));
    p.save_as(ws.root(), "one").unwrap();
    std::fs::write(dir.join("scenarios.toml"), "[[scenario\nsecond").unwrap();
    let mut p = PreviewState::new(Some(ws.root()));
    p.save_as(ws.root(), "two").unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.join("scenarios.toml.bad")).unwrap(),
        "[[scenario\nbroken"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("scenarios.toml.bad.1")).unwrap(),
        "[[scenario\nsecond"
    );
}

#[test]
fn scenario_names_are_case_insensitive() {
    let (_td, ws) = open("item(title='a')");
    let mut p = PreviewState::new(Some(ws.root()));
    let count = p.scenarios.len();
    p.save_as(ws.root(), "file").unwrap();
    assert_eq!(p.scenarios.len(), count);
    assert_eq!(p.current, 0);
    assert!(p.select_scenario_named("FILE"));
}

#[test]
fn font_family_retry_is_capped() {
    let ctx = eframe::egui::Context::default();
    let tries = (0..40)
        .filter(|_| nss_editor::fonts::font_retry(&ctx, "Nope Sans"))
        .count();
    assert_eq!(tries, 20);
    // Reported once, for the preview to turn into a note.
    assert_eq!(nss_editor::fonts::take_gave_up(&ctx), ["Nope Sans"]);
    assert!(nss_editor::fonts::take_gave_up(&ctx).is_empty());
    // Another family has its own tries.
    assert!(nss_editor::fonts::font_retry(&ctx, "Other"));
}

#[test]
fn saving_a_scenario_keeps_those_added_since_the_project_opened() {
    let (_td, ws) = open("item(title='a')");
    let mut p = PreviewState::new(Some(ws.root()));
    p.save_as(ws.root(), "one").unwrap();
    let file = ws.root().join(".nss-editor/scenarios.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, format!("{text}\n[[scenario]]\nname = 'ByHand'\n")).unwrap();
    p.save_as(ws.root(), "two").unwrap();
    assert!(p.select_scenario_named("ByHand"));
    let again = PreviewState::new(Some(ws.root()));
    let names: Vec<&str> = again.scenarios[5..].iter().map(|s| &*s.name).collect();
    assert_eq!(names, ["one", "ByHand", "two"]);
}

#[test]
fn app_dir_is_the_detected_install() {
    let (_td, ws) = open("item(title=app.dir)");
    let mut p = PreviewState::new(Some(ws.root()));
    let dir = std::path::Path::new(r"D:\Tools\Shell");
    p.set_install_dir(Some(dir));
    p.rebuild(&ws, &FakeSystem::new());
    assert_eq!(user_titles(&p), [r"D:\Tools\Shell"]);
    // The same install again is no reason to build; another one is.
    p.set_install_dir(Some(dir));
    assert!(!p.needs_rebuild(&ws));
    p.set_install_dir(None);
    assert!(p.needs_rebuild(&ws));
    p.rebuild(&ws, &FakeSystem::new());
    assert_eq!(user_titles(&p), [r"C:\Program Files\Nilesoft Shell"]);

    // A folder the scenario sets itself stays.
    let mut sc = p.scenario().clone();
    sc.install_dir = r"E:\Own".into();
    p.edit_scenario(sc);
    p.set_install_dir(Some(dir));
    p.rebuild(&ws, &FakeSystem::new());
    assert_eq!(user_titles(&p), [r"E:\Own"]);
}
