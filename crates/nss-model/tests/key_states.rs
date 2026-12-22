use nss_model::Root;
use nss_model::edit::apply_edits;
use nss_model::form::{
    ChoiceStyle, FieldState, Literal, Stop, key_edits, render_literal, value_state,
};
use nss_model::keys::{KeyField, key_fields};
use nss_model::section_edit::{KeySite, key_sites};
use std::path::{Path, PathBuf};

const THEME: &str = include_str!("../../nss-syntax/tests/fixtures/user/imports/theme.nss");
const MACCHIATO: &str =
    include_str!("../../nss-syntax/tests/fixtures/user/themes/catppuccin-macchiato-blue.nss");

fn field(section: &str, key: &str) -> &'static KeyField {
    key_fields(section)
        .iter()
        .find(|f| f.key == key)
        .expect("a catalog field")
}

fn site_of(root: &Root, section: &str, key: &str) -> Option<KeySite> {
    key_sites(root, section)
        .into_iter()
        .rfind(|s| s.canonical == key)
}

/// The state of `key` (the last site) in `src`.
fn state(src: &str, section: &str, key: &str) -> FieldState {
    let (root, _) = Root::parse(src);
    let f = field(section, key);
    let site = site_of(&root, section, key).expect("a site");
    value_state(site.value.as_ref(), &f.widget, f.default_word)
}

/// `key_edits` for `new` applied to `src`.
fn write(src: &str, section: &str, key: &str, new: &FieldState) -> String {
    let (root, _) = Root::parse(src);
    let f = field(section, key);
    let site = site_of(&root, section, key);
    let edits = key_edits(&root, section, f, site.as_ref(), new).unwrap();
    assert!(!edits.is_empty(), "key_edits planned nothing");
    apply_edits(src, &edits).expect("edits apply")
}

/// The value text of `key` once `lit` is rendered over the current value.
fn render(src: &str, key: &str, lit: &Literal) -> String {
    let (root, _) = Root::parse(src);
    let site = site_of(&root, "theme", key).expect("a site");
    render_literal(&root, key, lit, site.value.as_ref())
}

fn lit(l: Literal) -> FieldState {
    FieldState::Literal(l)
}

fn expr(s: &str) -> FieldState {
    FieldState::Expr(s.into())
}

#[test]
fn default_and_expr_states() {
    assert_eq!(
        state(THEME, "theme", "background.color"),
        lit(Literal::Default("default".into()))
    );
    assert_eq!(
        state(THEME, "theme", "background.opacity"),
        expr("sys.is11 ? default : 65")
    );
    assert_eq!(
        state(THEME, "theme", "background.effect"),
        lit(Literal::Default("default".into()))
    );
    let src = "theme{ background{ effect = [3, #000, 50] } }";
    assert_eq!(
        state(src, "theme", "background.effect"),
        expr("[3, #000, 50]")
    );
    // `auto`, as written.
    assert_eq!(
        state("theme.font.size = Auto", "theme", "font.size"),
        lit(Literal::Default("Auto".into()))
    );
    // Only where the key takes the word.
    assert_eq!(
        state("theme.item.radius = default", "theme", "item.radius"),
        expr("default")
    );
    // A choice that lists the word reads as that choice.
    assert_eq!(
        state("theme{ dark = default }", "theme", "dark"),
        lit(Literal::Choice("default".into(), ChoiceStyle::Ident))
    );
    assert_eq!(
        state(THEME, "theme", "dark"),
        lit(Literal::Choice("true".into(), ChoiceStyle::Ident))
    );
    // Choosing "default" writes the bare word.
    let out = write(
        MACCHIATO,
        "theme",
        "background.color",
        &lit(Literal::Default("default".into())),
    );
    assert_eq!(
        out,
        MACCHIATO.replacen("color = #24273a", "color = default", 1)
    );
}

#[test]
fn color_states() {
    let src = "theme{ background{ color = #24273A } }";
    assert_eq!(
        state(src, "theme", "background.color"),
        lit(Literal::Color("#24273A".into()))
    );
    // The editor writes lowercase; the token keeps its uppercase.
    assert_eq!(
        render(src, "background.color", &Literal::Color("#ff273a".into())),
        "#FF273A"
    );
    let out = write(
        src,
        "theme",
        "background.color",
        &lit(Literal::Color("#ff273a".into())),
    );
    assert_eq!(out, "theme{ background{ color = #FF273A } }");
    // Alpha below 255 adds two digits; a new key is lowercase `#rrggbb`.
    let out = write(
        "theme{ }",
        "theme",
        "border.color",
        &lit(Literal::Color("#FFF".into())),
    );
    assert_eq!(out, "theme{\n    border.color = #ffffff\n}");
    let out = write(
        src,
        "theme",
        "background.color",
        &lit(Literal::Color("#ff273a80".into())),
    );
    assert_eq!(out, "theme{ background{ color = #FF273A80 } }");
    for v in ["color.red", "#fff.opacity(50)", "rgb(1, 2, 3)", "#12345a7"] {
        let src = format!("theme.background.color = {v}");
        assert_eq!(state(&src, "theme", "background.color"), expr(v), "{v}");
    }
}

