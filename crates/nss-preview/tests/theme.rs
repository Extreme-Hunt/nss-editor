use nss_eval::{FakeSystem, Rgba, Scenario, builtin_scenarios};
use nss_model::project::Project;
use nss_preview::{ResolvedTheme, Sides, View, resolve_theme};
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

fn line_of(file: &Path, offset: usize) -> usize {
    let text = std::fs::read_to_string(file).unwrap();
    // A node's range can begin with the trivia (line break, indent) before the entry.
    let start = offset + (text[offset..].len() - text[offset..].trim_start().len());
    text[..start].matches('\n').count() + 1
}

fn line_containing(file: &Path, needle: &str) -> usize {
    let text = std::fs::read_to_string(file).unwrap();
    text.lines().position(|l| l.contains(needle)).unwrap() + 1
}

#[test]
fn sources_point_at_lines() {
    let sc = scenario(true, 22631);
    let t = resolve(&user_project(), &sc);

    let bg = &t.sources["background.color"];
    assert!(bg.file.ends_with("imports/theme.nss") || bg.file.ends_with(r"imports\theme.nss"));
    assert_eq!(
        line_of(&bg.file, usize::from(bg.range.start())),
        line_containing(&bg.file, "color = default")
    );

    let sel = &t.sources["item.back.select"];
    assert!(sel.file.ends_with("catppuccin-macchiato-blue.nss"));
    assert_eq!(
        line_of(&sel.file, usize::from(sel.range.start())),
        line_containing(&sel.file, "select = #494d64")
    );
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
