use nss_eval::{BackOf, DriveKind, Scenario, Target, builtin_scenarios};
use nss_preview::{FindPattern, SysItem, TypeFilter, in_matches, mode_matches, system_items};

fn scenario(name: &str) -> Scenario {
    builtin_scenarios()
        .into_iter()
        .find(|s| s.name == name)
        .unwrap()
}

fn walk(items: &[SysItem], out: &mut Vec<SysItem>) {
    for i in items {
        out.push(i.clone());
        walk(&i.sub, out);
    }
}

#[test]
fn system_items_ids_exist() {
    for (s, build) in builtin_scenarios()
        .into_iter()
        .flat_map(|s| [(s.clone(), 19045), (s, 22631)])
    {
        let items = system_items(&s.target, build);
        // Windows 11 gives Shell an empty classic taskbar menu.
        let empty_ok = build >= 22000 && s.target == Target::Taskbar;
        assert_eq!(
            items.is_empty(),
            empty_ok,
            "items for {} on {build}",
            s.name
        );
        for i in &items {
            if i.sep {
                continue;
            }
            let id =
                i.id.as_deref()
                    .unwrap_or_else(|| panic!("{}: top-level item without id", s.name));
            assert!(nss_eval::id_info(id).is_some(), "unknown id {id}");
            assert!(!i.title.is_empty());
            assert!(i.glyph.is_some(), "no glyph for {id}");
        }
    }
    let mut all = Vec::new();
    walk(&system_items(&Target::File, 22631), &mut all);
    assert!(
        all.iter()
            .any(|i| i.id.as_deref() == Some("send_to") && !i.sub.is_empty())
    );
    for t in [
        Target::Drive(DriveKind::Fixed),
        Target::Back(BackOf::Dir),
        Target::Back(BackOf::Desktop),
        Target::Taskbar,
        Target::RecycleBin,
    ] {
        assert!(!system_items(&t, 19045).is_empty(), "{t:?}");
    }
}

#[test]
fn type_filter() {
    let f = TypeFilter::parse("file|dir|back.dir|drive");
    assert!(f.matches(&Target::File));
    assert!(f.matches(&Target::Dir));
    assert!(f.matches(&Target::Back(BackOf::Dir)));
    assert!(f.matches(&Target::Drive(DriveKind::Fixed)));
    assert!(!f.matches(&Target::Desktop));
    assert!(!f.matches(&Target::Taskbar));

    let f = TypeFilter::parse("dir.back|drive.back");
    assert!(f.matches(&Target::Back(BackOf::Dir)));
    assert!(!f.matches(&Target::Dir));

    assert!(TypeFilter::parse("*").matches(&Target::Taskbar));
    assert!(!TypeFilter::default().matches(&Target::Taskbar));
    assert!(TypeFilter::default().matches(&Target::File));

    let f = TypeFilter::parse("~file");
    assert!(!f.matches(&Target::File));
    assert!(f.matches(&Target::Dir));
    assert!(!TypeFilter::parse("*|-dir").matches(&Target::Dir));
    assert!(TypeFilter::parse("ROOT").matches(&Target::Drive(DriveKind::Usb)));
    assert!(TypeFilter::parse("directory").matches(&Target::Dir));
}

#[test]
fn mode() {
    let mut multi = scenario("File");
    multi.paths = vec![r"C:\a\x.txt".into(), r"C:\a\y.txt".into()];
    assert!(!mode_matches(None, &multi));
    assert!(mode_matches(Some("multiple"), &multi));
    assert!(mode_matches(Some("multi_unique"), &multi));
    assert!(mode_matches(Some("multi_single"), &multi));
    assert!(!mode_matches(Some("single"), &multi));
    multi.paths[1] = r"C:\a\y.png".into();
    assert!(!mode_matches(Some("multi_unique"), &multi));
    assert!(mode_matches(Some("multi_single"), &multi));

    assert!(mode_matches(None, &scenario("Folder background")));
    assert!(mode_matches(Some("none"), &scenario("Taskbar")));
    assert!(mode_matches(Some("multiple"), &scenario("Taskbar")));
    assert!(!mode_matches(Some("none"), &scenario("File")));
    assert!(mode_matches(Some("MULTIPLE"), &scenario("File")));
}

