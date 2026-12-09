use nss_eval::{FakeSystem, Keys, Rgba, Scenario, builtin_scenarios};
use nss_model::project::Project;
use nss_preview::{
    BUILD_BUDGET, MenuNode, MenuTree, NodeKind, PreviewEnv, VisState, build_menu_with_budget,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const COLORS: [Rgba; 3] = [
    Rgba {
        r: 200,
        g: 200,
        b: 200,
        a: 255,
    },
    Rgba {
        r: 100,
        g: 100,
        b: 100,
        a: 255,
    },
    Rgba {
        r: 50,
        g: 50,
        b: 50,
        a: 255,
    },
];

fn scenario(name: &str) -> Scenario {
    builtin_scenarios()
        .into_iter()
        .find(|s| s.name == name)
        .unwrap()
}

fn build_with(project: &Project, sc: &Scenario) -> MenuTree {
    build_with_budget(project, sc, None)
}

/// `None` is no wall-clock budget, so results never depend on how fast the machine is.
fn build_with_budget(project: &Project, sc: &Scenario, budget: Option<Duration>) -> MenuTree {
    let system = FakeSystem::new().with_folder("bin", r"C:\Windows\System32");
    let env = PreviewEnv {
        scenario: sc,
        system: &system,
        theme_dark: false,
        image_colors: COLORS,
    };
    build_menu_with_budget(project, &env, budget)
}

fn tmp_project(shell: &str, extra: &[(&str, &str)]) -> (tempfile::TempDir, Project) {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), shell).unwrap();
    for (name, text) in extra {
        std::fs::write(td.path().join(name), text).unwrap();
    }
    let project = Project::open(td.path()).unwrap();
    (td, project)
}

fn build(shell: &str, sc: &str) -> MenuTree {
    let (_td, project) = tmp_project(shell, &[]);
    build_with(&project, &scenario(sc))
}

fn titles(nodes: &[MenuNode]) -> Vec<&str> {
    nodes.iter().map(|n| n.title.as_str()).collect()
}

/// Top-level nodes written by the user (system items have no source).
fn user_titles(tree: &MenuTree) -> Vec<&str> {
    tree.root
        .iter()
        .filter(|n| n.source.is_some())
        .map(|n| n.title.as_str())
        .collect()
}

fn find<'a>(nodes: &'a [MenuNode], title: &str) -> Option<&'a MenuNode> {
    for n in nodes {
        if n.title == title {
            return Some(n);
        }
        if let Some(f) = find(&n.children, title) {
            return Some(f);
        }
    }
    None
}

fn fixture_user() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user")
}

fn user_project() -> Project {
    Project::open(&fixture_user()).unwrap()
}

#[test]
fn new_items_follow_type_and_where() {
    let t = build(
        "item(title='a' type='file')\nitem(title='b' type='dir')",
        "File",
    );
    assert_eq!(user_titles(&t), ["a"]);
    let h = t.hidden.iter().find(|h| h.title == "b").expect("b hidden");
    assert!(h.reason.contains("type"), "{}", h.reason);

    let t = build("item(title='c' where=sel.count>5)", "File");
    assert!(user_titles(&t).is_empty());
    assert!(t.hidden[0].reason.contains("where: sel.count>5 is false"));
}

#[test]
fn undetermined_where_shows_item_dashed() {
    let t = build("item(title='x' where=nope.fn())\nitem(title='y')", "File");
    let x = t.root.iter().find(|n| n.title == "x").expect("x shown");
    let y = t.root.iter().find(|n| n.title == "y").expect("y shown");
    assert!(!x.undetermined.is_empty());
    assert!(y.undetermined.is_empty());
    assert!(t.hidden.is_empty());
}

#[test]
fn undetermined_vis_shows_item_and_side_effects_never_hide() {
    let t = build(
        "item(title='v' vis=nope.fn())\nitem(title='s' where=msg.beep())",
        "File",
    );
    let v = find(&t.root, "v").unwrap();
    assert!(!v.undetermined.is_empty());
    assert_eq!(v.state, VisState::Normal);
    let s = find(&t.root, "s").expect("side effect does not hide");
    assert!(s.side_effect);
}

