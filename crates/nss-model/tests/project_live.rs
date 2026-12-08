use nss_model::flatten::flatten_project;
use nss_model::project::*;
use std::path::Path;

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dst = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dst);
        } else {
            std::fs::copy(e.path(), dst).unwrap();
        }
    }
}

fn project_with(files: &[(&str, &str)]) -> (tempfile::TempDir, Project) {
    let td = tempfile::tempdir().unwrap();
    for (name, text) in files {
        std::fs::write(td.path().join(name), text).unwrap();
    }
    let p = Project::open(td.path()).unwrap();
    (td, p)
}

fn summary(p: &Project, section: &str) -> Vec<(String, String)> {
    flatten_project(p, section)
        .into_iter()
        .map(|a| {
            (
                a.file.file_name().unwrap().to_string_lossy().into_owned(),
                a.assign.path.join("."),
            )
        })
        .collect()
}

fn pair(f: &str, p: &str) -> (String, String) {
    (f.to_string(), p.to_string())
}

#[test]
fn set_text_updates_import_edges() {
    let (_td, mut p) = project_with(&[("shell.nss", "x = 1\n"), ("b.nss", "y = 2\n")]);
    let shell = p.root.join("shell.nss");
    assert!(p.imports.is_empty());
    assert!(p.set_text(&shell, "import 'b.nss'\n".to_string()));
    let b = p.root.join("b.nss");
    let edge = p.imports.iter().find(|e| e.to == b).expect("edge to b");
    assert!(edge.exists);
    assert_eq!(p.file(&shell).unwrap().text, "import 'b.nss'\n");
    assert!(p.set_text(&shell, "x = 1\n".to_string()));
    assert!(p.imports.iter().all(|e| e.to != b));
    assert!(!p.set_text(&p.root.join("nope.nss"), String::new()));
}

#[test]
fn set_text_keeps_encoding() {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), b"\xEF\xBB\xBFx = 1\n").unwrap();
    let mut p = Project::open(td.path()).unwrap();
    let shell = p.root.join("shell.nss");
    p.set_text(&shell, "x = 2\n".to_string());
    assert_eq!(p.file(&shell).unwrap().encoding, Encoding::Utf8Bom);
}

#[test]
fn insert_and_remove_file_update_exists() {
    let (_td, mut p) = project_with(&[("shell.nss", "import 'c.nss'\n")]);
    let c = p.root.join("c.nss");
    assert!(!p.imports.iter().find(|e| e.to == c).unwrap().exists);
    p.insert_file(SourceFile {
        path: c.clone(),
        text: "z = 1\n".to_string(),
        encoding: Encoding::Utf8,
    });
    assert!(p.imports.iter().find(|e| e.to == c).unwrap().exists);
    assert!(p.file(&c).is_some());
    let removed = p.remove_file(&c).unwrap();
    assert_eq!(removed.text, "z = 1\n");
    assert!(!p.imports.iter().find(|e| e.to == c).unwrap().exists);
    assert!(p.remove_file(&c).is_none());
}

#[test]
fn insert_file_derives_its_own_edges() {
    let (_td, mut p) = project_with(&[("shell.nss", "")]);
    let c = p.root.join("c.nss");
    p.insert_file(SourceFile {
        path: c.clone(),
        text: "import 'shell.nss'\nimport '@bad'\n".to_string(),
        encoding: Encoding::Utf8,
    });
    assert!(p.imports.iter().any(|e| e.from == c && e.exists));
    assert!(p.unresolved.iter().any(|(f, _)| *f == c));
    p.remove_file(&c);
    assert!(p.imports.iter().all(|e| e.from != c));
    assert!(p.unresolved.iter().all(|(f, _)| *f != c));
}

#[cfg(windows)]
#[test]
fn file_lookup_is_case_insensitive_on_windows() {
    let (_td, p) = project_with(&[("shell.nss", "")]);
    assert!(p.file(&p.root.join("SHELL.NSS")).is_some());
}

#[test]
fn flatten_project_follows_imports_in_order() {
    let (_td, p) = project_with(&[
        (
            "shell.nss",
            "theme{ font.size=1 }\nimport 'a.nss'\ntheme{ import 'p.nss' }\n",
        ),
        ("a.nss", "theme.font.size = 2\n"),
        ("p.nss", "border.radius = 3\n"),
    ]);
    assert_eq!(
        summary(&p, "theme"),
        vec![
            pair("shell.nss", "font.size"),
            pair("a.nss", "font.size"),
            pair("p.nss", "border.radius"),
        ]
    );
    assert_eq!(flatten_project(&p, "theme")[2].file, p.root.join("p.nss"));
}

#[test]
fn flatten_project_uses_in_memory_text() {
    let (_td, mut p) = project_with(&[
        ("shell.nss", "import 'a.nss'\n"),
        ("a.nss", "theme.x = 1\n"),
    ]);
    let a = p.root.join("a.nss");
    p.set_text(&a, "theme.x = 1\ntheme.y = 2\n".to_string());
    assert_eq!(summary(&p, "theme").len(), 2);
}

#[test]
fn flatten_project_skips_missing_targets() {
    let (_td, p) = project_with(&[("shell.nss", "import 'gone.nss'\ntheme.x = 1\n")]);
    assert_eq!(summary(&p, "theme"), vec![pair("shell.nss", "x")]);
}

#[test]
fn flatten_project_survives_cycles() {
    let (_td, p) = project_with(&[
        ("shell.nss", "import 'a.nss'\n"),
        ("a.nss", "theme.x = 1\nimport 'b.nss'\n"),
        ("b.nss", "theme.y = 2\nimport 'a.nss'\n"),
    ]);
    assert_eq!(
        summary(&p, "theme"),
        vec![pair("a.nss", "x"), pair("b.nss", "y")]
    );
}

#[test]
fn flatten_project_caps_import_depth() {
    // A chain of 40 files; the walk must stop at depth 32 without overflowing.
    let mut files: Vec<(String, String)> = vec![("shell.nss".into(), "import 'f0.nss'\n".into())];
    for i in 0..40 {
        files.push((
            format!("f{i}.nss"),
            format!("theme.k{i} = 1\nimport 'f{}.nss'\n", i + 1),
        ));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let (_td, p) = project_with(&refs);
    let n = flatten_project(&p, "theme").len();
    assert!((30..=33).contains(&n), "got {n}");
}

#[test]
fn flatten_project_on_user_fixture() {
    let td = tempfile::tempdir().unwrap();
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user"),
        td.path(),
    );
    let p = Project::open(td.path()).unwrap();
    let all = flatten_project(&p, "theme");
    let from = |f: &str, path: &[&str]| {
        all.iter().any(|a| {
            a.file.file_name().unwrap() == f
                && a.assign
                    .path
                    .iter()
                    .map(String::as_str)
                    .eq(path.iter().copied())
        })
    };
    assert!(from(
        "catppuccin-macchiato-blue.nss",
        &["background", "color"]
    ));
    assert!(from("theme.nss", &["font", "name"]));
    assert!(
        all.iter()
            .all(|a| a.file.file_name().unwrap() != "catppuccin-mocha-blue.nss")
    );
}
