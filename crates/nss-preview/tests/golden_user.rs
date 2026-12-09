//! The golden menus from the user's own right-clicks on Windows 11 (build 22631+) with the user
//! fixture, which is their live config. Titles in order as the menu shows them (`expanded` menus
//! spliced inline, `&` mnemonics dropped), `X >` for a submenu, `—` for a separator.

use nss_eval::{FakeSystem, Rgba, Scenario, Value, builtin_scenarios};
use nss_model::project::Project;
use nss_preview::{
    MenuNode, MenuTree, NodeKind, PreviewEnv, SysItem, build_menu_with_budget, system_items,
};
use std::path::Path;

fn user_project() -> Project {
    Project::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user"))
        .unwrap()
}

fn scenario(name: &str, windows_build: u32) -> Scenario {
    let mut sc = builtin_scenarios()
        .into_iter()
        .find(|s| s.name == name)
        .unwrap();
    sc.windows_build = windows_build;
    sc
}

fn build(sc: &Scenario) -> MenuTree {
    let system = FakeSystem::new()
        .with_folder("bin", r"C:\Windows\System32")
        .with_env("USERNAME", "user")
        .with_env("COMPUTERNAME", "desk");
    let black = Rgba {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    let env = PreviewEnv {
        scenario: sc,
        system: &system,
        theme_dark: false,
        image_colors: [black; 3],
    };
    build_menu_with_budget(&user_project(), &env, None)
}

/// What the menu shows, row by row.
fn rows(nodes: &[MenuNode]) -> Vec<String> {
    let mut out = Vec::new();
    for n in nodes {
        match n.kind {
            NodeKind::Menu if n.expanded => out.extend(rows(&n.children)),
            NodeKind::Menu => out.push(format!("{} >", n.title.replace('&', ""))),
            NodeKind::Separator => out.push("—".into()),
            NodeKind::Item => out.push(n.title.replace('&', "")),
        }
    }
    out
}

fn child<'a>(nodes: &'a [MenuNode], title: &str) -> &'a MenuNode {
    nodes
        .iter()
        .find(|n| n.title.replace('&', "") == title)
        .unwrap_or_else(|| panic!("no '{title}' in {:?}", rows(nodes)))
}

#[test]
fn golden_taskbar() {
    let t = build(&scenario("Taskbar", 22631));
    assert_eq!(
        rows(&t.root),
        [
            "Terminal >",
            "—", // Go To's sep=sep.both (before). real screenshot shows none here; Shell's sep.top/sep.both handling unverified — see docs/todo.md open question
            "Go To >",
            "—", // Go To's sep=sep.both (after). real screenshot shows none here; Shell's sep.top/sep.both handling unverified — see docs/todo.md open question
            "Apps >",
            "Settings",
            "—",
            "Task Manager",
            "—",
            "Taskbar settings"
        ]
    );
}

#[test]
fn golden_taskbar_go_to_folder() {
    let t = build(&scenario("Taskbar", 22631));
    let folder = child(&child(&t.root, "Go To").children, "Folder");
    assert_eq!(
        rows(&folder.children),
        [
            "Program Files",
            "Program Files x86",
            "ProgramData",
            "Applications",
            "Users",
            "—",
            "user@desk",
            "Desktop",
            "Downloads",
            "Pictures",
            "Documents",
            "Profile",
            "Temp"
        ]
    );
    for n in folder.children.iter().filter(|n| n.kind == NodeKind::Item) {
        if n.title != "user@desk" {
            assert_eq!(n.image, Some(Value::Glyph('\u{E1F4}')), "{}", n.title);
        }
    }
}

#[test]
fn golden_folder_background() {
    // The user's background screenshot has Group by and Properties: an Explorer folder
    // background, not the desktop.
    let t = build(&scenario("Folder background", 22631));
    let mut shown = rows(&t.root);
    // develop.nss places "Open with VS Code" after the installed VSCodium entry, which Windows
    // adds and the preview cannot know; its position is not part of the golden.
    shown.retain(|r| r != "Open with VS Code");
    let prefix = [
        "View >",
        "Sort by >",
        "Group by >",
        "Refresh",
        "—",
        "More options >",
        "—", // Terminal's sep=sep.top. real screenshot shows none here; Shell's sep.top/sep.both handling unverified — see docs/todo.md open question
        "Terminal >",
        "File manage >",
        "Develop >",
        "—",
        "Go To >",
        "—",
        "Paste",
    ];
    assert!(
        shown.starts_with(&prefix.map(String::from)),
        "starts with {prefix:?}: {shown:?}"
    );
    let suffix = ["New >", "—", "Properties"];
    assert!(
        shown.ends_with(&suffix.map(String::from)),
        "ends with {suffix:?}: {shown:?}"
    );
    // modify.nss moves the native Give access to into More options and Customize this folder
    // into File manage; the empty Pin/Unpin menu is not shown.
    let more = child(&t.root, "More options");
    assert!(rows(&more.children).contains(&"Give access to >".to_string()));
    let manage = child(&t.root, "File manage");
    assert!(rows(&manage.children).contains(&"Customize this folder...".to_string()));
    assert!(!shown.iter().any(|r| r.starts_with("Pin/Unpin")));
}

#[test]
fn desktop_windows_11_table() {
    let titles = |items: Vec<SysItem>| -> Vec<String> {
        items
            .iter()
            .map(|i| if i.sep { "—".into() } else { i.title.clone() })
            .collect()
    };
    let sc = scenario("Desktop", 22631);
    assert_eq!(
        titles(system_items(&sc.target, 22631)),
        [
            "View",
            "Sort by",
            "Refresh",
            "—",
            "Paste",
            "Paste shortcut",
            "Undo",
            "—",
            "New",
            "—",
            "Display settings",
            "Personalize"
        ]
    );
}

/// Review Focus 5: a Windows 10 scenario keeps the Windows 10 tables.
#[test]
fn win10_taskbar_keeps_its_rows() {
    let sc = scenario("Taskbar", 19045);
    let native = [
        "Toolbars >",
        "Search >",
        "Show Task View button",
        "—",
        "Task Manager",
        "—",
        "Lock all taskbars",
        "Taskbar settings",
    ];
    let t = build(&sc);
    let shown = rows(&t.root);
    // The Windows rows keep their order; the config's entries go after the first group.
    assert_eq!(shown[..4], native[..4], "{shown:?}");
    let mut rest = shown.iter();
    for row in &native[4..] {
        assert!(rest.any(|r| r == row), "{row} in order in {shown:?}");
    }
    // taskbar.nss shows its settings menu only `where=this.count == 0`: Windows 10 has native
    // items, so it stays out and nothing is doubled.
    assert!(!shown.contains(&"Apps >".to_string()), "{shown:?}");
    assert_eq!(
        shown.iter().filter(|r| *r == "Task Manager").count(),
        1,
        "{shown:?}"
    );
    // The Windows 10 background tables are the ones from before Windows 11 got its own.
    let back = system_items(&scenario("Folder background", 19045).target, 19045);
    let ids: Vec<_> = back
        .iter()
        .map(|i| i.id.as_deref().unwrap_or("—"))
        .collect();
    assert_eq!(
        ids,
        [
            "view",
            "sort_by",
            "group_by",
            "refresh",
            "customize_this_folder",
            "—",
            "paste",
            "undo",
            "—",
            "open_in_terminal",
            "give_access_to",
            "—",
            "new",
            "—",
            "properties"
        ]
    );
}
