use nss_eval::{
    BackOf, DriveKind, Evaluator, Keys, NoSystem, Outcome, Rgba, Scenario, ScenarioCtx, Target,
    ThisItem, Value, builtin_scenarios, id_info, load_scenarios,
};
use nss_model::{AstNode, PropValue, Property, Root};
use nss_syntax::SyntaxKind;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const COLORS: [Rgba; 3] = [
    Rgba {
        r: 1,
        g: 2,
        b: 3,
        a: 255,
    },
    Rgba {
        r: 10,
        g: 20,
        b: 30,
        a: 255,
    },
    Rgba {
        r: 100,
        g: 110,
        b: 120,
        a: 255,
    },
];

fn scenario(name: &str) -> Scenario {
    builtin_scenarios()
        .into_iter()
        .find(|s| s.name == name)
        .unwrap()
}

fn this_item(id: Option<&str>, title: &str) -> ThisItem {
    ThisItem {
        id: id.map(str::to_string),
        title: title.to_string(),
        kind: 0,
        pos: 2,
        count: 0,
        level: 1,
        parent_title: Some("Menu".into()),
        sys: id.is_some(),
    }
}

fn eval_with(sc: &Scenario, this: Option<ThisItem>, text: &str) -> Outcome {
    let loc = HashMap::new();
    let ctx = ScenarioCtx {
        scenario: sc,
        system: &NoSystem,
        this,
        loc: &loc,
        theme_dark: false,
        image_colors: COLORS,
    };
    Evaluator::new(&ctx).eval_text(text)
}

fn run(sc: &str, text: &str) -> Outcome {
    eval_with(&scenario(sc), None, text)
}

fn val(sc: &str, text: &str) -> Value {
    let o = run(sc, text);
    assert_eq!(o.undetermined, None, "{text}");
    o.value
}

fn s(text: &str) -> Value {
    Value::Str(text.to_string())
}

#[test]
fn builtin_scenarios_are_the_five() {
    let names: Vec<_> = builtin_scenarios().into_iter().map(|s| s.name).collect();
    assert_eq!(
        names,
        ["File", "Folder", "Folder background", "Desktop", "Taskbar"]
    );
    let file = scenario("File");
    assert_eq!(file.paths, [r"C:\Users\Public\Documents\report.txt"]);
    assert_eq!(file.windows_build, 22631);
    assert_eq!(file.install_dir, r"C:\Program Files\Nilesoft Shell");
    assert_eq!(
        scenario("Folder background").target,
        Target::Back(BackOf::Dir)
    );
    assert!(scenario("Taskbar").paths.is_empty());
}

#[test]
fn type_names_and_sel_count() {
    assert_eq!(
        Target::Back(BackOf::Dir).type_names(),
        ["back", "back.dir", "dir.back"]
    );
    assert_eq!(
        Target::Drive(DriveKind::Usb).type_names(),
        ["drive", "root", "usb"]
    );
    assert_eq!(scenario("File").sel_count(), 1);
    assert_eq!(scenario("Folder background").sel_count(), 1);
    assert_eq!(scenario("Desktop").sel_count(), 1);
    assert_eq!(scenario("Taskbar").sel_count(), 0);
    let mut multi = scenario("File");
    multi.paths.push(r"C:\b.txt".into());
    assert_eq!(multi.sel_count(), 2);
}

