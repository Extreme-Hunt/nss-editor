use nss_model::edit::{EditError, apply_edits};
use nss_model::keys::{KeyField, key_fields};
use nss_model::section_edit::*;
use nss_model::{AstNode, Root, flatten};

const MACCHIATO: &str =
    include_str!("../../nss-syntax/tests/fixtures/user/themes/catppuccin-macchiato-blue.nss");
const SHELL: &str = include_str!("../../nss-syntax/tests/fixtures/user/shell.nss");

fn field(section: &str, key: &str) -> &'static KeyField {
    key_fields(section)
        .iter()
        .find(|f| f.key == key)
        .expect("a catalog field")
}

/// `set_key` applied to `src`.
fn set(src: &str, section: &str, key: &str, raw: &str) -> String {
    let (root, _) = Root::parse(src);
    let edits = set_key(&root, section, field(section, key), raw).unwrap();
    assert!(!edits.is_empty(), "set_key planned nothing");
    apply_edits(src, &edits).expect("edits apply")
}

fn site(src: &str, section: &str, written: &str) -> KeySite {
    key_sites(&Root::parse(src).0, section)
        .into_iter()
        .find(|s| s.written == written)
        .expect("a site")
}

fn crlf_bom(src: &str) -> String {
    format!("\u{FEFF}{}", src.replace('\n', "\r\n"))
}

#[test]
fn sites_cover_all_forms() {
    let (root, _) = Root::parse("theme{ a{ b=1 } } theme.a.c=2 theme{ a.d=3 }");
    let sites: Vec<(String, String)> = key_sites(&root, "theme")
        .into_iter()
        .map(|s| (s.canonical, s.written))
        .collect();
    let pair = |a: &str| (a.to_string(), a.to_string());
    assert_eq!(sites, vec![pair("a.b"), pair("a.c"), pair("a.d")]);
}

#[test]
fn sites_keep_written_spelling() {
    let src = "Theme{ item{ Text{ normal-disabled = #fff } } } theme = \"modern\" settings{ x=1 }";
    let sites = key_sites(&Root::parse(src).0, "theme");
    let got: Vec<(&str, &str)> = sites
        .iter()
        .map(|s| (s.canonical.as_str(), s.written.as_str()))
        .collect();
    assert_eq!(
        got,
        vec![
            ("item.text.normal.disabled", "item.Text.normal-disabled"),
            ("name", ""),
        ]
    );
    assert_eq!(
        sites[1].value.as_ref().unwrap().text().to_string(),
        "\"modern\""
    );
    // The preview sees the bare form too.
    let flat = flatten(&Root::parse(src).0, "theme");
    assert_eq!(flat.last().unwrap().path, vec!["name".to_string()]);
}

#[test]
fn set_into_existing_block() {
    let src = "theme{\n\tfont{\n\t\tname = \"X\"\n\t}\n}";
    assert_eq!(
        set(src, "theme", "font.size", "14"),
        "theme{\n\tfont{\n\t\tname = \"X\"\n\t\tsize = 14\n\t}\n}"
    );
}

#[test]
fn set_into_dotted_block() {
    let src = "theme{ name = \"modern\" }\ntheme.item{\n  opacity = 1\n}\n";
    assert_eq!(
        set(src, "theme", "item.radius", "2"),
        "theme{ name = \"modern\" }\ntheme.item{\n  opacity = 1\n  radius = 2\n}\n"
    );
}

#[test]
fn set_into_empty_block() {
    let src = "theme{\n\tfont{\n\t}\n}\n";
    assert_eq!(
        set(src, "theme", "font.size", "14"),
        "theme{\n\tfont{\n\t\tsize = 14\n\t}\n}\n"
    );
}

#[test]
fn add_key_keeps_comments() {
    let name = "\t\tname = \"JetBrainsMono NF\"\n";
    let want = MACCHIATO.replacen(name, &format!("{name}\t\tsize = 14\n"), 1);
    assert_ne!(want, MACCHIATO);
    assert_eq!(set(MACCHIATO, "theme", "font.size", "14"), want);
    let copy = crlf_bom(MACCHIATO);
    assert_eq!(set(&copy, "theme", "font.size", "14"), crlf_bom(&want));
}

#[test]
fn add_key_after_comments_only() {
    let src = "theme{\n\tfont{\n\t\t// size = 14\n\t}\n}\n";
    assert_eq!(
        set(src, "theme", "font.size", "12"),
        "theme{\n\tfont{\n\t\t// size = 14\n\t\tsize = 12\n\t}\n}\n"
    );
}

