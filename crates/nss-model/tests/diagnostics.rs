use nss_model::Root;
use nss_model::diagnostics::{DiagCode, Diagnostic, Severity, check_file, check_project};
use nss_model::project::Project;
use std::path::{Path, PathBuf};

fn check(src: &str) -> Vec<Diagnostic> {
    let (root, errors) = Root::parse(src);
    check_file(Path::new("t.nss"), &root, &errors)
}

/// Asserts exactly one diagnostic with `code` exists and returns it.
fn one(src: &str, code: DiagCode) -> Diagnostic {
    let all = check(src);
    let mut hits: Vec<_> = all.iter().filter(|d| d.code == code).cloned().collect();
    assert_eq!(hits.len(), 1, "{src:?} -> {all:#?}");
    hits.remove(0)
}

fn expect(src: &str, code: DiagCode, sev: Severity, msg: &str, suggestion: Option<&str>) {
    let d = one(src, code);
    assert_eq!(d.severity, sev, "{src:?}: {d:?}");
    assert!(
        d.message.contains(msg),
        "{src:?}: {:?} lacks {msg:?}",
        d.message
    );
    assert_eq!(d.suggestion.as_deref(), suggestion, "{src:?}: {d:?}");
}

#[test]
fn unknown_property_suggests() {
    expect(
        "item(titel='a')",
        DiagCode::UnknownProperty,
        Severity::Warning,
        "unknown property 'titel'",
        Some("title"),
    );
}

#[test]
fn not_allowed_on_entry() {
    expect(
        "modify(find='x' cmd='y')",
        DiagCode::NotAllowedOnEntry,
        Severity::Warning,
        "'cmd' is not allowed on modify",
        None,
    );
}

#[test]
fn required_properties() {
    expect(
        "item(cmd='x')",
        DiagCode::MissingRequired,
        Severity::Warning,
        "item needs title or image",
        None,
    );
    expect(
        "modify(title='x')",
        DiagCode::MissingRequired,
        Severity::Warning,
        "needs find or where",
        None,
    );
    expect(
        "remove(title='x')",
        DiagCode::MissingRequired,
        Severity::Warning,
        "needs find or where",
        None,
    );
    expect(
        "modify(find='x')",
        DiagCode::MissingRequired,
        Severity::Warning,
        "modify needs a change besides find/where",
        None,
    );
}

#[test]
fn bare_image_counts_as_present() {
    let all = check("item(image cmd='x')");
    assert!(all.is_empty(), "{all:#?}");
    let all = check("menu(title='m') { item(title='a') }");
    assert!(all.is_empty(), "{all:#?}");
    let all = check("menu(type='back' expanded=true) { item(title='a') }");
    assert!(all.is_empty(), "{all:#?}");
    let all = check("remove(find='x')");
    assert!(all.is_empty(), "{all:#?}");
}

#[test]
fn menu_bodies_are_checked() {
    one(
        "menu(title='m') { item(titel='a') }",
        DiagCode::UnknownProperty,
    );
    one("menu(cmd='m') { }", DiagCode::NotAllowedOnEntry);
}

#[test]
fn item_body_properties_are_checked() {
    expect(
        "item(title='x'){ cmmd='a' }",
        DiagCode::UnknownProperty,
        Severity::Warning,
        "unknown property 'cmmd'",
        Some("cmd"),
    );
    one(
        "item(title='x'){ cmd='a', in='b' }",
        DiagCode::NotAllowedOnEntry,
    );
    one(
        "item(title='x'){ cmd='a', checked=9 }",
        DiagCode::OutOfRange,
    );
    let ok = check("item(title='x'){ cmd='a' args='x', cmd='b' }");
    assert!(ok.is_empty(), "{ok:#?}");
    // Required-props and duplicate-image checks stay head-only.
    let ok = check("item(title='x'){ image=a image=b }");
    assert!(
        ok.iter().all(|d| d.code != DiagCode::DuplicateImage),
        "{ok:#?}"
    );
}

#[test]
fn duplicate_image_is_an_error_on_the_second() {
    let src = "item(title='a' image=x image=y)";
    let d = one(src, DiagCode::DuplicateImage);
    assert_eq!(d.severity, Severity::Error);
    let second = src.rfind("image").unwrap();
    assert_eq!(usize::from(d.range.start()), second, "{d:?}");
    // `image.sel` is a different property.
    let all = check("item(title='a' image=x image.sel=y)");
    assert!(all.iter().all(|d| d.code != DiagCode::DuplicateImage));
}

