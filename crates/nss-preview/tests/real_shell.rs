//! The menus of `tools/shell-check/cases`, which are also shown in the real Shell 1.9.18.

use nss_eval::{BackOf, FakeSystem, Rgba, Target, builtin_scenarios};
use nss_model::diagnostics::check_project;
use nss_model::project::Project;
use nss_preview::{MenuNode, NodeKind, PreviewEnv, build_menu_with_budget};
use std::path::{Path, PathBuf};

fn cases_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/shell-check/cases")
}

fn cases() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(cases_dir())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn rows(nodes: &[MenuNode], depth: usize, out: &mut Vec<String>) {
    for n in nodes {
        let title = match n.kind {
            NodeKind::Separator => "—",
            _ => &n.title,
        };
        out.push(format!("{}{title}", "  ".repeat(depth)));
        rows(&n.children, depth + 1, out);
    }
}

fn menu(name: &str) -> Vec<String> {
    let dir = cases_dir().join(name);
    let about = std::fs::read_to_string(dir.join("case.json")).unwrap();
    let about = about
        .lines()
        .find_map(|l| l.trim().strip_prefix("\"target\": \""));
    // The targets the kit knows.
    let (target, several) = match about.and_then(|t| t.strip_suffix("\",")) {
        Some("file") => (Target::File, false),
        Some("files") => (Target::File, true),
        Some("folder") => (Target::Dir, false),
        Some("desktop") => (Target::Back(BackOf::Desktop), false),
        other => panic!("{name}: no target {other:?}"),
    };
    let mut scenario = builtin_scenarios()
        .into_iter()
        .find(|s| s.target == target)
        .unwrap();
    scenario.windows_build = 26100;
    if several {
        scenario.paths = [1, 2].map(|i| format!("C:\\stage\\{i}.txt")).into();
    }
    let black = Rgba {
        r: 0,
        g: 0,
        b: 0,
        a: 255,
    };
    let system = FakeSystem::new();
    let env = PreviewEnv {
        scenario: &scenario,
        system: &system,
        theme_dark: false,
        image_colors: [black; 3],
    };
    let tree = build_menu_with_budget(&Project::open(&dir).unwrap(), &env, None);
    let mut out = Vec::new();
    rows(&tree.root, 0, &mut out);
    out
}

/// A mistake in a case would look like an answer from Shell.
#[test]
fn every_case_is_valid_and_shows_its_control() {
    let names = cases();
    assert!(names.len() >= 9, "{names:?}");
    for name in names {
        let project = Project::open(&cases_dir().join(&name)).unwrap();
        let found = check_project(&project);
        assert!(found.is_empty(), "{name}: {found:?}");
        let rows = menu(&name);
        println!("{name}\n  {}", rows.join("\n  "));
        assert!(rows.iter().any(|r| r == "control"), "{name}: {rows:?}");
    }
}