#[test]
fn set_dotted_when_no_block() {
    let src = "theme{ name = \"modern\" }";
    let out = set(src, "theme", "shadow.size", "5");
    assert_eq!(out, "theme{ name = \"modern\" shadow.size = 5 }");
    let (root, errors) = Root::parse(&out);
    assert!(errors.is_empty());
    assert_eq!(root.entries().count(), 1);
    let keys: Vec<String> = key_sites(&root, "theme")
        .into_iter()
        .map(|s| s.canonical)
        .collect();
    assert_eq!(keys, vec!["name", "shadow.size"]);
}

#[test]
fn set_new_section() {
    let src = "menu(title='a'){}\n";
    assert_eq!(
        set(src, "settings", "tip.width", "300"),
        "menu(title='a'){}\nsettings{\n    tip.width = 300\n}\n"
    );
    let crlf = "\u{FEFF}menu(title='a'){}\r\n";
    assert_eq!(
        set(crlf, "settings", "showdelay", "300"),
        "\u{FEFF}menu(title='a'){}\r\nsettings{\r\n    showdelay = 300\r\n}\r\n"
    );
}

#[test]
fn spacing_follows_siblings() {
    let last = "    tip.enabled=true\n";
    let want = SHELL.replacen(last, &format!("{last}    tip.width=300\n"), 1);
    assert_ne!(want, SHELL);
    assert_eq!(set(SHELL, "settings", "tip.width", "300"), want);
}

#[test]
fn spacing_falls_back_to_the_file() {
    let src = "settings{ priority=1 }\ntheme{\n}\n";
    assert_eq!(
        set(src, "theme", "font.size", "9"),
        "settings{ priority=1 }\ntheme{\n    font.size=9\n}\n"
    );
}

#[test]
fn value_only_replaced() {
    let s = site(MACCHIATO, "theme", "item.text.normal-disabled");
    assert_eq!(s.canonical, "item.text.normal.disabled");
    let edits = set_key_value(&s, "#ffffff").unwrap();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].range, s.value.as_ref().unwrap().text_range());
    let want = MACCHIATO.replacen("normal-disabled = #a5adcb", "normal-disabled = #ffffff", 1);
    assert_eq!(apply_edits(MACCHIATO, &edits).unwrap(), want);
    // The first `normal-disabled` in the file is item.text's.
    assert!(
        s.assign.syntax().text_range().start()
            < site(MACCHIATO, "theme", "symbol.normal-disabled")
                .assign
                .syntax()
                .text_range()
                .start()
    );
}

#[test]
fn remove_takes_line() {
    let src = "theme{\n\tsize = 1 // big\n\tcolor = #fff\n}\n";
    let s = site(src, "theme", "size");
    assert_eq!(
        apply_edits(src, &remove_key(&s)).unwrap(),
        "theme{\n\tcolor = #fff\n}\n"
    );
}

#[test]
fn set_new_section_rejects_multi_value_raw() {
    for src in ["menu(title='a'){}\n", "theme{\n\tfont{\n\t}\n}\n"] {
        let (root, _) = Root::parse(src);
        for raw in ["1 other = 2", "", "1 }", "1\nx = 2"] {
            for (section, key) in [("settings", "tip.width"), ("theme", "font.size")] {
                assert!(
                    matches!(
                        set_key(&root, section, field(section, key), raw),
                        Err(EditError::InvalidValue(_))
                    ),
                    "{raw:?} for {section}.{key} in {src:?}"
                );
            }
        }
    }
}

#[test]
fn set_skips_a_section_without_a_block() {
    // Past the parser's depth limit a section keeps its key but gets no block: the key goes
    // into the deepest block that has one.
    let depth = 140;
    let src = format!("theme{{{}{}}}", "a{".repeat(depth), "}".repeat(depth));
    let field = KeyField {
        key: "x",
        write_as: Box::leak(format!("{}x", "a.".repeat(depth)).into_boxed_str()),
        ..*field("theme", "font.size")
    };
    let (root, _) = Root::parse(&src);
    let edits = set_key(&root, "theme", &field, "1").unwrap();
    assert_eq!(edits.len(), 1, "planned nothing");
    assert!(edits[0].insert.contains(".x = 1"), "{:?}", edits[0].insert);
}