#[test]
fn remove_and_modify_rules() {
    let t = build(
        "remove(find='cut')\nmodify(find='copy' title='Kopie' pos=top)",
        "File",
    );
    assert_eq!(t.root[0].title, "Kopie");
    assert!(!t.root[0].modified_by.is_empty());
    assert!(find(&t.root, "Cut").is_none());
    let cut = t
        .hidden
        .iter()
        .find(|h| h.title == "Cut")
        .expect("Cut hidden");
    assert!(
        cut.reason.starts_with("removed by `remove` (shell.nss:1)"),
        "{}",
        cut.reason
    );
}

#[test]
fn modify_vis_variants() {
    let t = build(
        "modify(find='delete' vis=hidden)\nmodify(find='rename' vis=disable)\nmodify(find='properties' vis=label)",
        "File",
    );
    let h = t.hidden.iter().find(|h| h.title == "Delete").unwrap();
    assert!(
        h.reason.starts_with("hidden by modify (shell.nss:1)"),
        "{}",
        h.reason
    );
    assert_eq!(find(&t.root, "Rename").unwrap().state, VisState::Disabled);
    assert_eq!(find(&t.root, "Properties").unwrap().state, VisState::Label);
}

#[test]
fn undetermined_rule_where_does_not_apply_and_flags_node() {
    let t = build("modify(find='cut' where=nope.fn() title='X')", "File");
    let cut = find(&t.root, "Cut").expect("rule not applied");
    assert!(!cut.undetermined.is_empty());
    assert!(cut.modified_by.is_empty());
}

#[test]
fn menu_move_creates_missing_destination() {
    let t = build("modify(find='share' menu='More')", "File");
    let more = t
        .root
        .iter()
        .find(|n| n.title == "More")
        .expect("More created");
    assert_eq!(more.kind, NodeKind::Menu);
    assert_eq!(titles(&more.children), ["Share"]);
    assert_eq!(t.root.last().unwrap().title, "More");
    assert!(find(&t.root[..t.root.len() - 1], "Share").is_none());
}

#[test]
fn menu_move_finds_existing_destination_case_insensitively() {
    let t = build(
        "menu(title='&Tools'){ item(title='t1') }\nmodify(find='\"cut\"' menu='tools' pos=top)",
        "File",
    );
    let tools = t.root.iter().find(|n| n.title == "&Tools").unwrap();
    assert_eq!(titles(&tools.children), ["Cut", "t1"]);
    assert!(
        t.root
            .iter()
            .all(|n| !n.title.eq_ignore_ascii_case("tools") || n.source.is_some())
    );
}

#[test]
fn pos_integer_indexof_and_sep() {
    let t = build(
        "modify(find='delete' pos=1 sep)\nitem(title='after cut' pos=indexof('Cut', 1))\nitem(title='lost' pos=indexof('nothing', 1))",
        "File",
    );
    let names = titles(&t.root);
    let delete = names.iter().position(|n| *n == "Delete").unwrap();
    assert_eq!(
        delete, 2,
        "separator before, then Delete at index 1: {names:?}"
    );
    assert_eq!(t.root[1].kind, NodeKind::Separator);
    assert_eq!(t.root[3].kind, NodeKind::Separator);
    let cut = names.iter().position(|n| *n == "Cut").unwrap();
    assert_eq!(names[cut + 1], "after cut");
    // indexof found nothing: the entry stays at the default position, after the first group
    // of Windows items (Open ... Print, separator).
    let print = names.iter().position(|n| *n == "Print").unwrap();
    assert_eq!(t.root[print + 1].kind, NodeKind::Separator, "{names:?}");
    assert_eq!(names[print + 2], "lost", "{names:?}");
}

#[test]
fn settings_remove_duplicate_and_separator() {
    let t = build(
        "settings{ modify.remove.duplicate=1 modify.remove.separator=1 }\nmodify(find='cut' vis=remove)",
        "File",
    );
    // No double or edge separators remain in step 3's cleanup.
    for pair in t.root.windows(2) {
        assert!(!(pair[0].kind == NodeKind::Separator && pair[1].kind == NodeKind::Separator));
    }
    assert_ne!(t.root.first().unwrap().kind, NodeKind::Separator);
    assert_ne!(t.root.last().unwrap().kind, NodeKind::Separator);
}