#[test]
fn sel_members() {
    let path = r"C:\Users\Public\Documents\report.txt";
    assert_eq!(val("File", "sel.file.ext"), s(".txt"));
    assert_eq!(val("File", "sel.count"), Value::Number(1.0));
    assert_eq!(val("File", "sel.name"), s("report.txt"));
    assert_eq!(val("File", "sel.title"), s("report"));
    assert_eq!(val("File", "sel.file.title"), s("report"));
    assert_eq!(val("File", "sel.parent"), s(r"C:\Users\Public\Documents"));
    assert_eq!(val("File", "sel.root"), s(r"C:\"));
    assert_eq!(val("File", "sel.path.quote"), s(&format!("\"{path}\"")));
    assert_eq!(val("File", "sel.path.get(0)"), s(path));
    assert_eq!(val("File", "sel(false, ',')"), s(path));
    assert_eq!(val("File", "sel.path.len"), Value::Number(36.0));
    assert_eq!(val("File", "sel.file.len"), Value::Number(10.0));
    assert_eq!(val("File", "sel.parent.len > 3"), Value::Bool(true));
    assert_eq!(val("File", "@sel.parent.len>3"), Value::Bool(true));
    assert_eq!(val("File", "sel.lnk"), Value::Bool(false));
    assert_eq!(val("File", "sel.readonly"), Value::Bool(false));
    assert_eq!(val("File", "sel.hidden"), Value::Bool(false));
    assert_eq!(
        val("Folder background", "sel.curdir"),
        s(r"C:\Users\Public\Documents")
    );
    assert_eq!(val("Folder background", "sel.back"), Value::Bool(true));
    assert_eq!(val("Taskbar", "sel.path"), s(""));
    assert_eq!(val("Taskbar", "sel.file.len"), Value::Number(0.0));
}

#[test]
fn image_colors_come_from_the_context() {
    assert_eq!(val("File", "image.color2"), Value::Color(COLORS[1]));
    assert_eq!(val("File", "image.color1"), Value::Color(COLORS[0]));
    assert_eq!(val("File", "image.color3"), Value::Color(COLORS[2]));
    assert_eq!(val("File", "'@image.color3'"), s("#646E78"));
}

#[test]
fn this_members() {
    let sc = scenario("File");
    let ev = |this: Option<ThisItem>, t: &str| eval_with(&sc, this, t);
    let share = || Some(this_item(Some("share"), "Sh&are"));
    assert_eq!(
        ev(share(), "this.id(id.send_to, id.share)").value,
        Value::Bool(true)
    );
    assert_eq!(
        ev(share(), "this.id(id.send_to, id.copy)").value,
        Value::Bool(false)
    );
    assert_eq!(ev(share(), "this.id == id.share").value, Value::Bool(true));
    assert_eq!(ev(share(), "this.name").value, s("Share"));
    assert_eq!(ev(share(), "this.title").value, s("Sh&are"));
    assert_eq!(ev(share(), "this.pos").value, Value::Number(2.0));
    assert_eq!(ev(share(), "this.level").value, Value::Number(1.0));
    assert_eq!(ev(share(), "this.parent.title").value, s("Menu"));
    assert_eq!(ev(share(), "this.sys").value, Value::Bool(true));
    assert_eq!(ev(share(), "this.type").value, Value::Number(0.0));
    let zero = this_item(None, "x");
    assert_eq!(
        ev(Some(zero), "@(this.count == 0)").value,
        Value::Bool(true)
    );
    let none = ev(None, "this.id");
    let reason = none.undetermined.expect("undetermined without a this");
    assert!(!reason.starts_with("unknown"), "{reason}");
}

#[test]
fn this_name_or_id_works_for_both_kinds_of_this() {
    let sc = scenario("File");
    let expr =
        r#"str.equals(this.name, ["open in terminal"]) || this.id==id.open_powershell_window_here"#;
    let by_title = eval_with(&sc, Some(this_item(None, "Open in &Terminal")), expr);
    assert_eq!(
        (by_title.undetermined, by_title.value),
        (None, Value::Bool(true))
    );
    let by_id = eval_with(
        &sc,
        Some(this_item(Some("open_powershell_window_here"), "x")),
        expr,
    );
    assert_eq!((by_id.undetermined, by_id.value), (None, Value::Bool(true)));
    let neither = eval_with(&sc, Some(this_item(None, "other")), expr);
    assert_eq!(neither.value, Value::Bool(false));
}

#[test]
fn ids_titles_and_icons() {
    assert_eq!(val("File", "title.more_options"), s("More options"));
    assert_eq!(val("File", "id.copy_as_path.title"), s("Copy as path"));
    assert_eq!(val("File", "id.send_to"), Value::Id("send_to".into()));
    assert_eq!(
        val("File", "id.nope_unknown"),
        Value::Id("nope_unknown".into())
    );
    let o = run("File", "title.nope_unknown");
    assert_eq!(o.undetermined.as_deref(), Some("unknown id"));
    assert!(
        matches!(val("File", "icon.settings"), Value::Icon(i) if i.name == "settings" && i.args.is_empty())
    );
    assert!(
        matches!(val("File", "icon.settings(#f00, #0f0, 16)"), Value::Icon(i) if i.args.len() == 3)
    );
    let info = id_info("copy_as_path").unwrap();
    assert_eq!(
        (info.title.as_str(), info.glyph),
        ("Copy as path", Some('\u{E8C8}'))
    );
    assert!(id_info("COPY_AS_PATH").is_some());
    assert!(id_info("no_such_id").is_none());
}

#[test]
fn key_window_process_sys_and_friends() {
    let mut sc = scenario("File");
    sc.keys.shift = true;
    let ev = |t: &str| eval_with(&sc, None, t);
    assert_eq!(ev("key.shift()").value, Value::Bool(true));
    assert_eq!(ev("keys.shift").value, Value::Bool(true));
    assert_eq!(ev("key.ctrl()").value, Value::Bool(false));
    assert_eq!(ev("key(key.shift)").value, Value::Bool(true));
    assert_eq!(ev("key(key.shift, key.ctrl)").value, Value::Bool(false));
    assert_eq!(ev("key.f5()").value, Value::Bool(false));
    sc.keys.shift = false;
    assert_eq!(
        eval_with(&sc, None, "key.shift()").value,
        Value::Bool(false)
    );
    // On the taskbar `window.is_taskbar` is true, so the user's `goto.nss` menu shows there.
    // (The brief expected false; `is_taskbar||count` can only be false off the taskbar, with a
    // zero count, e.g. the start menu.)
    assert_eq!(
        val("Taskbar", "window.is_taskbar||sel.count"),
        Value::Bool(true)
    );
    let mut start = scenario("Taskbar");
    start.target = Target::Start;
    assert_eq!(
        eval_with(&start, None, "window.is_taskbar||sel.count").value,
        Value::Bool(false)
    );
    assert_eq!(
        val("File", "window.is_taskbar||sel.count"),
        Value::Bool(true)
    );
    assert_eq!(val("Taskbar", "window.name"), s("Shell_TrayWnd"));
    assert_eq!(val("File", "wnd.name"), s("CabinetWClass"));
    assert_eq!(val("File", "window.is_explorer"), Value::Bool(true));
    assert_eq!(val("Desktop", "window.is_desktop"), Value::Bool(true));
    assert_eq!(val("File", "window.is_tree"), Value::Bool(false));
    assert!(run("File", "window.bogus").undetermined.is_some());
    assert_eq!(val("File", "process.is_explorer"), Value::Bool(true));
    assert_eq!(val("File", "process.name"), s("explorer"));
    assert_eq!(val("File", "sys.ver.major >= 10"), Value::Bool(true));
    assert_eq!(val("File", "sys.ver.build"), Value::Number(22631.0));
    assert_eq!(val("File", "sys.is11"), Value::Bool(true));
    assert_eq!(val("File", "sys.isorgreater(10)"), Value::Bool(true));
    assert_eq!(val("File", "sys.lang"), s("en-US"));
    assert_eq!(val("File", "sys.dark"), Value::Bool(false));
    assert_eq!(
        val("File", "app.dir"),
        s(r"C:\Program Files\Nilesoft Shell")
    );
    assert_eq!(
        val("File", "app.cfg"),
        s(r"C:\Program Files\Nilesoft Shell\shell.nss")
    );
    assert_eq!(val("File", "app.ver"), s("1.9.18"));
    assert_eq!(val("File", "theme.dpi"), Value::Number(96.0));
}

#[test]
fn datetime_is_undetermined_and_system_queries_wait_for_a_system() {
    assert_eq!(
        run("File", "sys.datetime('x')").undetermined.as_deref(),
        Some("time")
    );
    assert!(run("File", "user.desktop").undetermined.is_some());
}

#[test]
fn loc_theme_and_constant_namespaces() {
    let sc = scenario("File");
    let mut loc = HashMap::new();
    loc.insert("hello".to_string(), "Hallo".to_string());
    let ctx = ScenarioCtx {
        scenario: &sc,
        system: &NoSystem,
        this: None,
        loc: &loc,
        theme_dark: true,
        image_colors: COLORS,
    };
    let mut ev = Evaluator::new(&ctx);
    assert_eq!(ev.eval_text("loc.hello").value, s("Hallo"));
    assert_eq!(ev.eval_text("loc.some_text").value, s("some text"));
    assert_eq!(ev.eval_text("theme.isdark").value, Value::Bool(true));
    assert_eq!(ev.eval_text("theme.islight").value, Value::Bool(false));
    assert_eq!(val("File", "mode.multiple"), s("multiple"));
    assert_eq!(val("File", "vis.remove"), s("remove"));
    assert_eq!(val("File", "sep.top"), s("before"));
    assert_eq!(val("File", "sep.bottom"), s("after"));
    assert_eq!(val("File", "pos.top"), s("top"));
    assert_eq!(val("File", "tip.warning"), s("warning"));
    assert_eq!(val("File", "type.file"), s("file"));
    assert_eq!(val("File", "effect.acrylic"), Value::Number(3.0));
    assert_eq!(val("File", "view.compact"), s("compact"));
}

#[test]
fn unknown_names_are_undetermined_unknown() {
    assert_eq!(
        run("File", "nosuch.thing").undetermined.as_deref(),
        Some("unknown: nosuch.thing")
    );
    assert_eq!(
        run("File", "nosuch.fn(1)").undetermined.as_deref(),
        Some("unknown: nosuch.fn")
    );
}

// ---- fixture census ----------------------------------------------------------------------------

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().is_some_and(|e| e == "nss") {
            out.push(path);
        }
    }
}

