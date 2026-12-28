use nss_eval::{FakeSystem, IconRef, MemoSystem, Rgba, Scenario, System, Value, builtin_scenarios};
use nss_model::project::Project;
use nss_preview::{
    IconSource, MenuNode, MenuTree, NodeKind, PreviewEnv, VisState, build_menu_with_budget,
    icon_source, resolve_theme, substitute_svg_colors,
};
use std::path::Path;

fn scenario() -> Scenario {
    let mut sc = builtin_scenarios()
        .into_iter()
        .find(|s| s.name == "File")
        .unwrap();
    sc.dark = true;
    sc
}

fn user_project() -> Project {
    Project::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user"))
        .unwrap()
}

fn src(v: &Value) -> IconSource {
    icon_source(v, &mut |_| None)
}

fn hex(s: &str) -> Rgba {
    Rgba::parse(s).unwrap()
}

fn icon(name: &str) -> Value {
    Value::Icon(IconRef {
        name: name.into(),
        args: vec![],
    })
}

#[test]
fn glyph_forms() {
    assert_eq!(
        src(&Value::Glyph('\u{E0F3}')),
        IconSource::Glyph {
            ch: '\u{E0F3}',
            color: None,
            size: None,
            font: None
        }
    );
    let arr = Value::Array(vec![Value::Glyph('\u{E194}'), Value::Color(hex("#f00"))]);
    assert_eq!(
        src(&arr),
        IconSource::Glyph {
            ch: '\u{E194}',
            color: Some(hex("#f00")),
            size: None,
            font: None
        }
    );
    // The shape image.glyph/fluent/mdl return.
    let full = Value::Array(vec![
        Value::Glyph('\u{E713}'),
        Value::Null,
        Value::Number(14.0),
        Value::Str("Segoe MDL2 Assets".into()),
    ]);
    assert_eq!(
        src(&full),
        IconSource::Glyph {
            ch: '\u{E713}',
            color: None,
            size: Some(14.0),
            font: Some("Segoe MDL2 Assets".into())
        }
    );
    // Layered glyphs: the first layer.
    let layered = Value::Array(vec![
        Value::Array(vec![Value::Glyph('\u{E001}'), Value::Color(hex("#0f0"))]),
        Value::Array(vec![Value::Glyph('\u{E002}'), Value::Color(hex("#00f"))]),
        Value::Number(16.0),
    ]);
    assert_eq!(
        src(&layered),
        IconSource::Glyph {
            ch: '\u{E001}',
            color: Some(hex("#0f0")),
            size: Some(16.0),
            font: None
        }
    );
}

#[test]
fn colors_strings_and_placeholders() {
    assert_eq!(
        src(&Value::Color(hex("#0f0"))),
        IconSource::Swatch(hex("#0f0"))
    );
    assert_eq!(
        src(&Value::Array(vec![
            Value::Color(hex("#0f0")),
            Value::Number(8.0)
        ])),
        IconSource::Swatch(hex("#0f0"))
    );
    assert_eq!(
        src(&Value::Str(r"C:\x.dll,-12".into())),
        IconSource::File {
            path: r"C:\x.dll".into(),
            index: -12
        }
    );
    assert_eq!(
        src(&Value::Str(r"C:\a b\x.PNG".into())),
        IconSource::File {
            path: r"C:\a b\x.PNG".into(),
            index: 0
        }
    );
    assert_eq!(
        src(&Value::Str(r"svgf:C:\i.svg".into())),
        IconSource::File {
            path: r"C:\i.svg".into(),
            index: 0
        }
    );
    assert_eq!(
        src(&Value::Str("  <SVG viewBox='0 0 1 1'/>".into())),
        IconSource::Svg("  <SVG viewBox='0 0 1 1'/>".into())
    );
    for v in [
        Value::Null,
        Value::Bool(true),
        Value::Number(3.0),
        Value::Str("hello".into()),
        Value::Array(vec![]),
        Value::Array(vec![Value::Null]),
    ] {
        assert!(matches!(src(&v), IconSource::Placeholder(_)), "{v:?}");
    }
}

#[test]
fn icon_ids_use_declarations_or_builtin() {
    assert_eq!(src(&icon("copy")), IconSource::Builtin("copy".into()));
    let svg = "<svg viewBox='0 0 16 16'><path d='M0 0h16v16z'/></svg>";
    let got = icon_source(&icon("Copy"), &mut |n| {
        (n == "copy").then(|| Value::Str(svg.into()))
    });
    assert_eq!(got, IconSource::Svg(svg.into()));
    // A declaration that is itself an icon id never loops.
    let got = icon_source(&icon("a"), &mut |_| Some(icon("a")));
    assert_eq!(got, IconSource::Builtin("a".into()));
    // `@copy = icon.paste` follows the hop to the built-in.
    let got = icon_source(&icon("copy"), &mut |n| (n == "copy").then(|| icon("paste")));
    assert_eq!(got, IconSource::Builtin("paste".into()));
}