#[test]
fn title_keys_checked_flags_and_empty_title() {
    let t = build(
        "item(title='Run\\tCtrl+R' checked=2 default col)\nitem(title='' image=\\uE10A)\nitem(title='')\nitem(title='tipped' tip=['hello', tip.warning, 1.0] keys='F2')",
        "File",
    );
    let run = find(&t.root, "Run").expect("tab splits");
    assert_eq!(run.keys.as_deref(), Some("Ctrl+R"));
    assert_eq!(run.checked, 2);
    assert!(run.default && run.col);
    let tipped = find(&t.root, "tipped").unwrap();
    assert_eq!(tipped.tip.as_deref(), Some("hello"));
    assert_eq!(tipped.keys.as_deref(), Some("F2"));
    assert!(
        t.hidden.iter().any(|h| h.reason == "no title or image"),
        "{:?}",
        t.hidden
    );
    assert!(
        t.root
            .iter()
            .any(|n| n.title.is_empty() && n.image.is_some())
    );
}

#[test]
fn undetermined_title_shows_source_text() {
    let t = build("item(title=nope.fn())", "File");
    let n = t.root.iter().find(|n| n.source.is_some()).unwrap();
    assert_eq!(n.title, "nope.fn()");
    assert!(!n.undetermined.is_empty());
}

#[test]
fn variables_scope() {
    let t = build(
        "$a='g'\nitem(title='@a')\nmenu(title='M'){ $a='l'\n item(title='@a') }\nitem(title='@a again')",
        "File",
    );
    assert_eq!(user_titles(&t), ["g", "M", "g again"]);
    let m = t.root.iter().find(|n| n.title == "M").unwrap();
    assert_eq!(titles(&m.children), ["l"]);
}

#[test]
fn image_declarations_are_stored_unevaluated() {
    let t = build("@my_icon='<svg/>'\nitem(title='x')", "File");
    let (file, node) = t.image_decls.get("my_icon").expect("stored");
    assert!(file.ends_with("shell.nss"));
    assert_eq!(node.text().to_string(), "'<svg/>'");
}

#[test]
fn loc_from_lang_imports_and_sections() {
    let (_td, project) = tmp_project(
        "import lang 'en.nss'\nlang{ greet='hi' }\nitem(title=loc.greet)\nitem(title=loc.bye)",
        &[("en.nss", "bye = \"Goodbye\"\ngreet='old'\n")],
    );
    let t = build_with(&project, &scenario("File"));
    assert_eq!(user_titles(&t), ["hi", "Goodbye"]);
}

#[test]
fn deterministic() {
    let project = user_project();
    let sc = scenario("File");
    assert_eq!(build_with(&project, &sc), build_with(&project, &sc));
}