#[test]
fn type_list() {
    expect(
        "item(title='a' type='file|dirr')",
        DiagCode::BadTypeList,
        Severity::Warning,
        "dirr",
        Some("dir"),
    );
    expect(
        "item(title='a' type=sel.type)",
        DiagCode::BadTypeList,
        Severity::Warning,
        "type must be a literal",
        None,
    );
    let ok = check("item(title='a' type='file|~dir|-drive|*')");
    assert!(ok.is_empty(), "{ok:#?}");
    let ok = check("item(title='a' type='back.dir|drive.back|FILE')");
    assert!(ok.is_empty(), "{ok:#?}");
    one("item(title='a' type='back.dirr')", DiagCode::BadTypeList);
    let ok = check("item(title='a' type='FILE')");
    assert!(ok.is_empty(), "{ok:#?}");
}

#[test]
fn ranges_only_for_numeric_literals() {
    expect(
        "item(title='a' checked=5)",
        DiagCode::OutOfRange,
        Severity::Warning,
        "checked must be 0–2",
        None,
    );
    one("item(title='a' checked=-1)", DiagCode::OutOfRange);
    let ok = check("item(title='a' checked=sel.count>1)");
    assert!(ok.is_empty(), "{ok:#?}");
    let ok = check("item(title='a' checked=2)");
    assert!(ok.is_empty(), "{ok:#?}");
}

#[test]
fn legacy_constructs() {
    expect(
        "static{ }",
        DiagCode::Legacy,
        Severity::Warning,
        "legacy 'static' block is ignored by Shell 1.9.18",
        None,
    );
    one("import theme 'x.nss'", DiagCode::Legacy);
    let ok = check("import lang 'x.nss'");
    assert!(ok.iter().all(|d| d.code != DiagCode::Legacy), "{ok:#?}");
    let ok = check("import 'x.nss'");
    assert!(ok.iter().all(|d| d.code != DiagCode::Legacy), "{ok:#?}");
}

#[test]
fn parse_errors() {
    let d = one("item(title='a'", DiagCode::Parse);
    assert_eq!(d.severity, Severity::Error);
}

fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap();
}

fn project(files: &[(&str, &str)]) -> (tempfile::TempDir, Project) {
    let td = tempfile::tempdir().unwrap();
    for (n, t) in files {
        write(td.path(), n, t);
    }
    let p = Project::open(td.path()).unwrap();
    (td, p)
}

fn named(p: &Project, name: &str) -> PathBuf {
    p.files
        .keys()
        .find(|k| k.file_name().is_some_and(|n| n == name))
        .unwrap()
        .clone()
}

#[test]
fn missing_import() {
    let src = "import 'nope.nss'";
    let (_td, p) = project(&[("shell.nss", src)]);
    let all = check_project(&p);
    let d = all
        .iter()
        .find(|d| d.code == DiagCode::MissingImport)
        .unwrap_or_else(|| panic!("{all:#?}"));
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(d.file, named(&p, "shell.nss"));
    assert_eq!(usize::from(d.range.end()), src.len());
}

#[test]
fn unresolved_import_is_info() {
    let (_td, p) = project(&[("shell.nss", "import @path")]);
    let all = check_project(&p);
    let d = all
        .iter()
        .find(|d| d.code == DiagCode::UnresolvedImport)
        .unwrap_or_else(|| panic!("{all:#?}"));
    assert_eq!(d.severity, Severity::Info);
}

#[test]
fn theme_typo_in_partial() {
    let (_td, p) = project(&[
        ("shell.nss", "theme{ import 'p.nss' }"),
        ("p.nss", "item.radios = 1"),
    ]);
    let all = check_project(&p);
    let d = all
        .iter()
        .find(|d| d.code == DiagCode::UnknownKey)
        .unwrap_or_else(|| panic!("{all:#?}"));
    assert_eq!(d.file, named(&p, "p.nss"));
    assert_eq!(d.severity, Severity::Warning);
    assert_eq!(d.suggestion.as_deref(), Some("radius"));
    assert_eq!(d.range.start(), 0.into());
    assert_eq!(usize::from(d.range.end()), "item.radios = 1".len());
}

