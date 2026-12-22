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
    // `!` needs a mark next to it; alone it is part of the text (Shell's FindPattern.h).
    assert!(!m("!\"copy\"", "Copy"));
    assert!(m("!\"copy\"", "Copy as path"));
    assert!(!m("!*copy*", "Copy as path"));
    assert!(!m("copy*!", "Copy as path") && m("copy*!", "Paste"));
    assert!(!m("!copy", "Paste") && m("!copy", "do !copy"));
    assert!(m("*taskbar", "Pin to taskbar"));
    assert!(m("pin", "Unpin"));
    assert!(m("\"pin\"", "&Pin") && !m("\"pin\"", "Pin to Start"));
    assert!(!m("\"pin\"", "Unpin"));
}

#[test]
fn in_pattern() {
    assert!(in_matches("", None) && in_matches("/", None));
    assert!(!in_matches("send to", None));
    // The whole path of the item's menus, never a pattern.
    assert!(in_matches("Send To", Some("send to")));
    assert!(in_matches("/develop/git/", Some("develop/git")));
    assert!(!in_matches("git", Some("develop/git")));
    assert!(!in_matches("develop", Some("develop/git")));
    assert!(!in_matches("send*", Some("send to")));
    assert!(in_matches("*", None) && in_matches("*", Some("new")));
    assert!(!in_matches("", Some("new")));
}

#[test]
fn find_on_paths() {
    let m = |p: &str, f: &str| FindPattern::parse(p).matches_path(f);
    assert!(m(".lnk", r"C:\a\App.LNK") && !m(".lnk", r"C:\lnk\a.txt"));
    assert!(m("\"app\"", r"C:\a\App.lnk"), "the name without extension");
    assert!(m(":\\work\\", r"C:\work\a.txt") && !m("work", r"C:\work\a.txt"));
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
fn quoted_find_is_the_whole_title() {
    let p = FindPattern::parse("\"task manager\"");
    assert!(p.matches("Task Manager"));
    assert!(p.matches("&Task &Manager\tCtrl+Shift+Esc"));
    assert!(!p.matches("Open task manager"));
    assert!(!p.matches("Task"));
    // Trailing dots are not part of the title.
    let p = |t: &str| FindPattern::parse(&format!("\"{t}\"")).matches("Customize this folder...");
    assert!(p("customize this folder") && !p("customize this folder..."));
}