#[test]
fn image_decl_follows_the_env_it_is_given() {
    let project = user_project();
    let sc = scenario();
    let system = FakeSystem::new();
    let th = resolve_theme(&project, &sc, &system);
    let env_for = |dark: bool, colors: [Rgba; 3]| PreviewEnv {
        scenario: &sc,
        system: &system,
        theme_dark: dark,
        image_colors: colors,
    };
    let dark = env_for(true, th.image_colors);
    let tree = build_menu_with_budget(&project, &dark, None);
    let c3 = th.image_colors[2].to_hex().to_lowercase();
    // `$color3 = @if(theme.islight, image.color3, 'none')`.
    let in_dark = tree
        .image_decl("copy", &dark)
        .unwrap()
        .to_text()
        .to_lowercase();
    assert!(!in_dark.contains(&c3) || th.image_colors[2] == th.image_colors[0]);
    let light = env_for(false, th.image_colors);
    let in_light = tree
        .image_decl("copy", &light)
        .unwrap()
        .to_text()
        .to_lowercase();
    assert_ne!(in_dark, in_light, "memo must not outlive its env");
    assert!(in_light.contains(&c3));
    // And back again.
    assert_eq!(
        tree.image_decl("copy", &dark)
            .unwrap()
            .to_text()
            .to_lowercase(),
        in_dark
    );
    // New image colours show up too.
    let red = Rgba::parse("#ff0001").unwrap();
    let recolored = env_for(true, [red, red, red]);
    let s = tree
        .image_decl("copy", &recolored)
        .unwrap()
        .to_text()
        .to_lowercase();
    assert!(s.contains("#ff0001"), "{s}");
}

#[test]
fn svg_color_placeholders() {
    let out = substitute_svg_colors(
        "<path fill='@image.color1'/><path fill='@IMAGE.COLOR3'/><i a='@image.color2'/>@image.color9",
        [hex("#112233"), hex("#44556680"), hex("#778899")],
    );
    assert_eq!(
        out,
        "<path fill='#112233'/><path fill='#778899'/><i a='#44556680'/>@image.color9"
    );
}

#[test]
fn project_icon_settings_is_declared_svg_with_theme_colors() {
    let project = user_project();
    let sc = scenario();
    let system = FakeSystem::new();
    let th = resolve_theme(&project, &sc, &system);
    let env = PreviewEnv {
        scenario: &sc,
        system: &system,
        theme_dark: th.dark,
        image_colors: th.image_colors,
    };
    let tree = build_menu_with_budget(&project, &env, None);
    let v = tree.image_decl("settings", &env).expect("declared");
    let got = icon_source(&icon("settings"), &mut |n| tree.image_decl(n, &env));
    let IconSource::Svg(svg) = got else {
        panic!("not svg: {got:?} from {v:?}")
    };
    assert!(svg.starts_with("<svg"));
    assert!(!svg.contains("@image."), "{svg:?}");
    assert!(
        svg.to_lowercase()
            .contains(&th.image_colors[0].to_hex().to_lowercase()),
        "{}",
        &svg[..svg.len().min(400)]
    );
    // Memoised: same value again; aliases of one declaration resolve too.
    assert_eq!(tree.image_decl("settings", &env), Some(v));
    assert!(tree.image_decl("taskbar_settings", &env).is_some());
    // `@color3` (a `$color3` global in images.nss) is resolved, not left literal.
    let copy = tree.image_decl("copy", &env).unwrap().to_text();
    assert!(!copy.contains("@color3"), "{copy}");
    // Unknown names are None.
    assert!(tree.image_decl("no_such_icon_xyz", &env).is_none());
}

// ---- icons from `inherit` and from the command (Plan 7 Task 3) ----

fn named_scenario(name: &str) -> Scenario {
    builtin_scenarios()
        .into_iter()
        .find(|s| s.name == name)
        .unwrap()
}

fn build_text(shell: &str, system: &dyn System) -> MenuTree {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(td.path().join("shell.nss"), shell).unwrap();
    let project = Project::open(td.path()).unwrap();
    let sc = named_scenario("File");
    let env = PreviewEnv {
        scenario: &sc,
        system,
        theme_dark: false,
        image_colors: [hex("#000"); 3],
    };
    build_menu_with_budget(&project, &env, None)
}

