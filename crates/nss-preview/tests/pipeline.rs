use nss_eval::{DriveKind, FakeSystem, Keys, Rgba, Scenario, Target, builtin_scenarios};
use nss_model::project::Project;
use nss_preview::{
    BUILD_BUDGET, MenuNode, MenuTree, NodeKind, PreviewEnv, SourceRef, VisState,
    build_menu_with_budget, explain,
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
    assert_eq!(h.reason, "it only shows on folders");

    let t = build("item(title='c' where=sel.count>5)", "File");
    assert!(user_titles(&t).is_empty());
    assert!(
        t.hidden[0]
            .reason
            .contains("Only when: sel.count>5 is false")
    );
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
    assert!(v.undetermined[0].starts_with("Visibility: "));
    assert_eq!(v.state, VisState::Normal);
    let s = find(&t.root, "s").expect("side effect does not hide");
    assert!(s.side_effect);
}

#[test]
fn what_cant_be_told_is_said_in_the_words_of_the_form() {
    let t = build(
        "item(title='w' where=nope.fn())\nmodify(where=nope.fn() title='x')\nmodify(title='x')\n",
        "File",
    );
    let w = find(&t.root, "w").unwrap();
    assert!(w.undetermined[0].starts_with("Only when: "));
    let cut = t.root.iter().find(|n| n.source.is_none()).unwrap();
    assert!(cut.undetermined[0].starts_with("Only when: "));
    let skipped = t.notes.iter().find(|n| n.contains("was skipped"));
    let why = "it has neither Find nor Only when";
    assert!(skipped.unwrap().ends_with(why), "{:?}", t.notes);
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
        cut.reason.starts_with("removed by a rule (shell.nss:1)"),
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
        h.reason.starts_with("hidden by a rule (shell.nss:1)"),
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
fn an_entry_moved_to_a_missing_menu_is_not_shown() {
    let t = build(
        "modify(find='share' menu='More')\nitem(title='mine' menu='More')",
        "File",
    );
    assert!(find(&t.root, "More").is_none());
    for title in ["Share", "mine"] {
        assert!(find(&t.root, title).is_none(), "{title}");
        let h = t.hidden.iter().find(|h| h.title == title).unwrap();
        assert!(h.reason.contains("'more'") || h.reason.contains("'More'"));
        assert_eq!(h.system, title == "Share");
        assert!(t.notes.iter().any(|n| n.contains(title)), "{:?}", t.notes);
    }
}

#[test]
fn menu_takes_the_full_path_from_the_root() {
    let menus = "menu(title='&Develop'){ menu(title='git'){ item(title='g') } }\n";
    let shown = |rule: &str| {
        let t = build(&format!("{menus}{rule}"), "File");
        let git = find(&t.root, "git").unwrap();
        titles(&git.children)
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        shown("modify(find='share' menu='develop/git')"),
        ["g", "Share"]
    );
    assert_eq!(
        shown("item(title='x' menu='Develop/Git' pos=0)"),
        ["x", "g"]
    );
    // The last title alone is a top-level menu, and there is none.
    assert_eq!(shown("modify(find='share' menu='git')"), ["g"]);
    assert_eq!(shown("item(title='x' menu='git')"), ["g"]);
}

#[test]
fn a_slash_in_a_title() {
    let menu = "menu(title='Pin/Unpin'){ item(title='a') }\n";
    let t = build(
        &format!(
            "{menu}modify(find='share' menu='pin/unpin')\nitem(title='x' menu='Pin//Unpin')\nitem(title='y' menu='Pin/Unpin')"
        ),
        "File",
    );
    // A rule compares the joined path; an entry's menu= is split first, so it doubles the slash.
    assert_eq!(
        titles(&find(&t.root, "Pin/Unpin").unwrap().children),
        ["a", "x", "Share"]
    );
}

#[test]
fn rules_reach_below_the_top_level_with_in_and_find() {
    let view = |rule: &str| {
        let t = build(rule, "Folder background");
        let shown = find(&t.root, "Large icons").is_some();
        (shown, t)
    };
    assert!(
        view("remove(find='large icons')").0,
        "no in: top level only"
    );
    assert!(!view("remove(find='large icons' in='view')").0);
    assert!(!view("remove(find='large icons' in='*')").0);
    // Out of its submenu: a `find` is needed, and `/` is the top level.
    let (_, t) = view("modify(where=this.name=='Large icons' in='view' menu='/')");
    assert!(!titles(&t.root).contains(&"Large icons"));
    let (_, t) = view("modify(find='large icons' in='view' menu='/' pos=1)");
    assert_eq!(titles(&t.root)[..3], ["View", "Large icons", "Sort by"]);
    // Between Windows' own submenus.
    let (_, t) = view("modify(find='large icons' in='view' menu='sort by' pos=0)");
    assert_eq!(
        find(&t.root, "Sort by").unwrap().children[0].title,
        "Large icons"
    );
}

#[test]
fn a_moved_item_is_out_of_reach_of_later_rules() {
    let t = build(
        "menu(title='M'){}\nmenu(title='N'){}\n\
         modify(find='\"cut\"' menu='M')\nmodify(find='\"cut\"' menu='N' title='late')",
        "File",
    );
    assert_eq!(titles(&find(&t.root, "M").unwrap().children), ["Cut"]);
    assert!(find(&t.root, "N").is_none());
}

#[test]
fn the_last_rule_decides_pos_and_sep() {
    let t = build(
        "modify(find='\"cut\"' pos=top sep=both)\nmodify(find='\"cut\"' title='Snip')",
        "File",
    );
    let names = titles(&t.root);
    let at = names.iter().position(|n| *n == "Snip").unwrap();
    assert!(at > 0, "{names:?}");
    assert!(!t.root[at + 1].generated);
}

#[test]
fn numbered_positions_come_after_the_groups_and_before_separators() {
    // Shell: tops, autos, bottoms, middles; then the numbers, one at a time.
    let t = build(
        "menu(title='M'){\nitem(title='two' pos=2)\nitem(title='a' sep=both)\nitem(title='b')\n\
         item(title='zero' pos=0)\nitem(title='end' pos=bottom)\nitem(title='top' pos=top)\n\
         item(title='far' pos=99)\n}",
        "File",
    );
    assert_eq!(
        titles(&find(&t.root, "M").unwrap().children),
        ["zero", "top", "", "a", "", "two", "b", "end", "far"]
    );
}

#[test]
fn an_expanded_menus_entries_count_one_by_one() {
    let t = build(
        "menu(title='M'){\nmenu(title='E' expanded){ item(title='e1') item(title='e2') item(title='up' pos=0) }\n\
         item(title='m')\nitem(title='two' pos=2)\n}",
        "File",
    );
    let m = find(&t.root, "M").unwrap();
    assert_eq!(titles(&m.children), ["up", "E", "m"]);
    assert_eq!(titles(&m.children[1].children), ["e1", "two", "e2"]);
}

#[test]
fn indexof_offsets_never_overflow() {
    for n in [i64::MAX, i64::MIN] {
        let t = build(&format!("item(title='x' pos='indexof:{n}:Copy')"), "File");
        let at = titles(&t.root).iter().position(|n| *n == "x").unwrap();
        assert_eq!(at, if n > 0 { t.root.len() - 1 } else { 0 });
    }
}

#[test]
fn indexof_patterns_and_fallback() {
    let at = |pos: &str| {
        let t = build(&format!("item(title='x' pos={pos})"), "File");
        let names = titles(&t.root);
        let i = names.iter().position(|n| *n == "x").unwrap();
        (i, names.len() - 1, names.get(i + 1).map(|n| n.to_string()))
    };
    // The first alternative that matches anything, not the first row.
    assert_eq!(
        at("indexof('nope|\"cut\"|\"open\"')").2.as_deref(),
        Some("Cut")
    );
    assert_eq!(at("indexof('nope', 1, 'top')").0, 0);
    assert_eq!(at("indexof('nope', 1, pos.top)").0, 0);
    let (i, last, _) = at("indexof('nope', 1, 'middle')");
    assert!(i > 1 && i < last - 1, "{i} of {last}");
    // Shell only knows those two: a number is the end too.
    for pos in [
        "indexof('nope', 1, 2)",
        "indexof('nope', 1, 'bottom')",
        "indexof('nope')",
    ] {
        let (i, last, _) = at(pos);
        assert_eq!(i, last, "{pos}");
    }
}

#[test]
fn rules_without_mode_run_for_any_selection() {
    let mut sc = scenario("File");
    sc.paths = vec![r"C:\a\x.txt".into(), r"C:\a\y.md".into()];
    let removed = |rule: &str| {
        let (_td, project) = tmp_project(rule, &[]);
        find(&build_with(&project, &sc).root, "Cut").is_none()
    };
    assert!(removed("remove(find='cut')"));
    assert!(!removed("remove(find='cut' mode='single')"));
}

#[test]
fn a_backslash_t_in_a_path_is_text() {
    let mut sc = scenario("File");
    sc.paths = vec![r"C:\temp\a.txt".into()];
    let (_td, project) = tmp_project(
        "item(title=sel.path)\nitem(title='C:\\tools')\nitem(title=\"Run\\tCtrl+R\")",
        &[],
    );
    let t = build_with(&project, &sc);
    assert_eq!(user_titles(&t), [r"C:\temp\a.txt", r"C:\tools", "Run"]);
}

#[test]
fn what_removed_an_entry_is_told_from_the_entry() {
    let t = build(
        "settings.modify.remove.duplicate=1\nitem(title='Dup')\nitem(title='Dup')\n\
         remove(find='bluetooth device' in='send to')",
        "File",
    );
    let dup = t.hidden.iter().find(|h| h.title == "Dup").unwrap();
    assert!(!dup.system);
    assert_eq!(u32::from(dup.source.range.start()), 53, "the second item");
    let e = nss_preview::explain(&t, &dup.source).unwrap();
    assert!(!e.shown && e.reasons[0].contains("remove.duplicate"));
    // This Windows item has no id; the rule that removed it still is not explained by it.
    let bt = t
        .hidden
        .iter()
        .find(|h| h.title == "Bluetooth device")
        .unwrap();
    assert!(bt.system && bt.sys_id.is_none());
    assert_eq!(nss_preview::explain(&t, &bt.source), None);
}

#[test]
fn settings_switches() {
    let text = "remove(find='\"cut\"')\nmodify(find='\"copy\"' title='Kopie' pos=top menu='M' vis=disable sep)\n\
                menu(title='M'){ item(title='new') }";
    let with = |setting: &str| build(&format!("settings.{setting}\n{text}"), "File");
    let t = with("new.enabled=false");
    assert!(find(&t.root, "new").is_none() && find(&t.root, "Cut").is_none());
    assert!(
        t.hidden
            .iter()
            .any(|h| h.title == "M" && h.reason.contains("settings.new"))
    );
    let t = with("modify.enabled=false");
    assert!(find(&t.root, "Cut").is_some() && find(&t.root, "Copy").is_some());
    assert!(t.rules.iter().all(|r| r.skipped.is_some()));
    let t = with("modify.title=false");
    assert!(find(&t.root, "Kopie").is_none());
    let t = with("modify.visibility=false");
    assert_eq!(find(&t.root, "Kopie").unwrap().state, VisState::Normal);
    let t = with("modify.parent=false");
    assert_eq!(t.root[0].title, "Kopie", "stays, at its pos");
    let m = |t: &MenuTree| titles(&find(&t.root, "M").unwrap().children).join(",");
    assert_eq!(m(&with("tip.enabled=true")), "Kopie,,new");
    assert_eq!(m(&with("modify.position=false")), "new,,Kopie");
    assert_eq!(m(&with("modify.separator=false")), "Kopie,new");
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
    // indexof found nothing: the entry goes to the end.
    assert_eq!(names.last(), Some(&"lost"), "{names:?}");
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
        "item(title=\"Run\\tCtrl+R\" checked=2 default col)\nitem(title='' image=\\uE10A)\nitem(title='')\nitem(title='tipped' tip=['hello', tip.warning, 1.0] keys='F2')",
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
            // develop.nss: pos=indexof('Open with VSCodium', 1); VSCodium is not a Windows item
            // the preview knows, so it goes to the end.
            "Open with VS Code",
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
    // Each match in Windows' order is inserted at 1: the first stays first, the rest reverse.
    assert_eq!(
        titles(&more.children),
        [
            "Print",
            "Rotate right",
            "Rotate left",
            "Set as desktop background",
            "Create shortcut",
            "Send to",
            "Give access to",
            "Share"
        ]
    );

    // modify.nss: find="pin*" pos="top" menu="Pin/Unpin".
    assert_eq!(
        titles(&menu("Pin/Unpin").children),
        ["Pin to Start", "Pin to taskbar"]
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
            h.reason.starts_with("hidden by a rule (modify.nss:"),
            "{}",
            h.reason
        );
        assert!(h.source.file.ends_with("modify.nss"));
    }
    // taskbar.nss and shell.nss entries typed for the taskbar are left out with their reason.
    assert!(
        t.hidden
            .iter()
            .any(|h| h.reason == "it only shows on the taskbar")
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
        .find(|h| h.source.file.ends_with("taskbar.nss") && h.reason.starts_with("Visibility:"))
        .expect("taskbar menu hidden without a key")
        .reason
        .clone();
    assert_eq!(reason, "Visibility: key.shift() or key.lbutton() is false");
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
    // Every selected path must match.
    let two = Scenario {
        paths: vec![r"C:\a\x.txt".into(), r"C:\a\y.lnk".into()],
        ..scenario("File")
    };
    let (_td, project) = tmp_project("item(title='a' find='.lnk' mode='multiple')", &[]);
    assert!(user_titles(&build_with(&project, &two)).is_empty());
    let links = Scenario {
        paths: vec![r"C:\a\x.lnk".into(), r"C:\a\y.lnk".into()],
        ..scenario("File")
    };
    assert_eq!(user_titles(&build_with(&project, &links)), ["a"]);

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
        a.undetermined.iter().any(|r| r.starts_with("Find: ")),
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

/// Why an entry with these properties doesn't show, in words.
#[test]
fn type_and_mode_say_in_words_why_not() {
    let build_with = |text: &str, sc: &Scenario| build_with(&tmp_project(text, &[]).1, sc);
    let two = |a: &str, b: &str| vec![a.to_string(), b.to_string()];
    let file = scenario("File");
    let same = Scenario {
        paths: two(r"C:\a.txt", r"C:\b.txt"),
        ..file.clone()
    };
    let mixed = Scenario {
        paths: two(r"C:\a.txt", r"C:\b.png"),
        ..file.clone()
    };
    let on = |target| Scenario {
        target,
        ..file.clone()
    };
    let nothing = Scenario {
        paths: Vec::new(),
        ..file.clone()
    };
    let folder = on(Target::Dir);
    let usb = on(Target::Drive(DriveKind::Usb));
    let taskbar = scenario("Taskbar");
    let bin = on(Target::RecycleBin);
    let start = on(Target::Start);
    for (props, sc, why) in [
        ("type='taskbar'", &file, "it only shows on the taskbar"),
        (
            "type='file|dir'",
            &taskbar,
            "it only shows on files and folders",
        ),
        ("type='drive'", &file, "it only shows on drives"),
        ("type='usb'", &file, "it only shows on USB drives"),
        ("type='fixed'", &usb, "it only shows on fixed drives"),
        ("", &taskbar, "it doesn't show on the taskbar"),
        ("type='~file'", &file, "it doesn't show on files"),
        ("type='~drive'", &usb, "it doesn't show on drives"),
        ("type='~usb'", &usb, "it doesn't show on USB drives"),
        (
            "type='~recyclebin'",
            &bin,
            "it doesn't show on the recycle bin",
        ),
        ("type='~start'", &start, "it doesn't show on Start"),
        ("type='nonsense'", &file, "it doesn't show anywhere"),
        ("", &same, "it isn't shown when more than one is selected"),
        (
            "mode='single'",
            &mixed,
            "it isn't shown when more than one is selected",
        ),
        (
            "mode='none'",
            &same,
            "it only shows when nothing is selected",
        ),
        (
            "mode='none'",
            &file,
            "it only shows when nothing is selected",
        ),
        (
            "mode='multi_single'",
            &file,
            "it only shows when several are selected",
        ),
        (
            "mode='multi_unique'",
            &file,
            "it only shows when several files of one type, or several folders, are selected",
        ),
        (
            "mode='multi_unique'",
            &mixed,
            "it only shows when several files of one type, or several folders, are selected",
        ),
        (
            "mode='multiple'",
            &nothing,
            "it only shows when something is selected",
        ),
        (
            "mode='none|multi_single'",
            &file,
            "it isn't shown when only one is selected",
        ),
        (
            "mode='single|multi_unique'",
            &mixed,
            "it isn't shown when several of different types are selected",
        ),
        // An expression, of which the value counts.
        (
            "mode=if(true, 'none', 'single')",
            &folder,
            "it only shows when nothing is selected",
        ),
    ] {
        let t = build_with(&format!("item(title='x' {props})"), sc);
        let h = t.hidden.iter().find(|h| h.title == "x");
        assert_eq!(
            h.map(|h| h.reason.as_str()),
            Some(why),
            "{props}, {}",
            sc.name
        );
    }
    // Drives are never of one type.
    let drives = Scenario {
        paths: two(r"D:\", r"E:\"),
        ..on(Target::Drive(DriveKind::Fixed))
    };
    for (mode, why) in [
        (
            "multi_unique",
            "it only shows when several files of one type, or several folders, are selected",
        ),
        (
            "single|multi_unique",
            "it isn't shown when more than one is selected",
        ),
    ] {
        let t = build_with(&format!("item(title='x' mode='{mode}')"), &drives);
        assert_eq!(t.hidden[0].reason, why, "{mode}");
    }
    // A submenu around it is named.
    for (text, why) in [
        (
            "menu(title='M' type='taskbar') { item(title='x') }",
            "the submenu 'M' only shows on the taskbar",
        ),
        (
            "menu(title='M' where=false) { item(title='x') }",
            "the submenu 'M' is left out by Only when",
        ),
        (
            "menu(title='M' vis=key.shift()) { item(title='x') }",
            "the submenu 'M' is left out by Visibility",
        ),
        (
            "menu(title='M' menu='Nowhere') { item(title='x') }",
            "the submenu 'M' isn't shown: its Parent menu names 'Nowhere', which isn't in this menu",
        ),
    ] {
        let t = build_with(text, &file);
        let at = text.find("item").unwrap() as u32;
        let source = SourceRef {
            file: t.hidden[0].source.file.clone(),
            range: rowan::TextRange::empty(at.into()),
        };
        assert_eq!(explain(&t, &source).unwrap().reasons, [why]);
    }
    // A rule does something, instead of showing.
    for (props, sc, why) in [
        ("type='dir'", &file, "it only applies on folders"),
        ("type='~file'", &file, "it doesn't apply on files"),
        (
            "mode='single'",
            &same,
            "it isn't applied when more than one is selected",
        ),
        (
            "mode='multi_single'",
            &file,
            "it only applies when several are selected",
        ),
    ] {
        let t = build_with(&format!("remove({props} find='cut')"), sc);
        assert_eq!(t.rules[0].skipped.as_deref(), Some(why), "{props}");
        let t = build_with(
            &format!("menu(title='M' {props}) {{ remove(find='cut') }}"),
            sc,
        );
        let why = why
            .replace("it ", "the submenu 'M' ")
            .replace("applies", "shows");
        let why = why.replace("applied", "shown").replace("apply", "show");
        assert_eq!(t.rules[0].skipped.as_deref(), Some(why.as_str()), "{props}");
    }
}

/// Why a rule changes nothing, in short and as a sentence.
#[test]
fn an_idle_rule_says_why() {
    let build_with = |text: &str| build_with(&tmp_project(text, &[]).1, &scenario("File"));
    for (rule, says) in [
        ("remove(find='cut')", None),
        (
            "remove(find='nothing like it')",
            Some((
                "Changes nothing here",
                "No entry of this menu has such a name",
            )),
        ),
        (
            "remove(find='\"cut\"' where=false)",
            Some((
                "Left out by Only when",
                "It finds 1, but Only when isn't met for any",
            )),
        ),
        (
            "remove(where=this.title=='nothing')",
            Some((
                "Changes nothing here",
                "Only when isn't met for any entry of Windows in the right-click menu",
            )),
        ),
        (
            "remove(type='dir' find='cut')",
            Some(("Only applies on folders", "")),
        ),
        (
            "remove(vis=remove)",
            Some(("Has neither Find nor Only when", "")),
        ),
        (
            "menu(title='M' where=false) { remove(find='cut') }",
            Some((
                "Changes nothing here",
                "The submenu 'M' is left out by Only when",
            )),
        ),
    ] {
        let t = build_with(rule);
        let idle = t.rules[0].idle.as_ref();
        let idle = idle.map(|i| (i.short.as_str(), i.why.as_deref().unwrap_or_default()));
        assert_eq!(idle, says, "{rule}");
    }
}

/// Why the last rule of `text` changes nothing, on a file.
fn why_idle(text: &str) -> (String, String) {
    let t = build(text, "File");
    let rule = t.rules.last().unwrap();
    assert!(rule.applied.is_empty(), "{:?}", rule.applied);
    let idle = rule.idle.clone().unwrap();
    (idle.short, idle.why.unwrap_or_default())
}

fn check_idle(text: &str, why: &str) {
    let (short, said) = why_idle(text);
    assert_eq!((&*short, &*said), ("Changes nothing here", why), "{text}");
}

#[test]
fn an_idle_rule_names_the_menu_its_entry_is_in() {
    check_idle(
        "remove(find='print' in='Nope')",
        "Windows has 'Print' in the right-click menu, not in 'Nope'",
    );
    check_idle(
        "remove(find='bluetooth device' in='Nope')",
        "Windows has 'Bluetooth device' in the submenu 'Send to', not in 'Nope'",
    );
    check_idle(
        "remove(find='bluetooth device')",
        "Windows has 'Bluetooth device' in the submenu 'Send to'; a rule without In only finds \
         entries of the right-click menu",
    );
}

#[test]
fn an_idle_rule_says_that_its_menu_has_no_entries() {
    check_idle(
        "remove(where=true in='Nope')",
        "Windows has no entries in 'Nope'",
    );
}

#[test]
fn an_idle_rule_names_the_rule_that_was_first() {
    let menu = "menu(title='Mine') { item(title='x') }\n";
    check_idle(
        &format!("{menu}modify(find='share' menu='Mine')\nremove(find='share')"),
        "An earlier rule (shell.nss:2) moved 'Share' to 'Mine'",
    );
    // Nor where it is now.
    check_idle(
        &format!("{menu}modify(find='share' menu='Mine')\nremove(find='share' in='Mine')"),
        "An earlier rule (shell.nss:2) moved 'Share' to 'Mine'",
    );
    check_idle(
        "remove(find='share')\nmodify(find='share' title='x')",
        "An earlier rule (shell.nss:1) hides 'Share'",
    );
    check_idle(
        "modify(find='share' vis=hidden)\nmodify(where=this.id==id.share title='x')",
        "An earlier rule (shell.nss:1) hides 'Share'",
    );
    check_idle(
        "remove(find='bluetooth device' in='send to')\n\
         modify(find='bluetooth device' in='send to' title='x')",
        "An earlier rule (shell.nss:1) hides 'Bluetooth device'",
    );
}

/// A `where` that can't be told changes nothing about that.
#[test]
fn what_is_gone_is_gone_for_an_unknown_where_too() {
    check_idle(
        "remove(find='share')\nmodify(find='share' where=nothing.known() tip='t')",
        "An earlier rule (shell.nss:1) hides 'Share'",
    );
}

/// Where the entry is, what the `where` says and where the rule looks, in every combination.
#[test]
fn the_reason_fits_where_the_entry_is() {
    const CHANGES: &str = "changes it";
    const LEFT_OUT: &str = "It finds 1, but Only when isn't met for any";
    const ELSEWHERE: &str = "Windows has 'Share' in the right-click menu, not in 'Elsewhere'";
    let moved = "An earlier rule (shell.nss:3) moved 'Share' to 'Mine'";
    let moved_unmet =
        "Only when isn't met for 'Share', which an earlier rule (shell.nss:3) moved to 'Mine'";
    let hidden = "An earlier rule (shell.nss:3) hides 'Share'";
    let hidden_unmet = "Only when isn't met for 'Share', which an earlier rule (shell.nss:3) hides";
    let nowhere = "An earlier rule (shell.nss:3) moved 'Share' to 'Nope', which isn't in this menu";
    let nowhere_unmet = "Only when isn't met for 'Share', which an earlier rule (shell.nss:3) \
                         moved to 'Nope', which isn't in this menu";
    let renamed = "Another rule renames 'Share' to 'Pass on'; rules find it as 'Share'";
    let own = "'My tool' is an entry of your own; rules only change Windows' entries";
    let deep = "Windows has 'Bluetooth device' in the submenu 'Send to'; a rule without In only \
                finds entries of the right-click menu";
    let deep_elsewhere =
        "Windows has 'Bluetooth device' in the submenu 'Send to', not in 'Elsewhere'";
    let rename = "modify(find='\"share\"' title='Pass on')";
    // The earlier rule, what the later one finds and the menu that is in; then the sentence
    // without `in`, also when its `where` isn't met, with the `in` that matches, the same, and
    // with one that doesn't.
    #[rustfmt::skip]
    let table = [
        ("", "\"share\"", "/", [CHANGES, LEFT_OUT, CHANGES, LEFT_OUT, ELSEWHERE]),
        ("modify(find='\"share\"' menu='Mine')", "\"share\"", "/",
            [moved, moved_unmet, moved, moved_unmet, ELSEWHERE]),
        ("modify(find='\"share\"' menu='Mine')", "\"share\"", "mine",
            [moved, moved_unmet, moved, moved_unmet, ELSEWHERE]),
        ("remove(find='\"share\"')", "\"share\"", "/",
            [hidden, hidden_unmet, hidden, hidden_unmet, ELSEWHERE]),
        ("modify(find='\"share\"' menu='Nope')", "\"share\"", "/",
            [nowhere, nowhere_unmet, nowhere, nowhere_unmet, ELSEWHERE]),
        (rename, "\"share\"", "/", [CHANGES, LEFT_OUT, CHANGES, LEFT_OUT, ELSEWHERE]),
        (rename, "pass on", "/", [renamed; 5]),
        ("", "bluetooth device", "send to",
            [deep, deep, CHANGES, LEFT_OUT, deep_elsewhere]),
        ("", "my tool", "/", [own; 5]),
    ];
    for (earlier, find, home, says) in table {
        for (i, says) in [says[0], says[1], says[2], says[3], says[4], says[4]]
            .into_iter()
            .enumerate()
        {
            let place = ["".into(), format!("in='{home}'"), "in='Elsewhere'".into()];
            let wheres: &[&str] = match i % 2 {
                0 => &["", "where=true"],
                _ => &["where=false", "where=key.shift()"],
            };
            for condition in wheres {
                let rule = format!("modify(find='{find}' {} {condition} tip='t')", place[i / 2]);
                let text = format!(
                    "item(title='My tool')\nmenu(title='Mine') {{ item(title='x') }}\n{earlier}\n\
                     {rule}"
                );
                let t = build(&text, "File");
                let log = t.rules.last().unwrap();
                let said = match &log.idle {
                    Some(idle) => idle.why.clone().unwrap_or_default(),
                    None => CHANGES.into(),
                };
                assert_eq!(said, says, "{earlier} {rule}");
                assert_eq!(log.applied.is_empty(), log.idle.is_some(), "{rule}");
            }
        }
    }
}

/// Asking why evaluates nothing that counts.
#[test]
fn looking_for_the_reason_changes_no_variable() {
    let t = build(
        "$n = 0\nremove(find='share')\nmodify(where={n=n+1; this.id==id.share} title='x')\n\
         item(title=n)",
        "File",
    );
    let with = user_titles(&t)[0].to_string();
    let t = build(
        "$n = 0\nmodify(find='share' tip='t')\nmodify(where={n=n+1; false} title='x')\n\
         item(title=n)",
        "File",
    );
    let without: u32 = user_titles(&t)[0].parse().unwrap();
    // One entry less was looked at.
    assert_eq!(with.parse::<u32>().unwrap() + 1, without);
}

#[test]
fn a_rule_does_not_find_your_own_entries() {
    let own = "item(title='My tool')\nmenu(title='Mine') { item(title='Deep tool') }\n";
    for title in ["My tool", "Deep tool"] {
        check_idle(
            &format!("{own}remove(find='{title}')"),
            &format!("'{title}' is an entry of your own; rules only change Windows' entries"),
        );
    }
}

#[test]
fn a_rule_does_not_find_a_name_another_rule_gave() {
    check_idle(
        "modify(find='share' title='Pass on')\nremove(find='pass on')",
        "Another rule renames 'Share' to 'Pass on'; rules find it as 'Share'",
    );
}

#[test]
fn an_idle_rule_says_that_its_where_was_not_met() {
    check_idle(
        "remove(where=this.title=='nothing')",
        "Only when isn't met for any entry of Windows in the right-click menu",
    );
    check_idle(
        "remove(where=false in='send to')",
        "Only when isn't met for any entry of Windows in 'send to'",
    );
    check_idle(
        "remove(where=false in='*')",
        "Only when isn't met for any entry of Windows",
    );
    let (short, why) = why_idle("remove(find='\"share\"' where=false)");
    assert_eq!(short, "Left out by Only when");
    assert_eq!(why, "It finds 1, but Only when isn't met for any");
}

#[test]
fn an_idle_rule_says_that_a_submenu_wants_a_find() {
    check_idle(
        "modify(where=true in='send to' menu='/')",
        "In a submenu a rule that moves needs a Find",
    );
    // At the top level it was asked.
    check_idle(
        "modify(where=false in='*' menu='/')",
        "Only when isn't met for any entry of Windows in the right-click menu, and in a submenu \
         a rule that moves needs a Find",
    );
}

/// What a variable is to every rule, wherever it stands.
#[test]
fn variables_with_one_value_are_fixed() {
    let (_td, project) = tmp_project(
        "$a = 'A'\n$b = a + '!'\n$c = sel.count\n$d = c\n$e = 1\n$f = 1\n$g = title.copy\n\
         $h = h\n$i = '@sel.name'\n\
         menu(title='M') { $e = 2\n item(title='x' where={f=2; f}) }",
        &[],
    );
    let fixed = nss_preview::fixed_variables(&project);
    let mut fixed: Vec<_> = fixed.into_iter().collect();
    fixed.sort();
    assert_eq!(fixed, ["a", "b", "g"]);
}
