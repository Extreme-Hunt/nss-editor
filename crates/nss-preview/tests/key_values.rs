use nss_eval::{FakeSystem, Rgba, Scenario, builtin_scenarios};
use nss_model::ast::{Entry, Root};
use nss_model::locate::entry_starting_at;
use nss_model::project::Project;
use nss_preview::{FieldValue, KeyValue, PreviewEnv, build_menu, key_values, target_file};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const GREY: Rgba = Rgba {
    r: 100,
    g: 100,
    b: 100,
    a: 255,
};

fn scenario(build: u32) -> Scenario {
    let mut sc = builtin_scenarios()
        .into_iter()
        .find(|s| s.name == "File")
        .unwrap();
    sc.windows_build = build;
    sc
}

fn user_project() -> Project {
    Project::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user"))
        .unwrap()
}

fn values(p: &Project, sc: &Scenario, section: &str) -> BTreeMap<String, KeyValue> {
    let system = FakeSystem::new();
    let env = PreviewEnv {
        scenario: sc,
        system: &system,
        theme_dark: false,
        image_colors: [GREY; 3],
    };
    let tree = build_menu(p, &env);
    key_values(p, &tree, &env, section)
}

/// The last two path components, `/`-separated.
fn tail2(f: &Path) -> String {
    let parts: Vec<_> = f.components().rev().take(2).collect();
    format!(
        "{}/{}",
        parts[1].as_os_str().to_string_lossy(),
        parts[0].as_os_str().to_string_lossy()
    )
}

#[test]
fn background_opacity_sources() {
    let p = user_project();
    let kv = values(&p, &scenario(22631), "theme");
    let k = &kv["background.opacity"];
    let files: Vec<String> = k.sources.iter().map(|s| tail2(&s.file)).collect();
    assert_eq!(
        files,
        ["themes/catppuccin-macchiato-blue.nss", "imports/theme.nss"]
    );
    // Windows 11: the winner is the bare `default`, never the number.
    assert_ne!(k.value, FieldValue::Text("65".into()));
    let win11 = k.value.clone();

    let kv = values(&p, &scenario(19045), "theme");
    let k = &kv["background.opacity"];
    assert_eq!(k.value, FieldValue::Text("65".into()));
    assert_ne!(k.value, win11);
}

#[test]
fn spellings_merge() {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(
        td.path().join("shell.nss"),
        "theme{ item.text.normal-disabled = #111111 }\nimport 'a.nss'\n",
    )
    .unwrap();
    std::fs::write(
        td.path().join("a.nss"),
        "theme{ item.text.normal.disabled = #222222 }\n",
    )
    .unwrap();
    let p = Project::open(td.path()).unwrap();
    let kv = values(&p, &scenario(22631), "theme");
    let disabled: Vec<&String> = kv.keys().filter(|k| k.contains("disabled")).collect();
    assert_eq!(disabled.len(), 1, "{disabled:?}");
    let k = &kv[disabled[0].as_str()];
    assert_eq!(k.sources.len(), 2);
    assert_eq!(k.sources[0].file.file_name().unwrap(), "shell.nss");
    assert_eq!(k.sources[1].file.file_name().unwrap(), "a.nss");
}

#[test]
fn commented_import_ignored() {
    let p = user_project();
    let kv = values(&p, &scenario(22631), "theme");
    for k in kv.values() {
        for s in &k.sources {
            let f = s.file.to_string_lossy();
            assert!(!f.contains("mocha") && !f.contains("latte"), "{f}");
        }
    }
}

#[test]
fn target_is_theme_nss() {
    let p = user_project();
    let want: PathBuf = p.root.join("imports").join("theme.nss");
    assert_eq!(target_file(&p, "theme"), want);
}

#[test]
fn site_starts_refind_their_assigns() {
    let p = user_project();
    let kv = values(&p, &scenario(22631), "theme");
    let mut checked = 0;
    for k in kv.values() {
        for s in &k.sources {
            let text = &p.file(&s.file).expect("file in project").text;
            let (root, _) = Root::parse(text);
            let entry = entry_starting_at(&root, s.site_start);
            assert!(
                matches!(entry, Some(Entry::Assign(_))),
                "{} in {}",
                k.canonical,
                s.file.display()
            );
            checked += 1;
        }
    }
    assert!(checked > 0);
}

#[test]
fn target_file_defaults_and_skips_partials() {
    let (td, p) = tmp_project(
        "theme{ background.color = #111111 }
",
        &[],
    );
    assert_eq!(target_file(&p, "settings"), td.path().join("shell.nss"));
    drop(td);

    // Written only in a file imported inside the section: new keys can't go there.
    let (td, p) = tmp_project(
        "theme{ import 'a.nss' }
",
        &[(
            "a.nss",
            "background.color = #222222
",
        )],
    );
    assert_eq!(target_file(&p, "theme"), td.path().join("shell.nss"));
    drop(td);

    // The last write in a file imported at the top level, before a partial one.
    let (_td, p) = tmp_project(
        "import 'b.nss'
theme{ import 'a.nss' }
",
        &[
            (
                "a.nss",
                "background.color = #222222
",
            ),
            (
                "b.nss",
                "theme{ background.color = #333333 }
",
            ),
        ],
    );
    assert_eq!(target_file(&p, "theme").file_name().unwrap(), "b.nss");
}

fn tmp_project(shell: &str, extra: &[(&str, &str)]) -> (tempfile::TempDir, Project) {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), shell).unwrap();
    for (name, text) in extra {
        std::fs::write(td.path().join(name), text).unwrap();
    }
    let p = Project::open(td.path()).unwrap();
    (td, p)
}