#[test]
fn user_file_scenario() {
    let project = user_project();
    let t = build_with(&project, &scenario("File"));
    // The whole top level, written from a first run and checked by hand against the fixture.
    // "" is a separator. System items in Windows' order, minus what rules moved; the config's
    // entries go after the first group of them (Open ... Print, separator).
    assert_eq!(
        titles(&t.root),
        [
            "Open",
            "Open with",
            "Edit",
            // The first group's separator (Print moved into More options).
            "",
            // shell.nss: menu "Pin/Unpin". modify.nss pin* rules fill it.
            "Pin/Unpin",
            // shell.nss: menu title.more_options. modify.nss moves send_to, share, ... into it.
            "More options",
            // terminal.nss: sep=sep.top
            "",
            "Terminal",
            // file-manage.nss: type includes file, where sel.count>0.
            "File manage",
            // develop.nss: pos=indexof('Open with VSCodium', 1); VSCodium is not a Windows item,
            // so it stays where it was added.
            "Open with VS Code",
            // develop.nss: menu(title='&Develop' sep=sep.bottom).
            "&Develop",
            "",
            // goto.nss: type='*', sel.count is 1; sep=sep.both merges with the separator above
            // and below. Separators whose neighbours (cast_to_device, share, give_access_to,
            // restore_previous_versions) were hidden or moved away collapse to one (R10).
            "Go To",
            "",
            "Cut",
            "Copy",
            "",
            "Delete",
            "Rename",
            "",
            "Properties",
        ]
    );
    let menu = |title: &str| t.root.iter().find(|n| n.title == title).unwrap();

    // modify.nss: this.id(id.send_to, id.share, ...) pos=1 menu=title.more_options.
    let more = menu("More options");
    for moved in [
        "Send to",
        "Share",
        "Give access to",
        "Print",
        "Create shortcut",
    ] {
        assert!(titles(&more.children).contains(&moved), "{moved} in More");
        assert!(
            !t.root.iter().any(|n| n.title == moved),
            "{moved} left the top"
        );
    }
    // Each rule match goes to index 1, so the last match in Windows' order is first.
    assert_eq!(more.children.first().unwrap().title, "Print");

    // modify.nss: find="pin*" pos="top" menu="Pin/Unpin".
    assert_eq!(
        titles(&menu("Pin/Unpin").children),
        ["Pin to taskbar", "Pin to Start"]
    );
    // terminal.nss gates Windows Terminal on package.exists, which the empty FakeSystem answers
    // false. "Open PowerShell window here" is Shift-only, so it is not there yet ...
    let terminal = titles(&menu("Terminal").children);
    assert!(!terminal.contains(&"Windows Terminal"));
    assert!(!terminal.contains(&"Open PowerShell window here"));
    // ... and with Shift (Windows 10, where the verb is a Shift-only one) modify.nss moves it to
    // Terminal, bottom.
    let mut shifted = scenario("File");
    shifted.keys.shift = true;
    let ts = build_with(&project, &shifted);
    let terminal = ts.root.iter().find(|n| n.title == "Terminal").unwrap();
    assert_eq!(
        titles(&terminal.children).last(),
        Some(&"Open PowerShell window here")
    );
    // modify.nss: where=this.id==id.copy_as_path menu="file manage".
    assert!(titles(&menu("File manage").children).contains(&"Copy as path"));
    // develop.nss: nested menus keep their separators and order.
    assert_eq!(
        titles(&menu("&Develop").children),
        ["editors", "git", "npm", "Uv", "Universal Run File"]
    );

    // modify.nss: vis=vis.remove on these two ids.
    for id in ["restore_previous_versions", "cast_to_device"] {
        let h = t
            .hidden
            .iter()
            .find(|h| h.sys_id.as_deref() == Some(id))
            .unwrap_or_else(|| panic!("{id} hidden"));
        assert!(
            h.reason.starts_with("hidden by modify (modify.nss:"),
            "{}",
            h.reason
        );
        assert!(h.source.file.ends_with("modify.nss"));
    }
    // taskbar.nss and shell.nss entries typed for the taskbar are left out with their reason.
    assert!(
        t.hidden
            .iter()
            .any(|h| h.reason == "type 'taskbar' doesn't match File")
    );
    // Nothing is dashed except where the empty FakeSystem cannot answer (user.name, sys.name, ...).
    fn assert_determined(nodes: &[MenuNode]) {
        for n in nodes {
            assert!(
                n.undetermined.iter().all(|r| r.contains("system query")),
                "{}: {:?}",
                n.title,
                n.undetermined
            );
            assert_determined(&n.children);
        }
    }
    assert_determined(&t.root);
    // images.nss declarations are stored for lazy evaluation.
    assert!(t.image_decls.contains_key("copy_as_path") || t.image_decls.contains_key("copy"));
}

#[test]
fn user_taskbar_scenario() {
    let project = user_project();
    let sc = scenario("Taskbar");
    let t = build_with(&project, &sc);
    // taskbar.nss: the first menu (app.name) has vis=key.shift() or key.lbutton().
    let reason = t
        .hidden
        .iter()
        .find(|h| h.source.file.ends_with("taskbar.nss") && h.reason.starts_with("vis:"))
        .expect("taskbar menu hidden without a key")
        .reason
        .clone();
    assert_eq!(reason, "vis: key.shift() or key.lbutton() is false");
    assert!(find(&t.root, "Shell").is_none());
    // terminal.nss and goto.nss use type='*' and a where that is true on the taskbar.
    let top = titles(&t.root);
    assert!(
        top.contains(&"Terminal") && top.contains(&"Go To"),
        "{top:?}"
    );
    // User items typed for files and folders stay out of the taskbar menu.
    assert!(!top.contains(&"&Develop") && !top.contains(&"File manage"));

    let mut held = sc.clone();
    held.keys = Keys {
        shift: true,
        ..Keys::default()
    };
    let t = build_with(&project, &held);
    // With Shift held the menu shows, at pos=0, with its three items.
    let shell = &t.root[0];
    assert_eq!(shell.title, "Shell");
    assert_eq!(titles(&shell.children), ["config", "manager", "directory"]);
}

