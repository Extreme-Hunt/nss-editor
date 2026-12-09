use nss_editor::preview_state::PreviewState;
use nss_editor::workspace::Workspace;
use nss_eval::{FakeSystem, System, Value};
use rowan::{TextRange, TextSize};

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
fn entries_inside_a_hidden_menu_are_greyed_in_the_outline() {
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
    assert!(p.hidden_reason(&file, at("menu(")).is_some());
    let child = p.hidden_reason(&file, at("item(title='c')"));
    assert_eq!(child, Some("inside hidden menu 'm'"));
    assert_eq!(p.hidden_reason(&file, at("item(title='d')")), None);
    let inspector = p.explain(&file, at("item(title='c')")).expect("explained");
    assert_eq!(inspector.reasons, ["inside hidden menu 'm'"]);
}