#[test]
fn find() {
    let m = |p: &str, t: &str| FindPattern::parse(p).matches(t);
    assert!(m("unpin*", "Unpin from taskbar"));
    assert!(!m("unpin*", "Pin to taskbar"));
    assert!(m("pin*", "Pin to Start"));
    assert!(!m("pin*", "Unpin from Start"));
    assert!(m("Open with Code", "Open w&ith Code"));
    assert!(m(".dll|.ocx", "x.ocx"));
    assert!(!m("!copy", "Copy"));
    assert!(m("!copy", "Paste"));
    assert!(m("*taskbar", "Pin to taskbar"));
    assert!(m("pin", "Unpin"));
    assert!(m("\"pin\"", "Pin to Start"));
    assert!(!m("\"pin\"", "Unpin"));
}

#[test]
fn in_pattern() {
    assert!(in_matches("", None));
    assert!(!in_matches("send*", None));
    assert!(in_matches("send*", Some("Send to")));
    assert!(!in_matches("send*", Some("New")));
}

#[test]
fn odd_patterns_never_panic() {
    let titles = [
        "",
        "Copy",
        "Öffnen mit Édit",
        "日本語のタイトル",
        "&",
        "a|b",
        "\"",
    ];
    for p in [
        "", "*", "**", "|", "||", "!", "!|", "\"", "\"\"", "\"abc", "abc\"", "\"|\"", "!\"", "&",
        "ÖFFNEN*", "日本*", "*語*", "İ*", ".", "*|!*",
    ] {
        let f = FindPattern::parse(p);
        for t in titles {
            let _ = f.matches(t);
            let _ = in_matches(p, Some(t));
        }
        let _ = in_matches(p, None);
        let _ = TypeFilter::parse(p);
    }
    assert!(FindPattern::parse("*").matches("anything"));
    assert!(FindPattern::parse("öffnen*").matches("Öffnen mit Édit"));
}

#[test]
fn mode_matches_agrees_with_sel_mode() {
    let mut dirs = scenario("Folder");
    dirs.paths = vec![r"C:\a".into(), r"C:\b".into()];
    assert!(mode_matches(Some("multi_unique"), &dirs));
    assert!(mode_matches(Some("multi_single"), &dirs));
    assert!(!mode_matches(Some("single"), &dirs));
}

#[test]
fn empty_alternatives_match_nothing() {
    let m = |p: &str, t: &str| FindPattern::parse(p).matches(t);
    assert!(!m("copy|", "Paste"));
    assert!(m("copy|", "Copy"));
    assert!(!m("|", "x"));
    assert!(!m("", "x"));
    assert!(!m("!", "x"));
    assert!(!in_matches("", Some("Send to")));
    assert!(in_matches("", None));
}

#[test]
fn mode_matches_agrees_for_every_scenario() {
    for mut sc in builtin_scenarios() {
        for n in [0usize, 1, 2, 3] {
            sc.paths = (0..n).map(|i| format!(r"C:\a\f{i}.txt")).collect();
            let m = sc.sel_mode();
            assert_eq!(
                mode_matches(Some("none"), &sc),
                m == "none",
                "{} {n}",
                sc.name
            );
            assert_eq!(
                mode_matches(Some("single"), &sc),
                m == "none" || m == "single",
                "{} {n}",
                sc.name
            );
            assert_eq!(
                mode_matches(Some("multi_unique"), &sc),
                m == "multi_unique",
                "{} {n}",
                sc.name
            );
            assert_eq!(
                mode_matches(Some("multi_single"), &sc),
                m.starts_with("multi"),
                "{} {n}",
                sc.name
            );
        }
    }
}

#[test]
fn very_long_back_chain_does_not_overflow() {
    let long = "back.".repeat(200_000);
    let f = TypeFilter::parse(&long);
    assert!(!f.matches(&Target::File));
    let _ = TypeFilter::parse(&format!("{}x", "x.back".repeat(100_000)));
}

#[test]
fn quoted_phrase_find_matches() {
    let p = FindPattern::parse("\"task manager\"");
    assert!(p.matches("Task Manager"));
    assert!(p.matches("Open task manager"));
    assert!(p.matches("&Task &Manager"));
    assert!(!p.matches("Task"));
    assert!(!p.matches("manager tasks"));
    assert!(!p.matches("Manager Task"));
}
