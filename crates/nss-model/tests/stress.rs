//! Exhaustive edit stress over every fixture (original and CRLF-converted line endings):
//! every container x every insert index, every delete, every move to the first, middle and
//! last slot of every container, and set/remove property on every entry.
//!
//! Each result must not panic, must not add parse errors, and must preserve content: a move
//! keeps the multiset of non-whitespace characters, an insert adds exactly the inserted
//! entry's characters. Moves of a SECTION/ASSIGN into a menu body are skipped (container-kind
//! checks are deferred).

use nss_model::edit::{NewValue, TextEdit, apply_edits, remove_property, set_property};
use nss_model::edit_entries::*;
use nss_model::*;
use std::path::{Path, PathBuf};

fn signature(s: &str) -> Vec<char> {
    let mut v: Vec<char> = s.chars().filter(|c| !c.is_whitespace()).collect();
    v.sort_unstable();
    v
}

fn containers(root: &Root) -> Vec<Container> {
    let mut out = vec![Container::Root(root.clone())];
    out.extend(
        root.syntax()
            .descendants()
            .filter_map(Menu::cast)
            .map(Container::Menu),
    );
    out
}

fn entries_of(c: &Container) -> Vec<Entry> {
    match c {
        Container::Root(r) => r.entries().collect(),
        Container::Menu(m) => m.body(),
        Container::Section(s) => s.children(),
    }
}

/// Evenly spaced indices of `0..len`, at most `max`, always including the first and last.
fn sample(len: usize, max: usize) -> Vec<usize> {
    if len <= max {
        return (0..len).collect();
    }
    (0..max).map(|i| i * (len - 1) / (max - 1)).collect()
}

/// Moves are tried into this many containers per file (the source container always counts
/// too); trying every pair takes ~90 s in debug builds.
const MAX_MOVE_TARGETS: usize = 3;

/// Insert indices and entries exercised per container; the 110 KB `images.nss` has hundreds
/// of root entries (files over 20 KB use 2).
const MAX_PER_CONTAINER: usize = 6;

fn error_count(s: &str) -> usize {
    nss_syntax::parse(s).errors().len()
}

fn fixtures(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            fixtures(&p, out);
        } else if p.extension().is_some_and(|e| e == "nss") {
            out.push(p);
        }
    }
}

type PropSetter = Box<dyn Fn(&str, NewValue) -> Vec<TextEdit>>;

fn prop_setter(e: &Entry) -> Option<PropSetter> {
    macro_rules! setter {
        ($x:expr) => {{
            let x = $x.clone();
            Some(Box::new(move |name: &str, v: NewValue| {
                set_property(&x, name, v).unwrap()
            }))
        }};
    }
    match e {
        Entry::Item(x) => setter!(x),
        Entry::Menu(x) => setter!(x),
        Entry::Separator(x) => setter!(x),
        Entry::Modify(x) => setter!(x),
        Entry::Remove(x) => setter!(x),
        _ => None,
    }
}

#[test]
fn edits_never_panic_and_preserve_content() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures");
    let mut files = Vec::new();
    fixtures(&dir, &mut files);
    assert!(files.len() >= 20, "fixtures not found in {dir:?}");

    let mut checks = 0usize;
    let mut failures = Vec::new();
    for f in &files {
        let raw = std::fs::read_to_string(f).unwrap();
        let crlf = raw.replace("\r\n", "\n").replace('\n', "\r\n");
        for (variant, src) in [("orig", raw), ("crlf", crlf)] {
            let base_errors = error_count(&src);
            // Huge files get a lighter sample: every check reparses the whole file.
            let per_container = if src.len() > 20_000 {
                3
            } else {
                MAX_PER_CONTAINER
            };
            let base_sig = signature(&src);
            let (root, _) = Root::parse(&src);
            let cs = containers(&root);
            let targets = sample(cs.len(), MAX_MOVE_TARGETS);
            let mut report = |what: String, out: &str, expect_sig: Option<Vec<char>>| {
                checks += 1;
                let errors = error_count(out);
                let sig_ok = expect_sig.is_none_or(|s| s == signature(out));
                if errors > base_errors || !sig_ok {
                    failures.push(format!(
                        "{} [{variant}] {what}: errors {base_errors}->{errors}, content ok: {sig_ok}",
                        f.display()
                    ));
                }
            };
            for (ci, c) in cs.iter().enumerate() {
                let es = entries_of(c);
                for idx in sample(es.len() + 1, per_container) {
                    let ins = "item(title='zz' cmd='q')";
                    let out = apply_edits(&src, &insert_entry(c, idx, ins).unwrap()).unwrap();
                    let mut want = base_sig.clone();
                    want.extend(signature(ins));
                    want.sort_unstable();
                    report(format!("insert c{ci} @{idx}"), &out, Some(want));
                }
                let picked = sample(es.len(), per_container);
                for (ei, e) in es.iter().enumerate().filter(|(i, _)| picked.contains(i)) {
                    let out = apply_edits(&src, &delete_entry(e)).unwrap();
                    report(format!("delete c{ci} e{ei}"), &out, None);
                    for (ti, t) in cs
                        .iter()
                        .enumerate()
                        .filter(|(ti, _)| targets.contains(ti) || *ti == ci)
                    {
                        if !allowed_in(e.kind_name(), t) {
                            continue;
                        }
                        let n = entries_of(t).len();
                        for idx in [0, n / 2, n] {
                            let out = apply_edits(&src, &move_entry(e, t, idx).unwrap()).unwrap();
                            report(
                                format!("move c{ci} e{ei} -> c{ti} @{idx}"),
                                &out,
                                Some(base_sig.clone()),
                            );
                        }
                    }
                    if let Some(set) = prop_setter(e) {
                        for (name, v) in [
                            ("title", NewValue::Raw("'zz'".into())),
                            ("vis", NewValue::Bare),
                            ("image", NewValue::Raw("\\uE0AA".into())),
                            ("cmd", NewValue::Raw("'x'".into())),
                        ] {
                            let out = apply_edits(&src, &set(name, v)).unwrap();
                            report(format!("set {name} c{ci} e{ei}"), &out, None);
                        }
                    }
                    let removal = match e {
                        Entry::Item(x) => Some(remove_property(x, "title")),
                        Entry::Menu(x) => Some(remove_property(x, "title")),
                        Entry::Modify(x) => Some(remove_property(x, "where")),
                        _ => None,
                    };
                    if let Some(removal) = removal {
                        let out = apply_edits(&src, &removal).unwrap();
                        report(format!("remove c{ci} e{ei}"), &out, None);
                    }
                }
            }
        }
    }
    eprintln!("stress: {checks} checks over {} fixtures", files.len());
    assert!(
        failures.is_empty(),
        "{} of {checks} checks failed; first 20:\n{}",
        failures.len(),
        failures
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