#[test]
fn fixture_where_and_vis_never_hit_unknown_names() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user");
    let mut files = Vec::new();
    collect(&root, &mut files);
    let mut checked = 0;
    for file in files {
        let bytes = std::fs::read(&file).unwrap();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
        let (root, _) = Root::parse(text);
        for node in root.syntax().descendants() {
            if node.kind() != SyntaxKind::PROPERTY {
                continue;
            }
            let Some(prop) = Property::cast(node) else {
                continue;
            };
            if !matches!(&*prop.canonical(), "where" | "vis") {
                continue;
            }
            let PropValue::Expr(expr) = prop.value() else {
                continue;
            };
            for sc in builtin_scenarios() {
                for this in [None, Some(this_item(Some("copy"), "Copy"))] {
                    let loc = HashMap::new();
                    let ctx = ScenarioCtx {
                        scenario: &sc,
                        system: &NoSystem,
                        this,
                        loc: &loc,
                        theme_dark: false,
                        image_colors: COLORS,
                    };
                    let o = Evaluator::new(&ctx).eval(&expr);
                    // System-only queries may stay undetermined until Task 5, but never as an
                    // unknown name.
                    if let Some(reason) = &o.undetermined {
                        assert!(
                            !reason.starts_with("unknown:"),
                            "{} [{}]: {}: {reason}",
                            file.display(),
                            sc.name,
                            expr.text()
                        );
                    }
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 100, "only {checked} evaluations");
}

#[test]
fn id_table_covers_the_required_ids() {
    for id in [
        "more_options",
        "pin",
        "settings",
        "task_manager",
        "copy_path",
        "properties",
        "show_hidden_files",
        "show_file_extensions",
        "run_with_powershell",
        "go_to",
        "control_panel",
        "terminal",
        "command_prompt",
        "windows_powershell",
        "windows_terminal",
        "taskbar_settings",
        "exit_explorer",
        "select_all",
        "invert_selection",
        "select_none",
        "new_folder",
        "new_file",
        "folder_options",
        "desktop",
        "select",
        "run",
        "share",
        "set_as_desktop_background",
        "send_to",
        "rotate_right",
        "rotate_left",
        "restore_previous_versions",
        "print",
        "open_powershell_window_here",
        "map_network_drive",
        "include_in_library",
        "give_access_to",
        "format",
        "empty_recycle_bin",
        "eject",
        "disconnect_network_drive",
        "customize_this_folder",
        "create_shortcut",
        "copy_as_path",
        "cast_to_device",
        "open",
        "open_with",
        "edit",
        "cut",
        "copy",
        "delete",
        "rename",
        "pin_to_start",
        "pin_to_taskbar",
        "open_in_new_window",
        "pin_to_quick_access",
        "view",
        "sort_by",
        "group_by",
        "refresh",
        "paste",
        "undo",
        "open_in_terminal",
        "new",
        "display_settings",
        "personalize",
        "toolbars",
        "search",
        "show_task_view_button",
        "lock_all_taskbars",
    ] {
        let info = id_info(id).unwrap_or_else(|| panic!("missing id {id}"));
        assert!(!info.title.is_empty(), "{id}");
        assert!(info.glyph.is_some(), "{id}");
    }
    assert_eq!(id_info("more_options").unwrap().title, "More options");
}

fn with_build(build: u32, text: &str) -> Value {
    let mut sc = scenario("File");
    sc.windows_build = build;
    let o = eval_with(&sc, None, text);
    assert_eq!(o.undetermined, None, "{text}");
    o.value
}

#[test]
fn windows_version_flags_are_exact_ranges() {
    let b = Value::Bool;
    assert_eq!(with_build(22631, "sys.is10"), b(false));
    assert_eq!(with_build(19045, "sys.is10"), b(true));
    assert_eq!(with_build(22631, "sys.is7"), b(false));
    assert_eq!(with_build(22631, "sys.is8"), b(false));
    assert_eq!(with_build(7601, "sys.is7"), b(true));
    assert_eq!(with_build(9200, "sys.is8"), b(true));
    assert_eq!(with_build(9600, "sys.is81"), b(true));
    assert_eq!(with_build(9600, "sys.is8_1"), b(true));
    assert_eq!(with_build(10239, "sys.is81"), b(true));
    assert_eq!(with_build(10240, "sys.is81"), b(false));
    assert_eq!(with_build(22000, "sys.is11"), b(true));
    assert_eq!(with_build(21999, "sys.is11"), b(false));
    assert_eq!(with_build(22631, "sys.isorgreater(10)"), b(true));
    assert_eq!(with_build(19045, "sys.isorgreater(11)"), b(false));
    assert_eq!(with_build(22631, "sys.isorearlier(10)"), b(false));
    assert_eq!(with_build(19045, "sys.isorearlier(10)"), b(true));
    assert_eq!(with_build(22631, "sys.isorearlier(11)"), b(true));
    assert_eq!(with_build(9300, "sys.isorearlier(8.1)"), b(true));
}

#[test]
fn sel_type_is_numeric() {
    assert_eq!(val("File", "sel.type"), Value::Number(1.0));
    assert_eq!(val("Folder", "sel.type"), Value::Number(2.0));
    assert_eq!(val("Folder background", "sel.type"), Value::Number(4.0));
    assert_eq!(val("Desktop", "sel.type"), Value::Number(4.0));
    assert_eq!(val("Taskbar", "sel.type"), Value::Number(0.0));
    let mut drive = scenario("Folder");
    drive.target = Target::Drive(DriveKind::Fixed);
    assert_eq!(
        eval_with(&drive, None, "sel.type").value,
        Value::Number(3.0)
    );
    assert_eq!(
        val("File", r#"@if(sel.type==1,null,"/r /d y")"#),
        Value::Null
    );
    assert_eq!(
        val("Folder", r#"if(sel.type==1,null,"/r /d y")"#),
        s("/r /d y")
    );
}

#[test]
fn sel_edge_cases() {
    assert_eq!(val("File", "sel.get(99)"), s(""));
    assert_eq!(val("File", "sel.get(-1)"), s(""));
    let mut empty = scenario("File");
    empty.paths.clear();
    for t in [
        "sel.path",
        "sel.name",
        "sel.parent",
        "sel.get(0)",
        "sel",
        "sel.file.ext",
    ] {
        assert_eq!(eval_with(&empty, None, t).value, s(""), "{t}");
    }
    let mut uni = scenario("File");
    uni.paths = vec![r"C:\Users\Public\Ünïcödé\fäke.txt".into()];
    assert_eq!(eval_with(&uni, None, "sel.title").value, s("fäke"));
    assert_eq!(eval_with(&uni, None, "sel.file.ext").value, s(".txt"));
    assert_eq!(
        eval_with(&uni, None, "sel.parent").value,
        s(r"C:\Users\Public\Ünïcödé")
    );
    assert_eq!(val("Folder", "sel.dir"), s(r"C:\Users\Public\Documents"));
    assert_eq!(
        val("Folder background", "sel.dir"),
        s(r"C:\Users\Public\Documents")
    );
    assert_eq!(val("File", "sel.dir"), s(r"C:\Users\Public\Documents"));
}

#[test]
fn percent_env_reaches_sys_var_and_stays_literal_without_a_value() {
    assert_eq!(val("File", r"'%USERNAME%\x'"), s(r"%USERNAME%\x"));
    assert_eq!(val("File", "key()"), Value::Bool(false));
}

#[test]
fn two_dirs_are_multi_unique() {
    let mut sc = scenario("Folder");
    sc.paths = vec![r"C:\a".into(), r"C:\b".into()];
    assert_eq!(eval_with(&sc, None, "sel.mode").value, s("multi_unique"));
}

#[test]
fn scenario_without_new_fields_loads() {
    let dir = tempfile::tempdir().unwrap();
    let nss = dir.path().join(".nss-editor");
    std::fs::create_dir_all(&nss).unwrap();
    std::fs::write(
        nss.join("scenarios.toml"),
        "[[scenario]]\nname = \"Old\"\nkeys = { shift = true }\nwindows_build = 22000\n",
    )
    .unwrap();
    let (list, err) = load_scenarios(dir.path());
    assert_eq!(err, None);
    let old = list.iter().find(|s| s.name == "Old").unwrap();
    assert!(old.keys.shift && !old.keys.lbutton && old.keys.rbutton);
    assert_eq!(old.windows_build, 22000);
    assert!(Keys::default().rbutton && !Keys::default().lbutton);
}