#[test]
fn every_builtin_scenario_builds_fast_over_the_user_fixture() {
    let project = user_project();
    let started = Instant::now();
    for sc in builtin_scenarios() {
        let t = build_with(&project, &sc);
        assert!(!t.root.is_empty(), "{} has an empty menu", sc.name);
    }
    assert!(
        started.elapsed().as_secs_f64() < 1.0,
        "took {:?}",
        started.elapsed()
    );
}

#[cfg(windows)]
#[test]
fn explain_matches_files_case_insensitively_beyond_ascii() {
    let td = tempfile::tempdir().unwrap();
    let dir = td.path().join("Ünï");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("shell.nss"), "item(title='a')").unwrap();
    let project = Project::open(&dir).unwrap();
    let t = build_with(&project, &scenario("File"));
    let a = t.root.iter().find(|n| n.title == "a").expect("a shown");
    let mut source = a.source.clone().unwrap();
    let swapped = source.file.to_string_lossy().replace("Ünï", "üNÏ");
    source.file = PathBuf::from(swapped);
    assert!(nss_preview::explain(&t, &source).is_some_and(|e| e.shown));
}

#[test]
fn find_on_new_items_matches_the_selected_paths() {
    let project = user_project();
    let t = build_with(&project, &scenario("File"));
    assert!(find(&t.root, "open file location").is_none());
    let h = t
        .hidden
        .iter()
        .find(|h| h.title == "open file location")
        .expect("hidden by find");
    assert!(h.reason.contains("find"), "{}", h.reason);
    assert!(
        h.evaluated.iter().any(|(k, _)| k == "find"),
        "{:?}",
        h.evaluated
    );

    let lnk = Scenario {
        paths: vec![r"C:\Users\Public\Desktop\App.LNK".into()],
        ..scenario("File")
    };
    let t = build_with(&project, &lnk);
    let n = find(&t.root, "open file location").expect("shown for a .lnk");
    assert!(n.undetermined.is_empty(), "{:?}", n.undetermined);
    assert!(
        n.evaluated
            .iter()
            .any(|(k, v)| k == "find" && v.contains('✓')),
        "{:?}",
        n.evaluated
    );
}

#[test]
fn find_on_new_items_without_selection_or_value() {
    // Any selected path may match.
    let two = Scenario {
        paths: vec![r"C:\a\x.txt".into(), r"C:\a\y.lnk".into()],
        ..scenario("File")
    };
    let (_td, project) = tmp_project("item(title='a' find='.lnk' mode='multiple')", &[]);
    assert_eq!(user_titles(&build_with(&project, &two)), ["a"]);

    // Nothing selected: hidden, with `find` as the reason.
    let t = build("item(title='a' type='taskbar' find='.lnk')", "Taskbar");
    assert!(user_titles(&t).is_empty());
    assert!(
        t.hidden[0].reason.contains("find"),
        "{}",
        t.hidden[0].reason
    );

    // A `find` that can't be evaluated keeps the entry, marked undetermined.
    let t = build("item(title='a' find=nope.fn())", "File");
    let a = t.root.iter().find(|n| n.title == "a").expect("a shown");
    assert!(
        a.undetermined.iter().any(|r| r.starts_with("find")),
        "{:?}",
        a.undetermined
    );
    assert!(
        a.evaluated
            .iter()
            .any(|(k, v)| k == "find" && v.starts_with("can't evaluate")),
        "{:?}",
        a.evaluated
    );
}

#[test]
fn one_build_has_an_overall_time_budget() {
    // Each `where` runs to the per-expression cap; without a shared budget 60 of them take
    // seconds.
    let shell: String = (0..60)
        .map(|i| format!("item(title='i{i}' where=for(n=0, 1, n+=1))\n"))
        .collect();
    let (_td, project) = tmp_project(&shell, &[]);
    let started = Instant::now();
    let t = build_with_budget(&project, &scenario("File"), Some(BUILD_BUDGET));
    let took = started.elapsed();
    assert!(took.as_secs_f64() < 1.0, "took {took:?}");
    // Every item is shown (undetermined never hides), and the late ones ran out of budget.
    assert_eq!(user_titles(&t).len(), 60, "{:?}", t.hidden);
    let last = t.root.iter().find(|n| n.title == "i59").expect("i59 shown");
    assert!(
        last.undetermined
            .iter()
            .any(|r| r.contains("preview time budget")),
        "{:?}",
        last.undetermined
    );
}

