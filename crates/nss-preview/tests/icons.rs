use nss_eval::{FakeSystem, IconRef, Rgba, Scenario, Value, builtin_scenarios};
use nss_model::project::Project;
use nss_preview::{
    IconSource, PreviewEnv, ResolvedTheme, build_menu, icon_source, resolve_theme,
    substitute_svg_colors,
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

fn theme() -> ResolvedTheme {
    resolve_theme(&user_project(), &scenario(), &FakeSystem::new())
}

fn src(v: &Value) -> IconSource {
    icon_source(v, &mut |_| None, &theme())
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
    let got = icon_source(
        &icon("Copy"),
        &mut |n| (n == "copy").then(|| Value::Str(svg.into())),
        &theme(),
    );
    assert_eq!(got, IconSource::Svg(svg.into()));
    // A declaration that is itself an icon id never loops.
    let got = icon_source(&icon("a"), &mut |_| Some(icon("a")), &theme());
    assert_eq!(got, IconSource::Builtin("a".into()));
    // `@copy = icon.paste` follows the hop to the built-in.
    let got = icon_source(
        &icon("copy"),
        &mut |n| (n == "copy").then(|| icon("paste")),
        &theme(),
    );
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
    let tree = build_menu(&project, &dark);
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
    let tree = build_menu(&project, &env);
    let v = tree.image_decl("settings", &env).expect("declared");
    let got = icon_source(&icon("settings"), &mut |n| tree.image_decl(n, &env), &th);
    let IconSource::Svg(svg) = got else {
        panic!("not svg: {got:?} from {v:?}")
    };
    assert!(svg.starts_with("<svg"));
    assert!(!svg.contains("@image."), "{svg}");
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