#[test]
fn color_lists() {
    let src = "theme{ image{ color = [#cad3f5, #8AADF4, #24273a] } }";
    let colors = |c: [&str; 3]| lit(Literal::Colors(c.map(String::from).to_vec()));
    assert_eq!(
        state(src, "theme", "image.color"),
        colors(["#cad3f5", "#8AADF4", "#24273a"])
    );
    let out = write(
        src,
        "theme",
        "image.color",
        &colors(["#cad3f5", "#0000ff", "#24273a"]),
    );
    assert_eq!(out, "theme{ image{ color = [#cad3f5, #0000FF, #24273a] } }");
    for v in ["[#fff, #000]", "[#fff, #000, 1]", "[#fff #000 #111]"] {
        let src = format!("theme.image.color = {v}");
        assert_eq!(state(&src, "theme", "image.color"), expr(v), "{v}");
    }
    let src = "settings{ tip.primary = [#fff,#000] }";
    assert_eq!(
        state(src, "settings", "tip.primary"),
        lit(Literal::Colors(vec!["#fff".into(), "#000".into()]))
    );
}

#[test]
fn sides_arity() {
    for (v, sides) in [
        ("4", vec![4.0]),
        ("[4,2]", vec![4.0, 2.0]),
        ("[1, 2, 3, 4]", vec![1.0, 2.0, 3.0, 4.0]),
        ("[1,2,3,4]", vec![1.0, 2.0, 3.0, 4.0]),
    ] {
        let src = format!("theme{{ item{{ padding = {v} }} }}");
        let s = state(&src, "theme", "item.padding");
        assert_eq!(s, lit(Literal::Sides(sides.clone())), "{v}");
        assert_eq!(render(&src, "item.padding", &Literal::Sides(sides)), v);
    }
    for v in ["[1,2,3]", "[1]", "[1, x]", "4.0", "[1,2,]", "[ 1,2]"] {
        let src = format!("theme.item.padding = {v}");
        assert_eq!(state(&src, "theme", "item.padding"), expr(v), "{v}");
    }
    // The arity the user chose is kept.
    let src = "theme{ item{ padding = 4 } }";
    let out = write(
        src,
        "theme",
        "item.padding",
        &lit(Literal::Sides(vec![4.0, 2.0])),
    );
    assert_eq!(out, "theme{ item{ padding = [4, 2] } }");
    let out = write(
        "theme.item.padding = [1,2]",
        "theme",
        "item.padding",
        &lit(Literal::Sides(vec![1.0, 2.0, 3.0, 4.0])),
    );
    assert_eq!(out, "theme.item.padding = [1,2,3,4]");
    let out = write(
        "theme.item.padding = [1,2]",
        "theme",
        "item.padding",
        &lit(Literal::Sides(vec![7.0])),
    );
    assert_eq!(out, "theme.item.padding = 7");
}

#[test]
fn stops_forms() {
    let stop = |offset: f64, color: &str, opacity: Option<f64>| Stop {
        offset,
        color: color.into(),
        opacity,
    };
    let key = "background.gradient.stop";
    for (v, stops) in [
        ("[0, #fff]", vec![stop(0.0, "#fff", None)]),
        (
            "[[0,#fff],[1,#000,50]]",
            vec![stop(0.0, "#fff", None), stop(1.0, "#000", Some(50.0))],
        ),
        (
            "[[0.5, #fff, 20], [1, #000]]",
            vec![stop(0.5, "#fff", Some(20.0)), stop(1.0, "#000", None)],
        ),
    ] {
        let src = format!("theme.background.gradient.stop = {v}");
        assert_eq!(
            state(&src, "theme", key),
            lit(Literal::Stops(stops.clone())),
            "{v}"
        );
        assert_eq!(render(&src, key, &Literal::Stops(stops)), v);
    }
    for v in [
        "[#fff, 0]",
        "[0]",
        "[0, #fff, 1, 2]",
        "[[0, #fff], 1]",
        "[]",
        "[[0, #fff]]",
        "[0, color.red]",
    ] {
        let src = format!("theme.background.gradient.stop = {v}");
        assert_eq!(state(&src, "theme", key), expr(v), "{v}");
    }
    // One stop is one array; several are nested.
    let src = "theme.background.gradient.stop = [0, #fff]";
    let two = lit(Literal::Stops(vec![
        stop(0.0, "#fff", None),
        stop(1.0, "#000000", Some(50.0)),
    ]));
    assert_eq!(
        write(src, "theme", key, &two),
        "theme.background.gradient.stop = [[0, #fff], [1, #000000, 50]]"
    );
    let src = "theme.background.gradient.stop = [[0,#fff],[1,#000,50]]";
    let one = lit(Literal::Stops(vec![stop(0.0, "#fff", None)]));
    assert_eq!(
        write(src, "theme", key, &one),
        "theme.background.gradient.stop = [0,#fff]"
    );
}