fn assert_clean_separators(nodes: &[MenuNode]) {
    for pair in nodes.windows(2) {
        assert!(
            !(pair[0].kind == NodeKind::Separator && pair[1].kind == NodeKind::Separator),
            "doubled separator in {:?}",
            titles(nodes)
        );
    }
    if let Some(first) = nodes.first() {
        assert_ne!(first.kind, NodeKind::Separator, "{:?}", titles(nodes));
    }
    if let Some(last) = nodes.last() {
        assert_ne!(last.kind, NodeKind::Separator, "{:?}", titles(nodes));
    }
    for n in nodes {
        assert_clean_separators(&n.children);
    }
}

#[test]
fn separator_cleanup_runs_on_the_final_tree() {
    // Hiding Cut, Copy and Copy as path leaves two separators side by side, and the menu below
    // gets leading and trailing separators from its own body and from `sep=both` placement.
    let rules = "modify(find='\"cut\"|\"copy\"|\"copy as path\"' vis=remove)\n";
    let body = "menu(title='M' sep=both){ separator\n item(title='k')\n separator }\nitem(title='last' pos=top sep=both)";
    let on = build(
        &format!("settings{{ modify.remove.separator=1 }}\n{rules}{body}"),
        "File",
    );
    assert_clean_separators(&on.root);
    let off = build(&format!("{rules}{body}"), "File");
    // R10: the final tree is cleaned whatever the setting says.
    assert_clean_separators(&off.root);
}

#[test]
fn taskbar_settings_menu_shows_with_dynamic_count() {
    let t = build_with(&user_project(), &scenario("Taskbar"));
    // taskbar.nss: where=@(this.count == 0) counts the Windows items, none on Windows 11. expanded=true
    // stays a flag on a top-level node; layout splices it inline.
    let m = t
        .root
        .iter()
        .find(|n| {
            n.kind == NodeKind::Menu
                && n.expanded
                && matches!(&n.image, Some(nss_eval::Value::Icon(i)) if i.name == "settings")
        })
        .expect("taskbar settings menu shown");
    assert!(titles(&m.children).contains(&"Apps"));
    assert!(m.source.is_some());
}

#[test]
fn side_effect_only_title_keeps_the_item() {
    let t = build("item(title=msg.beep())", "File");
    let n = t.root.iter().find(|n| n.source.is_some()).expect("shown");
    assert_eq!(n.title, "msg.beep()");
    assert!(n.side_effect);
    assert!(t.hidden.is_empty(), "{:?}", t.hidden);
}

#[test]
fn children_inherit_their_menus_mode() {
    let (_td, project) = tmp_project(
        "menu(title='M' mode='multiple'){ item(title='c')\n item(title='s' mode='single') }\nitem(title='top')",
        &[],
    );
    let mut sc = scenario("File");
    sc.paths = vec![r"C:\a\x.txt".into(), r"C:\a\y.md".into()];
    let t = build_with(&project, &sc);
    let m = find(&t.root, "M").expect("menu shown on multi-select");
    // `c` has no mode, so it follows the menu; `s` asks for single and is left out.
    assert_eq!(titles(&m.children), ["c"]);
    assert!(
        find(&t.root, "top").is_none(),
        "top level default is single"
    );
}

#[test]
fn nested_rules_follow_their_menu() {
    let shell = "menu(type='taskbar'){ remove(find='\"cut\"') }";
    let t = build(shell, "File");
    assert!(find(&t.root, "Cut").is_some(), "rule skipped on File");
    assert!(
        t.notes.iter().any(|n| n.contains("shell.nss:1")),
        "{:?}",
        t.notes
    );
    let t = build(
        "menu(type='taskbar'){ remove(find='\"manager\"') }",
        "Taskbar",
    );
    assert!(
        find(&t.root, "Task Manager").is_none(),
        "rule applies on Taskbar"
    );
    // A false `where` on the menu skips its rules too.
    let t = build("menu(where=sel.count>5){ remove(find='\"cut\"') }", "File");
    assert!(find(&t.root, "Cut").is_some());
    // A nested rule uses its menu's type: this one never matches a file.
    let t = build("menu(type='dir'){ remove(find='\"cut\"') }", "File");
    assert!(find(&t.root, "Cut").is_some());
    let t = build("menu(type='file'){ remove(find='\"cut\"') }", "File");
    assert!(find(&t.root, "Cut").is_none());
}