fn node<'t>(nodes: &'t [MenuNode], path: &[&str]) -> &'t MenuNode {
    let (first, rest) = path.split_first().unwrap();
    let titles: Vec<_> = nodes.iter().map(|n| n.title.as_str()).collect();
    let n = nodes
        .iter()
        .find(|n| n.title == *first)
        .unwrap_or_else(|| panic!("no '{first}' in {titles:?}"));
    if rest.is_empty() {
        n
    } else {
        node(&n.children, rest)
    }
}

#[test]
fn inherit_uses_parent_image() {
    let t = build_text(
        r"
menu(title='M' image=\uE1F4) {
    item(title='a' image=inherit)
    item(title='b' image=parent)
    menu(title='N' image=inherit) {
        item(title='c' image=inherit)
    }
    menu(title='X' expanded=true) {
        item(title='d' image=inherit)
    }
}
menu(title='E' image=\uE0F3 expanded=true) {
    item(title='e' image=inherit)
}
",
        &FakeSystem::new(),
    );
    let folder = Some(Value::Glyph('\u{E1F4}'));
    for path in [
        &["M", "a"][..],
        &["M", "b"],
        &["M", "N"],
        &["M", "N", "c"],
        &["M", "X", "d"],
    ] {
        assert_eq!(node(&t.root, path).image, folder, "{path:?}");
    }
    assert_eq!(
        node(&t.root, &["E", "e"]).image,
        Some(Value::Glyph('\u{E0F3}'))
    );
}

#[test]
fn inherit_without_parent_is_blank() {
    let t = build_text(
        r"
item(title='top' image=inherit)
menu(title='M') {
    item(title='a' image=inherit)
    menu(title='N' image=inherit) {
        item(title='b' image=parent)
    }
}
",
        &FakeSystem::new(),
    );
    for path in [&["top"][..], &["M", "a"], &["M", "N"], &["M", "N", "b"]] {
        assert_eq!(node(&t.root, path).image, None, "{path:?}");
    }
}

#[test]
fn titleless_inherit_without_parent_image_is_dropped() {
    let t = build_text(
        r"
menu(title='M') {
    item(image=inherit)
    item(title='a')
}
",
        &FakeSystem::new(),
    );
    let m = node(&t.root, &["M"]);
    assert_eq!(m.children.len(), 1, "{:?}", m.children);
}

fn exe_system() -> FakeSystem {
    FakeSystem::new()
        .with_env("SystemRoot", r"C:\Windows")
        .with_path(r"C:\Windows\System32\cmd.exe", false)
        .with_path(
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
            false,
        )
        .with_path(r"C:\Program Files\PowerShell\7\pwsh.exe", false)
        .with_path(r"C:\Program Files\ShareX\ShareX.exe", false)
        .with_path(r"C:\Windows\regedit.exe", false)
        .with_path(r"C:\Tools\x y.exe", false)
        .with_path(r"C:\Tools\app.lnk", false)
        .with_program("pwsh.exe", r"C:\Program Files\PowerShell\7\pwsh.exe")
        .with_program("regedit.exe", r"C:\Windows\regedit.exe")
        .with_program("x y.exe", r"C:\Tools\x y.exe")
        .with_program("tool", r"C:\Tools\app.lnk")
}

