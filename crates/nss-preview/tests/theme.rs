use nss_eval::{FakeSystem, Rgba, Scenario, builtin_scenarios};
use nss_model::project::Project;
use nss_preview::{
    GradientShape, ResolvedTheme, Sides, View, resolve_theme, resolve_theme_with_budget,
};
use std::path::Path;

fn scenario(dark: bool, build: u32) -> Scenario {
    let mut sc = builtin_scenarios()
        .into_iter()
        .find(|s| s.name == "File")
        .unwrap();
    sc.dark = dark;
    sc.windows_build = build;
    sc
}

fn resolve(project: &Project, sc: &Scenario) -> ResolvedTheme {
    resolve_theme(project, sc, &FakeSystem::new())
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

fn theme_of(shell: &str, sc: &Scenario) -> ResolvedTheme {
    let (_td, p) = tmp_project(shell, &[]);
    resolve(&p, sc)
}

fn user_project() -> Project {
    Project::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures/user"))
        .unwrap()
}

fn hex(s: &str) -> Rgba {
    Rgba::parse(s).unwrap()
}

fn alpha(pct: u32) -> u8 {
    (pct * 255 / 100) as u8
}

fn with_alpha(c: Rgba, a: u8) -> Rgba {
    Rgba { a, ..c }
}

#[test]
fn macchiato_theme() {
    let sc = scenario(true, 22631);
    let base = theme_of("", &sc);
    let t = resolve(&user_project(), &sc);
    assert!(t.dark);
    // imports/theme.nss (imported later) resets background.color/opacity/effect to default.
    assert_eq!(t.background, base.background);
    assert_eq!(t.background_effect, base.background_effect);
    assert_eq!(t.item_text.normal, hex("#cad3f5"));
    assert_eq!(t.item_back.select, with_alpha(hex("#494d64"), alpha(65)));
    assert!(t.border.is_none());
    assert_eq!(t.shadow.unwrap().size, 5.0);
    assert_eq!(t.font_name, "JetBrainsMono NF");
    assert_eq!(t.font_size, 15.0);
    assert_eq!(t.image_colors[1], hex("#8aadf4"));
    assert_eq!(t.view, View::Small);
    assert_eq!(t.image_align, 2);
    assert!(t.tip.enabled);
}

/// The source text a range covers, read from the project's (BOM-stripped) in-memory text.
fn slice(project: &Project, r: &nss_preview::SourceRef) -> String {
    let text = &project.file(&r.file).unwrap().text;
    text[usize::from(r.range.start())..usize::from(r.range.end())].to_string()
}

#[test]
fn sources_point_at_lines() {
    let sc = scenario(true, 22631);
    let project = user_project();
    let t = resolve(&project, &sc);

    let bg = &t.sources["background.color"];
    assert!(bg.file.ends_with("imports/theme.nss") || bg.file.ends_with(r"imports	heme.nss"));
    assert_eq!(slice(&project, bg), "color = default");

    let sel = &t.sources["item.back.select"];
    assert!(sel.file.ends_with("catppuccin-macchiato-blue.nss"));
    assert_eq!(slice(&project, sel), "select = #494d64");
}

#[test]
fn undetermined_value_keeps_default() {
    let sc = scenario(true, 22631);
    let base = theme_of("", &sc);
    let t = theme_of("theme{ background.color = theme.nonsense_key }", &sc);
    assert_eq!(t.background, base.background);
    assert!(!t.sources.contains_key("background.color"));
}

#[test]
fn undetermined_keeps_the_earlier_value() {
    let sc = scenario(true, 22631);
    let t = theme_of(
        "theme{ background.color = #112233\n background.color = theme.nonsense_key }",
        &sc,
    );
    assert_eq!(t.background, hex("#112233"));
}

#[test]
fn opacity_expression() {
    let src = "theme{ background{ color = #102030\n opacity = sys.is11 ? default : 65 } }";
    let t = theme_of(src, &scenario(false, 22631));
    assert_eq!(t.background, hex("#102030"));
    let t = theme_of(src, &scenario(false, 19045));
    assert_eq!(t.background, with_alpha(hex("#102030"), alpha(65)));
}

#[test]
fn default_resets_an_earlier_value() {
    let sc = scenario(true, 22631);
    let base = theme_of("", &sc);
    let (_td, p) = tmp_project(
        "import 'a.nss'\nimport 'b.nss'",
        &[
            ("a.nss", "theme{ background.color = #112233 }"),
            ("b.nss", "theme{ background{ color = default } }"),
        ],
    );
    assert_eq!(resolve(&p, &sc).background, base.background);
}

#[test]
fn direct_state_value_sets_all_four_and_later_wins() {
    let sc = scenario(false, 22631);
    let t = theme_of(
        "theme{ item.text = #fff\n item.text.normal-disabled = #123456\n item.text.select.disabled = #654321 }",
        &sc,
    );
    assert_eq!(t.item_text.normal, hex("#fff"));
    assert_eq!(t.item_text.select, hex("#fff"));
    assert_eq!(t.item_text.normal_disabled, hex("#123456"));
    assert_eq!(t.item_text.select_disabled, hex("#654321"));
}

#[test]
fn name_and_dark_choose_the_base() {
    let light_base = theme_of("", &scenario(false, 22631));
    let dark_base = theme_of("", &scenario(true, 22631));
    assert_ne!(light_base.background, dark_base.background);
    let forced = theme_of("theme{ name = 'light' }", &scenario(true, 22631));
    assert!(!forced.dark);
    assert_eq!(forced.background, light_base.background);
    let by_key = theme_of(
        "theme{ name = 'modern'\n dark = true }",
        &scenario(false, 22631),
    );
    assert!(by_key.dark);
    assert_eq!(by_key.background, dark_base.background);
}

fn sides(l: f32, r: f32, t: f32, b: f32) -> Sides {
    Sides {
        left: l,
        right: r,
        top: t,
        bottom: b,
    }
}

#[test]
fn padding_shorthand_and_opacity_keys() {
    let sc = scenario(false, 22631);
    let t = theme_of(
        "theme{ item.padding = 5\n item.margin = [3, 4]\n separator.margin = [1, 2, 3, 4]\n shadow.color = #ff0000\n shadow.opacity = 50 }",
        &sc,
    );
    assert_eq!(t.item_padding, sides(5.0, 5.0, 5.0, 5.0));
    assert_eq!(t.item_margin, sides(3.0, 3.0, 4.0, 4.0));
    assert_eq!(t.separator.margin, sides(1.0, 2.0, 3.0, 4.0));
    assert_eq!(t.shadow.unwrap().color.a, alpha(50));
}

#[test]
fn tip_comes_from_settings_then_theme() {
    let sc = scenario(false, 22631);
    let t = theme_of(
        "settings{ tip.enabled = true\n tip.width = 300\n tip.info = [#111111, #222222] }\ntheme{ tip.width = 500 }",
        &sc,
    );
    assert!(t.tip.enabled);
    assert_eq!(t.tip.width, 500.0);
    assert_eq!(t.tip.info.back, hex("#111111"));
    assert_eq!(t.tip.info.text, hex("#222222"));
}

/// Theme source, the alpha it should produce, and the field to read it from.
type Case = (&'static str, fn(&ResolvedTheme) -> u8, u8);

#[test]
fn opacity_table() {
    let sc = scenario(false, 22631);
    let cases: [Case; 7] = [
        (
            "item.back.select = #ff000080\n item.opacity = 50",
            |t| t.item_back.select.a,
            64,
        ),
        (
            "border.color = #00ff00\n border.opacity = 50",
            |t| t.border.unwrap().color.a,
            127,
        ),
        (
            "separator.color = #0000ff\n separator.opacity = 50",
            |t| t.separator.color.a,
            127,
        ),
        (
            "background.color = #11223380\n background.opacity = 50",
            |t| t.background.a,
            64,
        ),
        (
            "item.back.select = #ff0000\n item.opacity = -5",
            |t| t.item_back.select.a,
            0,
        ),
        (
            "item.back.select = #ff000080\n item.opacity = 150",
            |t| t.item_back.select.a,
            128,
        ),
        (
            "shadow.color = #000000\n shadow.opacity = 150",
            |t| t.shadow.unwrap().color.a,
            255,
        ),
    ];
    for (src, get, want) in cases {
        let t = theme_of(&format!("theme{{ {src} }}"), &sc);
        assert_eq!(get(&t), want, "{src}");
    }
}

#[test]
fn malformed_padding_keeps_the_default_and_negative_clamps() {
    let sc = scenario(false, 22631);
    let base = theme_of("", &sc).item_padding;
    for src in ["[1, 2, 3]", "['a', 1]"] {
        let t = theme_of(&format!("theme{{ item.padding = {src} }}"), &sc);
        assert_eq!(t.item_padding, base, "{src}");
    }
    let t = theme_of("theme{ item.padding = -4 }", &sc);
    assert_eq!(t.item_padding, sides(0.0, 0.0, 0.0, 0.0));
}

#[test]
fn font_size_and_weight_are_clamped() {
    let sc = scenario(false, 22631);
    let font = |src: &str| {
        let t = theme_of(&format!("theme{{ {src} }}"), &sc);
        (t.font_size, t.font_weight)
    };
    assert_eq!(font("font.size = 0").0, 1.0);
    assert_eq!(font("font.size = 500").0, 200.0);
    assert_eq!(font("font.weight = 2.6").1, 300);
    assert_eq!(font("font.weight = 0").1, 100);
    assert_eq!(font("font.weight = 12").1, 900);
}

#[test]
fn theme_isdark_sees_the_resolved_dark() {
    let t = theme_of(
        "theme{ name = 'light'\n background.color = theme.isdark ? #000000 : #ffffff }",
        &scenario(true, 22631),
    );
    assert!(!t.dark);
    assert_eq!(t.background, hex("#ffffff"));
}

fn gradient_of(body: &str) -> Option<nss_preview::Gradient> {
    theme_of(&format!("theme{{ {body} }}"), &scenario(false, 22631)).gradient
}

#[test]
fn gradient_resolves() {
    let red = hex("#FF0000");
    let blue = hex("#0000FF");
    let g = gradient_of(
        "background.gradient.enabled = true \
         background.gradient.linear = [0, 100, 0, 50] \
         background.gradient.stop = [[100, #0000FF], [0, #FF0000, 50]]",
    )
    .expect("linear gradient");
    assert_eq!(
        g.shape,
        GradientShape::Linear {
            x1: 0.0,
            x2: 1.0,
            y1: 0.0,
            y2: 0.5
        }
    );
    // Sorted by offset; the opacity multiplies the alpha.
    assert_eq!(g.stops, [(0.0, with_alpha(red, 127)), (1.0, blue)]);

    let t = theme_of(
        "theme{ background.gradient.enabled = true \
         background.gradient.radial = [0.5, 0.5, 0.75, 0.2, 0.2] \
         background.gradient.stop = [[0, #FF0000], [0.5, #00FF00], [1, #0000FF]] }",
        &scenario(false, 22631),
    );
    let g = t.gradient.expect("radial gradient");
    assert_eq!(
        g.shape,
        GradientShape::Radial {
            cx: 0.5,
            cy: 0.5,
            r: 0.75
        }
    );
    assert_eq!(g.stops.len(), 3);
    assert!(t.sources.contains_key("background.gradient.radial.focus"));
}

#[test]
fn gradient_needs_enabled_and_two_stops() {
    let stops = "background.gradient.stop = [[0, #FF0000], [1, #0000FF]]";
    assert!(gradient_of(stops).is_none());
    assert!(gradient_of(&format!("background.gradient.enabled = false {stops}")).is_none());
    assert!(
        gradient_of("background.gradient.enabled = true background.gradient.stop = [0, #FF0000]")
            .is_none()
    );
    assert!(gradient_of(&format!("background.gradient.enabled = true {stops}")).is_some());
}

#[test]
fn huge_gradient_coordinates_stay_finite() {
    let g = gradient_of(
        "background.gradient.enabled = true \
         background.gradient.radial = [1000000000000000000000000000000000000000, -1000000000000000000000000000000000000000, 1000000000000000000000000000000000000000] \
         background.gradient.stop = [[0, #FF0000], [1, #0000FF]]",
    )
    .expect("gradient");
    let GradientShape::Radial { cx, cy, r } = g.shape else {
        panic!("radial");
    };
    for v in [cx, cy, r] {
        assert!(v.is_finite() && v.abs() <= 10.0, "{v}");
    }
}

#[test]
fn effect_tint_comes_from_the_effect_array() {
    let sc = scenario(true, 22631);
    let t = theme_of("theme{ background.effect = [3, #ff0000, 40] }", &sc);
    assert_eq!(t.background_effect, 3);
    assert_eq!(t.effect_tint, Some(with_alpha(hex("#ff0000"), alpha(40))));
    let t = theme_of("theme{ background.effect = [4, #00ff00] }", &sc);
    assert_eq!(t.effect_tint, Some(hex("#00ff00")));
    let t = theme_of("theme{ background.effect = 3 }", &sc);
    assert_eq!(t.effect_tint, None);
}

#[test]
fn theme_values_see_global_variables_and_loc() {
    let td = tempfile::tempdir().unwrap();
    std::fs::write(
        td.path().join("shell.nss"),
        "$bg = #112233\nlang{ face='Arial' }\ntheme{ background.color=$bg font.name=loc.face \
         border.color=nope.fn() }\n$bg2 = $bg\ntheme.item.text.normal = bg2\n",
    )
    .unwrap();
    let t = resolve(&Project::open(td.path()).unwrap(), &Scenario::default());
    let c = Rgba {
        r: 0x11,
        g: 0x22,
        b: 0x33,
        a: 255,
    };
    assert_eq!(t.background, c);
    assert_eq!(t.item_text.normal, c);
    assert_eq!(t.font_name, "Arial");
    assert_eq!(t.notes.len(), 1, "{:?}", t.notes);
    assert!(t.notes[0].contains("`border.color` in shell.nss"));
}

#[test]
fn heavy_theme_values_share_one_time_budget() {
    let heavy = "for(i=0, i<100000, i+=1){ for(j=0, j<100000, j+=1){ j } }";
    let mut text = String::new();
    for i in 0..40 {
        text += &format!("$v{i} = {heavy}\ntheme.item.radius = {heavy}\n");
    }
    let (_td, project) = tmp_project(&text, &[]);
    let started = std::time::Instant::now();
    let t = resolve(&project, &Scenario::default());
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert!(!t.notes.is_empty());
}

#[test]
fn only_a_time_budget_leaves_a_theme_value_out() {
    let sc = Scenario::default();
    let within =
        |budget| resolve_theme_with_budget(&user_project(), &sc, &FakeSystem::new(), budget);
    let none_left = within(Some(std::time::Duration::ZERO));
    assert!(none_left.notes.iter().any(|n| n.contains("time budget")));
    let unlimited = within(None);
    assert!(unlimited.notes.is_empty(), "{:?}", unlimited.notes);
    assert_ne!(unlimited.background, none_left.background);
}

/// Every key of a colour has the ones the menu shows, as they are before the opacity beside them.
#[test]
fn colours_by_key() {
    let sc = scenario(true, 22631);
    let keys = nss_model::keys::key_fields("theme").iter();
    let t = theme_of("theme{ item.text = #112233 }", &sc);
    for field in keys {
        let n = match field.widget {
            nss_model::form::Widget::Color => 1,
            nss_model::form::Widget::ColorList(n) => usize::from(n),
            _ => 0,
        };
        assert_eq!(t.colors_of(field.key).len(), n, "{}", field.key);
    }
    assert_eq!(t.colors_of("item.text"), [hex("#112233")]);
    assert_eq!(t.colors_of("item.text.select.disabled"), [hex("#112233")]);

    let all = [
        ("background.color", "background.opacity", "#112233"),
        ("border.color", "border.opacity", "#112233"),
        ("shadow.color", "shadow.opacity", "#112233"),
        ("separator.color", "separator.opacity", "#112233"),
        ("item.back.select", "item.opacity", "#112233"),
        ("tip.border", "tip.opacity", "#112233"),
        // Of a colour with some of its own.
        ("tip.border", "tip.opacity", "#11223344"),
    ];
    for (key, opacity, color) in all {
        let t = theme_of(&format!("theme{{ {key} = {color} {opacity} = 30 }}"), &sc);
        assert_eq!(t.colors_of(key), [hex(color)], "{key}");
    }
    let t = theme_of(
        "theme{ border.enabled = false tip.info = [#111111, #222222] tip.opacity = 0 }",
        &sc,
    );
    let plain = theme_of("", &sc);
    assert_eq!(t.colors_of("border.color"), plain.colors_of("border.color"));
    assert_eq!(t.colors_of("tip.info"), [hex("#111111"), hex("#222222")]);
}