#[test]
fn final_tree_collapses_separators_and_drops_empty_menus() {
    let t = build(
        "modify(find='\"cut\"|\"copy\"|\"copy as path\"' vis=remove)\nmenu(title='E'){}\nmenu(title='H'){ item(title='x' where=sel.count>5) }\nmenu(title='M'){ separator\n item(title='k')\n separator\n separator\n item(title='j')\n separator }",
        "File",
    );
    assert_clean_separators(&t.root);
    assert!(find(&t.root, "E").is_none() && find(&t.root, "H").is_none());
    assert_eq!(
        t.hidden.iter().filter(|h| h.reason == "empty menu").count(),
        2
    );
    assert_eq!(
        titles(&find(&t.root, "M").unwrap().children),
        ["k", "", "j"]
    );
}

#[test]
fn undecidable_rules_and_non_literal_types_leave_notes() {
    let t = build("modify(find=nope.fn() title='x')", "File");
    assert!(
        t.notes
            .iter()
            .any(|n| n.contains("shell.nss:1") && n.contains("find")),
        "{:?}",
        t.notes
    );
    let t = build("modify(title='x' pos=top)", "File");
    assert!(
        t.notes.iter().any(|n| n.contains("shell.nss:1")),
        "{:?}",
        t.notes
    );
    let t = build(
        "item(title='a' type=nope.fn())\nremove(find='cut' type=nope.fn())",
        "File",
    );
    assert!(
        t.notes.iter().filter(|n| n.contains("type")).count() >= 2,
        "{:?}",
        t.notes
    );
}

#[test]
fn menu_tree_eq_sees_global_decls() {
    // The same folder both times, so only the variable differs.
    let (td, project) = tmp_project("$x = 1\nitem(title='a')", &[]);
    let a = build_with(&project, &scenario("File"));
    let same = build_with(&project, &scenario("File"));
    std::fs::write(td.path().join("shell.nss"), "$x = 2\nitem(title='a')").unwrap();
    let b = build_with(&Project::open(td.path()).unwrap(), &scenario("File"));
    assert_eq!(a, same);
    assert_ne!(a, b);
}

#[test]
fn global_vars_see_loc() {
    let (_td, project) = tmp_project(
        "lang{ foo='red' }\n$x = loc.foo\n@pic = $x\nitem(title='a')",
        &[],
    );
    let sc = scenario("File");
    let system = FakeSystem::new();
    let env = PreviewEnv {
        scenario: &sc,
        system: &system,
        theme_dark: false,
        image_colors: COLORS,
    };
    let t = build_menu_with_budget(&project, &env, None);
    let v = t.image_decl("pic", &env).expect("evaluates");
    assert_eq!(v.to_text(), "red");
}

#[test]
fn this_count_and_duplicates_after_new_entries() {
    let t = build(
        "settings{ modify.remove.duplicate=1 }\n\
         item(title='first' where=this.count==12)\n\
         item(title='Dup' cmd='a.exe')\nitem(title='Dup' cmd='b.exe')\n\
         menu(title='M'){ item(title='a') item(title='b' where=this.count==1) \
         item(title='c' where=this.count==0) }",
        "Desktop",
    );
    let names = titles(&t.root);
    // Top level: this.count is the Windows desktop items (12 rows on Windows 11), not the
    // config's earlier entries.
    assert!(names.contains(&"first"), "{names:?}");
    // remove.duplicate also covers added entries: the first 'Dup' stays.
    assert_eq!(
        names.iter().filter(|n| **n == "Dup").count(),
        1,
        "{names:?}"
    );
    assert!(
        t.hidden
            .iter()
            .any(|h| h.title == "Dup" && h.reason == "removed by settings.modify.remove.duplicate")
    );
    // Inside a new menu: the entries already added to it.
    let m = t.root.iter().find(|n| n.title == "M").unwrap();
    assert_eq!(titles(&m.children), ["a", "b"]);
}