#[test]
fn bare_image_resolves_cmd_prompt() {
    let t = build_text(
        r#"
item(title='prompt' image cmd-prompt='/K ver')
item(title='ps' image cmd-powershell='-noexit')
item(title='pwsh' image cmd-pwsh='-noexit')
item(title='by name' image cmd='pwsh.exe' args='-noexit')
item(title='quoted' image cmd='"C:\Program Files\ShareX\ShareX.exe"')
item(title='quoted args' image cmd='"x y.exe" -a')
item(title='on path' image cmd='regedit.exe')
item(title='alias' image command='pwsh.exe')
item(title='image=cmd' image=cmd cmd='regedit.exe')
item(title='bare cmd' image cmd args='/c dir')
item(title='shell' image cmd-shell='shell:appsfolder')
item(title='explorer' image cmd-explorer='C:\')
item(title='env' image cmd='%Tools%\x y.exe')
"#,
        &exe_system()
            .with_env("Tools", r"C:\Tools")
            .with_path(r"C:\Windows\explorer.exe", false),
    );
    let want = [
        ("alias", r"C:\Program Files\PowerShell\7\pwsh.exe"),
        ("image=cmd", r"C:\Windows\regedit.exe"),
        ("bare cmd", r"C:\Windows\System32\cmd.exe"),
        ("shell", r"C:\Windows\explorer.exe"),
        ("explorer", r"C:\Windows\explorer.exe"),
        ("env", r"C:\Tools\x y.exe"),
        ("prompt", r"C:\Windows\System32\cmd.exe"),
        (
            "ps",
            r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
        ),
        ("pwsh", r"C:\Program Files\PowerShell\7\pwsh.exe"),
        ("by name", r"C:\Program Files\PowerShell\7\pwsh.exe"),
        ("quoted", r"C:\Program Files\ShareX\ShareX.exe"),
        ("quoted args", r"C:\Tools\x y.exe"),
        ("on path", r"C:\Windows\regedit.exe"),
    ];
    for (title, path) in want {
        let n = node(&t.root, &[title]);
        assert_eq!(n.image, Some(Value::Str(path.into())), "{title}");
        assert_eq!(
            src(n.image.as_ref().unwrap()),
            IconSource::File {
                path: path.into(),
                index: 0
            }
        );
    }
}

#[test]
fn bare_image_unknown_cmd_is_blank() {
    let t = build_text(
        r#"
item(title='unknown' image cmd='explorer')
item(title='missing' image cmd='C:\Tools\missing.exe')
item(title='shortcut' image cmd='C:\Tools\app.lnk')
item(title='found shortcut' image cmd='tool')
item(title='uri' image cmd='ms-settings:')
item(title='relative' image cmd='bin\x.exe')
item(title='quoted unknown' image cmd='"no such.exe" -a')
item(title='empty' image cmd='')
item(title='no cmd' image)
item(title='side effect' image cmd='@command.copy("x")regedit.exe')
"#,
        &exe_system(),
    );
    for title in [
        "side effect",
        "unknown",
        "missing",
        "shortcut",
        "found shortcut",
        "uri",
        "relative",
        "quoted unknown",
        "empty",
        "no cmd",
    ] {
        let n = node(&t.root, &[title]);
        assert_eq!(n.image, None, "{title}");
        assert!(n.image_from_cmd, "{title}");
    }
}

#[test]
fn a_program_is_looked_up_once_per_build() {
    let fake = exe_system();
    let memo = MemoSystem::new(&fake);
    let t = build_text(
        r"
item(title='one' image cmd='pwsh.exe')
item(title='two' image cmd='pwsh.exe')
",
        &memo,
    );
    let path = Some(Value::Str(r"C:\Program Files\PowerShell\7\pwsh.exe".into()));
    assert_eq!(node(&t.root, &["one"]).image, path);
    assert_eq!(node(&t.root, &["two"]).image, path);
    let lookups = fake
        .calls()
        .iter()
        .filter(|c| c.as_str() == "which:pwsh.exe")
        .count();
    assert_eq!(lookups, 1);
}

#[test]
fn golden_taskbar_go_to_folder_rows_carry_the_folder_glyph() {
    let project = user_project();
    let sc = named_scenario("Taskbar");
    let system = FakeSystem::new().with_folder("bin", r"C:\Windows\System32");
    let env = PreviewEnv {
        scenario: &sc,
        system: &system,
        theme_dark: false,
        image_colors: [hex("#000"); 3],
    };
    let t = build_menu_with_budget(&project, &env, None);
    let folder = node(&t.root, &["Go To", "Folder"]);
    let rows: Vec<_> = folder
        .children
        .iter()
        .filter(|n| n.kind == NodeKind::Item && n.state != VisState::Label)
        .collect();
    let titles: Vec<_> = rows.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(
        titles,
        [
            "Program Files",
            "Program Files x86",
            "ProgramData",
            "Applications",
            "Users",
            "Desktop",
            "Downloads",
            "Pictures",
            "Documents",
            "Profile",
            "Temp"
        ]
    );
    for n in rows {
        assert_eq!(n.image, Some(Value::Glyph('\u{E1F4}')), "{}", n.title);
    }
    // Taskbar settings inherits the expanded menu's `icon.settings`.
    let expanded = t
        .root
        .iter()
        .find(|n| {
            n.expanded
                && n.source
                    .as_ref()
                    .is_some_and(|s| s.file.ends_with("taskbar.nss"))
        })
        .expect("the taskbar.nss expanded menu");
    let settings = expanded
        .children
        .iter()
        .find(|n| n.title.eq_ignore_ascii_case("Taskbar settings"))
        .expect("Taskbar settings");
    assert!(expanded.image.is_some());
    assert_eq!(settings.image, expanded.image);
}