#[test]
fn partial_imported_twice_reports_once() {
    let (_td, p) = project(&[
        ("shell.nss", "theme{ import 'p.nss' import 'p.nss' }"),
        ("p.nss", "item.radios = 1"),
    ]);
    let all = check_project(&p);
    let n = all
        .iter()
        .filter(|d| d.code == DiagCode::UnknownKey)
        .count();
    assert_eq!(n, 1, "{all:#?}");
}

#[test]
fn theme_range() {
    let (_td, p) = project(&[("shell.nss", "theme.item.radius = 9")]);
    let all = check_project(&p);
    assert!(
        all.iter().any(|d| d.code == DiagCode::OutOfRange),
        "{all:#?}"
    );
    let (_td, p) = project(&[("shell.nss", "theme.item.opacity = sys.is11 ? default : 65")]);
    let all = check_project(&p);
    assert!(all.is_empty(), "{all:#?}");
}

#[test]
fn settings_keys_are_checked() {
    let (_td, p) = project(&[("shell.nss", "settings{ showdely = 5 }")]);
    let all = check_project(&p);
    let d = all
        .iter()
        .find(|d| d.code == DiagCode::UnknownKey)
        .unwrap_or_else(|| panic!("{all:#?}"));
    assert_eq!(d.suggestion.as_deref(), Some("showdelay"));
}

#[test]
fn unreachable_file_still_checked() {
    let (_td, p) = project(&[("shell.nss", ""), ("x.nss", "item(titel='a')")]);
    let all = check_project(&p);
    let d = all
        .iter()
        .find(|d| d.code == DiagCode::UnknownProperty)
        .unwrap_or_else(|| panic!("{all:#?}"));
    assert_eq!(d.file, named(&p, "x.nss"));
}

#[test]
fn result_is_sorted() {
    let (_td, p) = project(&[
        ("shell.nss", "item(titel='a')\nitem(titel='b')"),
        ("a.nss", "item(titel='a')"),
    ]);
    let all = check_project(&p);
    let keys: Vec<_> = all
        .iter()
        .map(|d| (d.file.clone(), d.range.start()))
        .collect();
    let mut sorted = keys.clone();
    sorted.sort();
    assert_eq!(keys, sorted);
    assert!(all.len() >= 3);
}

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

#[test]
fn real_configs_have_no_false_positives() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures");
    for name in ["user", "upstream"] {
        let td = tempfile::tempdir().unwrap();
        copy_dir(&fixtures.join(name), td.path());
        let p = Project::open(td.path()).unwrap();
        let all = check_project(&p);
        // Stricter than the three required codes: only Info (imports that can't be followed)
        // may remain.
        let bad: Vec<_> = all
            .iter()
            .filter(|d| d.severity != Severity::Info)
            .collect();
        assert!(
            bad.is_empty(),
            "{name}: {bad:#?}\nall diagnostics: {all:#?}"
        );
    }
}

#[test]
fn an_import_on_disk_but_not_loaded_is_reported() {
    let td = tempfile::tempdir().unwrap();
    let root = td.path().join("proj");
    std::fs::create_dir(&root).unwrap();
    write(td.path(), "shared.nss", "item(title='s')");
    write(&root, "extra.txt", "item(title='t')");
    std::fs::write(root.join("bad.nss"), [0xFF, 0x00, 0xFF]).unwrap();
    write(&root, "ok.nss", "item(title='o')");
    let lines = "import '../shared.nss'\nimport 'extra.txt'\nimport 'bad.nss'\nimport 'ok.nss'\n";
    write(&root, "shell.nss", lines);
    let p = Project::open(&root).unwrap();
    let found: Vec<String> = check_project(&p)
        .into_iter()
        .filter(|d| d.code == DiagCode::NotLoadedImport)
        .map(|d| d.message)
        .collect();
    assert_eq!(found.len(), 3, "{found:#?}");
    assert!(found[0].contains("outside the project folder"), "{found:?}");
    assert!(found[1].contains("does not end in .nss"), "{found:?}");
    assert!(found[2].contains("can't be read"), "{found:?}");
}

#[test]
fn an_at_sign_in_an_import_path_is_followed() {
    let (_td, p) = project(&[
        ("shell.nss", "import 'a@@b.nss'\nimport \"@c.nss\""),
        ("a@b.nss", "item(title='x')"),
        ("@c.nss", "item(title='y')"),
    ]);
    assert!(p.unresolved.is_empty());
    assert!(check_project(&p).is_empty(), "{:?}", check_project(&p));
}
