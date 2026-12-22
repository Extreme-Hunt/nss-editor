use nss_model::edit::{QuoteStyle, string_literal_styled};
use nss_model::*;
use nss_syntax::{SyntaxKind, SyntaxNode, parse};
use proptest::prelude::*;

#[test]
fn string_value_decoding() {
    assert_eq!(string_value("'a@@b'").as_deref(), Some("a@b"));
    assert_eq!(string_value("'x/*c*/y'").as_deref(), Some("xy"));
    assert_eq!(string_value("'x/*open").as_deref(), Some("x"));
    assert_eq!(
        string_value(r#""q\"\n\x0041é\q\a""#).as_deref(),
        Some("q\"\nAé\"'")
    );
    assert_eq!(string_value(r#""a\zb""#).as_deref(), Some(r"a\zb"));
    assert_eq!(string_value("`b`").as_deref(), Some("b"));
    assert_eq!(string_value("'%PATH%'").as_deref(), Some("%PATH%"));
    assert_eq!(string_value("'@sel.name'"), None);
    assert_eq!(string_value("'@(1)'"), None);
    assert_eq!(
        string_value("'unterminated").as_deref(),
        Some("unterminated")
    );
}

/// A backslash before a character longer than a byte: kept as written, never sliced into.
#[test]
fn unknown_escapes_before_non_ascii() {
    for (token, want) in [
        (r#""D:\Über""#, r"D:\Über"),
        (r#""\é""#, r"\é"),
        ("\"\\😀x\"", "\\😀x"),
        ("\"\\", "\\"),
    ] {
        assert_eq!(string_value(token).as_deref(), Some(want), "{token}");
    }
}

fn value_of(src: &str) -> Option<LiteralValue> {
    let (root, errors) = Root::parse(src);
    assert!(errors.is_empty(), "{src}: {errors:?}");
    let Some(Entry::Assign(a)) = root.entries().next() else {
        panic!("{src}: not an assignment");
    };
    literal_value(&a.value().expect("value"))
}

#[test]
fn literal_values() {
    assert_eq!(value_of("x=12"), Some(LiteralValue::Number(12.0)));
    assert_eq!(value_of("x=-2.5"), Some(LiteralValue::Number(-2.5)));
    assert_eq!(value_of("x=.5"), Some(LiteralValue::Number(0.5)));
    assert_eq!(value_of("x=0x10"), Some(LiteralValue::Number(16.0)));
    assert_eq!(value_of("x=#fff"), Some(LiteralValue::Color("#fff".into())));
    assert_eq!(
        value_of(concat!("x=\\", "uE0F3")),
        Some(LiteralValue::Glyph('\u{E0F3}'))
    );
    assert_eq!(value_of("x='a'"), Some(LiteralValue::Str("a".into())));
    assert_eq!(value_of("x=sel.name"), None);
}

fn round_trips(s: &str, style: QuoteStyle) {
    let lit = string_literal_styled(s, style);
    assert_eq!(string_value(&lit).as_deref(), Some(s), "literal {lit:?}");
    let p = parse(&format!("x={lit}"));
    assert!(p.errors().is_empty(), "literal {lit:?}: {:?}", p.errors());
    let root: SyntaxNode = p.syntax();
    let literals = root
        .descendants()
        .filter(|n| n.kind() == SyntaxKind::LITERAL)
        .count();
    assert_eq!(literals, 1, "literal {lit:?}");
}

proptest! {
    /// Decoding takes any text after a quote.
    #[test]
    fn string_value_never_panics(quote in "[\"'`]", body in r#"([\\@"'`xuU0-9a-f(/*%]|\PC)*"#) {
        let _ = string_value(&format!("{quote}{body}"));
        let _ = string_value(&format!("{quote}{body}{quote}"));
    }

    #[test]
    fn string_literal_round_trips(
        any_s in any::<String>(),
        dense in "[@%/*'\"`\\\\\r\n\t a-z]{0,24}",
    ) {
        for s in [&any_s, &dense] {
            for style in [QuoteStyle::Single, QuoteStyle::Backtick, QuoteStyle::Double] {
                round_trips(s, style);
            }
        }
    }
}