#[test]
fn key_edits_rules() {
    let src = "theme{ font{ size = 15 } }";
    let (root, _) = Root::parse(src);
    let f = field("theme", "font.size");
    let site = site_of(&root, "theme", "font.size");
    let same = lit(Literal::Number(15.0));
    assert!(
        key_edits(&root, "theme", f, site.as_ref(), &same)
            .unwrap()
            .is_empty()
    );
    // `Bare` and `Block` never apply.
    for new in [FieldState::Bare, FieldState::Block("{}".into())] {
        assert!(
            key_edits(&root, "theme", f, site.as_ref(), &new)
                .unwrap()
                .is_empty()
        );
    }
    // Unset removes; a value in place; a new key goes in with `set_key`.
    assert_eq!(
        write(src, "theme", "font.size", &FieldState::Unset),
        "theme{ font{ } }"
    );
    assert_eq!(
        write(src, "theme", "font.size", &expr("sys.dpi > 1 ? 16 : 15")),
        "theme{ font{ size = sys.dpi > 1 ? 16 : 15 } }"
    );
    assert_eq!(
        write(src, "theme", "font.weight", &lit(Literal::Number(3.0))),
        "theme{ font{ size = 15 weight = 3 } }"
    );
    // Unset of an absent key plans nothing.
    let none = key_edits(
        &root,
        "theme",
        field("theme", "font.weight"),
        None,
        &FieldState::Unset,
    )
    .unwrap();
    assert!(none.is_empty());
    // A namespaced choice keeps its namespace.
    let src = "theme{ view = view.small }";
    assert_eq!(
        state(src, "theme", "view"),
        lit(Literal::Choice("small".into(), ChoiceStyle::Namespaced))
    );
    assert_eq!(
        write(
            src,
            "theme",
            "view",
            &lit(Literal::Choice("large".into(), ChoiceStyle::Namespaced))
        ),
        "theme{ view = view.large }"
    );
}

#[test]
fn new_key_strings_use_the_sections_quote() {
    let text = |s: &str| lit(Literal::Text(s.into()));
    // The section's strings decide.
    let out = write(
        "theme{ name = \"modern\" }",
        "theme",
        "font.name",
        &text("Segoe UI"),
    );
    assert!(out.contains("font.name = \"Segoe UI\""), "{out}");
    // The key's own strings come first: the winning site is no string, an earlier one is.
    let src = "theme{ name = \"modern\" font.name = 'A' font.name = sys.x }";
    assert_eq!(
        write(src, "theme", "font.name", &text("B")),
        "theme{ name = \"modern\" font.name = 'A' font.name = 'B' }"
    );
    // No strings at all: `'`.
    let out = write("theme{ dark = true }", "theme", "font.name", &text("C"));
    assert!(out.contains("font.name = 'C'"), "{out}");
}

fn nss_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let p = entry.unwrap().path();
        if p.is_dir() {
            nss_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "nss") {
            out.push(p);
        }
    }
}

#[test]
fn catalog_roundtrip() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures");
    let mut files = Vec::new();
    nss_files(&base.join("user"), &mut files);
    nss_files(&base.join("upstream"), &mut files);
    let (mut sites, mut literals) = (0, 0);
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap();
        let (root, _) = Root::parse(&text);
        for section in ["theme", "settings"] {
            for site in key_sites(&root, section) {
                let Some(f) = key_fields(section).iter().find(|f| f.key == site.canonical) else {
                    continue;
                };
                sites += 1;
                let at = format!("{} {}", path.display(), site.written);
                let state = value_state(site.value.as_ref(), &f.widget, f.default_word);
                assert!(
                    key_edits(&root, section, f, Some(&site), &state)
                        .unwrap()
                        .is_empty(),
                    "{at}: {state:?}"
                );
                if let FieldState::Literal(l) = &state {
                    literals += 1;
                    let v = site.value.as_ref().expect("a literal has a value");
                    assert_eq!(
                        render_literal(&root, f.key, l, Some(v)),
                        v.text().to_string(),
                        "{at}"
                    );
                }
            }
        }
    }
    assert!(sites > 40, "{sites} sites");
    assert!(literals > 30, "{literals} literals");
}
