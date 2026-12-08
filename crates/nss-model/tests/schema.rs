use nss_model::schema::*;
use nss_model::{Entry, Root, flatten};
use std::path::{Path, PathBuf};

fn s(p: &[&str]) -> Vec<String> {
    p.iter().map(|x| x.to_string()).collect()
}

fn known(section: &str, path: &[&str]) -> &'static KeySpec {
    match section_key(section, &s(path)) {
        KeyLookup::Known(k) => k,
        KeyLookup::Group => panic!("{section} {path:?}: group"),
        KeyLookup::Unknown { suggestion } => panic!("{section} {path:?}: unknown ({suggestion:?})"),
    }
}

#[test]
fn props_follow_reference() {
    let cmd = prop_spec("cmd").unwrap();
    assert!(cmd.bare);
    assert!(cmd.on.contains("item"));
    for k in ["menu", "separator", "modify", "remove"] {
        assert!(!cmd.on.contains(k), "{k}");
    }
    let title = prop_spec("title").unwrap();
    assert!(title.on.contains("item") && title.on.contains("menu") && title.on.contains("modify"));
    assert_eq!(
        prop_spec("checked").unwrap().value,
        ValueKind::Number {
            min: Some(0.0),
            max: Some(2.0)
        }
    );
    let find = prop_spec("find").unwrap();
    assert!(
        find.on.contains("modify") && find.on.contains("remove") && !find.on.contains("separator")
    );
    assert!(prop_spec("nope").is_none());
}

#[test]
fn modify_allowed_set_is_exact() {
    let mut got: Vec<&str> = prop_specs()
        .iter()
        .filter(|p| p.on.contains("modify"))
        .map(|p| p.name)
        .collect();
    got.sort_unstable();
    let mut want = "type clsid in where find vis mode title tip menu pos sep image image.sel keys checked invoke"
        .split(' ')
        .collect::<Vec<_>>();
    want.sort_unstable();
    assert_eq!(got, want);
}

#[test]
fn separators_accept_reference_set() {
    let mut got: Vec<&str> = prop_specs()
        .iter()
        .filter(|p| p.on.contains("separator"))
        .map(|p| p.name)
        .collect();
    got.sort_unstable();
    let mut want = "where mode type vis pos menu col"
        .split(' ')
        .collect::<Vec<_>>();
    want.sort_unstable();
    assert_eq!(got, want);
}

#[test]
fn theme_keys() {
    assert_eq!(
        known("theme", &["item", "radius"]).value,
        ValueKind::Number {
            min: Some(0.0),
            max: Some(3.0)
        }
    );
    known("theme", &["item", "text", "normal-disabled"]);
    known("theme", &["item", "text", "normal", "disabled"]);
    known("theme", &["item", "text"]);
    assert!(matches!(
        section_key("theme", &s(&["background"])),
        KeyLookup::Group
    ));
    assert_eq!(
        known("theme", &["font", "size"]).value,
        ValueKind::Number {
            min: Some(6.0),
            max: None
        }
    );
}

#[test]
fn settings_keys_and_typos() {
    match section_key("settings", &s(&["tip", "opactiy"])) {
        KeyLookup::Unknown { suggestion } => assert_eq!(suggestion.as_deref(), Some("opacity")),
        _ => panic!("expected unknown"),
    }
    assert_eq!(
        known("settings", &["showdelay"]).value,
        ValueKind::Number {
            min: Some(0.0),
            max: Some(4000.0)
        }
    );
    known("settings", &["modify", "remove", "duplicate"]);
    assert_eq!(
        known("settings", &["exclude", "where"]).value,
        ValueKind::Expr
    );
}

#[test]
fn suggest_threshold() {
    assert_eq!(
        suggest("opactiy", ["opacity", "radius"]).as_deref(),
        Some("opacity")
    );
    assert_eq!(suggest("xyz", ["opacity"]), None);
}

fn nss_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            nss_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "nss") {
            out.push(p);
        }
    }
}

fn check_entry(file: &Path, e: &Entry, bad: &mut Vec<String>) {
    let kind = e.kind_name();
    let mut props = e.props();
    if let Entry::Item(i) = e {
        props.extend(i.command_groups().into_iter().flatten());
    }
    for p in props {
        let name = p.canonical();
        match prop_spec(&name) {
            None => bad.push(format!(
                "{}: unknown prop `{name}` on {kind}",
                file.display()
            )),
            Some(spec) if !spec.on.contains(kind) => bad.push(format!(
                "{}: `{name}` not allowed on {kind}",
                file.display()
            )),
            _ => {}
        }
    }
    match e {
        Entry::Menu(m) => m.body().iter().for_each(|c| check_entry(file, c, bad)),
        Entry::Section(sec) => sec
            .children()
            .iter()
            .for_each(|c| check_entry(file, c, bad)),
        _ => {}
    }
}

#[test]
fn fixtures_use_only_known_names() {
    let mut files = Vec::new();
    nss_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures"),
        &mut files,
    );
    assert_eq!(files.len(), 21);
    let mut checked = 0;
    let mut bad = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap();
        let (root, _) = Root::parse(&text);
        for e in root.entries() {
            check_entry(f, &e, &mut bad);
        }
        for section in ["settings", "theme"] {
            for a in flatten(&root, section) {
                checked += 1;
                if matches!(section_key(section, &a.path), KeyLookup::Unknown { .. }) {
                    bad.push(format!(
                        "{}: unknown key {section}.{}",
                        f.display(),
                        a.path.join(".")
                    ));
                }
            }
        }
    }
    assert!(checked > 100, "only {checked} section assignments walked");
    bad.sort();
    bad.dedup();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
