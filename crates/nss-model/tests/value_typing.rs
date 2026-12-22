//! Typing a value one character at a time: whatever the intermediate text, only the value's own
//! bytes may change, and a text that is not one complete value is refused.

use nss_model::edit::{
    EditError, NewValue, TextEdit, apply_edits, check_value, remove_property, set_decl_value,
    set_property,
};
use nss_model::form::{
    FieldSpec, FieldState, Literal, field_edits, field_state, fields_for, key_edits,
};
use nss_model::keys::key_fields;
use nss_model::section_edit::{key_sites, set_key};
use nss_model::*;

/// Everything the review typed, and the shapes that used to swallow or leave text.
const TYPED: &[&str] = &[
    "sel.count>0 and sel.type==1",
    "sel.count>0 and str.len(sel.name)>2",
    "sel.count>0 and sel.name=='x'",
    "str.len(x)",
    "[1]",
    "[\\uE0F3, #ff0000, 12]",
    "(a)",
    "'hi'",
    "'it''s'",
    "`a@(b('c'))d`",
    "\"a\\\"b\"",
    "a // b",
    "a /* b */",
    "a ? b : c",
    "!key.shift()",
    "-1.5",
    "color.rgb(1,2,3)",
    "{ a = 1 }",
    "{ a } + 1",
    "a b",
    "a cmd='z'",
    "a) item(b",
    "1 }",
    "$b",
    "@x",
    "",
    "  ",
];

type Plan = Box<dyn Fn(&Root, &str) -> Result<Vec<TextEdit>, EditError>>;

/// A text split into what is before the value, the value and what is after it, and the way a
/// form writes that value.
struct Case {
    before: &'static str,
    value: &'static str,
    after: &'static str,
    plan: Plan,
}

fn spec(e: &Entry, name: &str) -> &'static FieldSpec {
    fields_for(e.kind_name())
        .into_iter()
        .find(|f| f.name == name)
        .unwrap()
}

fn property(name: &'static str) -> Plan {
    Box::new(move |root, raw| {
        let e = root.entries().next().unwrap();
        field_edits(root, &e, spec(&e, name), &FieldState::Expr(raw.into()))
    })
}

fn decl() -> Plan {
    Box::new(|root, raw| set_decl_value(&root.entries().next().unwrap(), raw))
}

fn key(section: &'static str, key: &'static str) -> Plan {
    Box::new(move |root, raw| {
        let field = key_fields(section).iter().find(|f| f.key == key).unwrap();
        let site = key_sites(root, section)
            .into_iter()
            .rfind(|s| s.canonical == key);
        key_edits(
            root,
            section,
            field,
            site.as_ref(),
            &FieldState::Expr(raw.into()),
        )
    })
}

fn cases() -> Vec<Case> {
    let case = |before, value, after, plan| Case {
        before,
        value,
        after,
        plan,
    };
    vec![
        case(
            "item(title=",
            "a",
            " image=\\uE0F3 where=sel.count>1 cmd='x')\nitem(title='second' cmd='y')\n",
            property("title"),
        ),
        // The next token touches the value.
        case(
            "item(title=",
            "'a'",
            "cmd='b')\nitem(title='c')\n",
            property("title"),
        ),
        case(
            "menu(where=",
            "a",
            "){\n\titem(title='x')\n}\n",
            property("where"),
        ),
        case("$a = ", "1", "\n$b = 2\nitem(title='x' cmd='y')\n", decl()),
        case("$a=", "1", "$b=2 // c\n", decl()),
        case(
            "@img = ",
            "#fff",
            "\n@other = '<svg/>'\nitem(title='x')\n",
            decl(),
        ),
        case(
            "theme{\n  background.color = ",
            "#fff",
            "\n  border.size = 2\n}\nitem(title='x' cmd='y')\n",
            key("theme", "background.color"),
        ),
        case(
            "settings.showdelay=",
            "200",
            "\nsettings.priority=1\n",
            key("settings", "showdelay"),
        ),
    ]
}

/// The value of `text` in the case's place, if everything outside it is untouched. A blank
/// before what follows is allowed where the text had none.
fn value_in<'t>(c: &Case, text: &'t str) -> &'t str {
    text.strip_prefix(c.before)
        .and_then(|t| t.strip_suffix(c.after))
        .unwrap_or_else(|| {
            panic!(
                "text outside the value changed\nbefore {}\nafter  {text}",
                [c.before, c.value, c.after].concat()
            )
        })
}

#[test]
fn typing_never_touches_anything_else() {
    for c in cases() {
        for typed in TYPED {
            let mut text = [c.before, c.value, c.after].concat();
            let clean = Root::parse(&text).1.len();
            let mut last = c.value.to_string();
            let ends = typed.char_indices().map(|(i, ch)| i + ch.len_utf8());
            // Then backspaced away again.
            let ends: Vec<usize> = ends.collect();
            for end in ends.iter().chain(ends.iter().rev()) {
                let raw = &typed[..*end];
                let (root, _) = Root::parse(&text);
                match (c.plan)(&root, raw) {
                    Ok(edits) => {
                        assert!(edits.len() <= 1);
                        text = apply_edits(&text, &edits).unwrap();
                        last = raw.trim().to_string();
                    }
                    Err(EditError::InvalidValue(why)) => assert!(!why.is_empty()),
                    Err(e) => panic!("{raw:?} on {text:?}: {e}"),
                }
                assert_eq!(value_in(&c, &text).trim_end(), last, "{raw:?}");
                assert_eq!(Root::parse(&text).1.len(), clean, "{raw:?} in {text:?}");
            }
        }
    }
}

#[test]
fn a_complete_value_is_written() {
    for c in cases() {
        for typed in ["str.len(x)", "[1]", "a ? b : c", "'hi'", " x "] {
            let text = [c.before, c.value, c.after].concat();
            let edits = (c.plan)(&Root::parse(&text).0, typed).unwrap();
            let out = apply_edits(&text, &edits).unwrap();
            assert_eq!(value_in(&c, &out).trim_end(), typed.trim());
        }
    }
}

#[test]
fn check_value_says_why() {
    for (raw, why) in [
        ("", "there is no value"),
        ("a // b", "a comment can't be part of a value"),
        ("a /* b */", "a comment can't be part of a value"),
        ("// b", "expected a value"),
        ("sel.", "unexpected `.` after the value"),
        ("a = 1", "unexpected `=` after the value"),
        ("a b", "unexpected `b` after the value"),
        ("f(", "expected `)`"),
        ("[1", "expected `]`"),
        ("'x", "unterminated string"),
        ("a ? b", "expected `:` in conditional expression"),
        ("a &&", "expected a value"),
        ("{ a } + 1", "nothing can follow a `{ }` block"),
    ] {
        assert_eq!(
            check_value(raw),
            Err(EditError::InvalidValue(why.into())),
            "{raw}"
        );
    }
    assert_eq!(check_value(" f(a /* b */, 1) "), Ok("f(a /* b */, 1)"));
}

#[test]
fn the_same_text_is_no_edit() {
    let (root, _) = Root::parse("item(title=a &&)\n$x = 1\n");
    let e: Vec<Entry> = root.entries().collect();
    assert_eq!(set_decl_value(&e[1], " 1 ").unwrap(), []);
}

/// The new state of `name` on the first entry of `src`.
fn set(src: &str, name: &str, new: FieldState) -> Result<String, EditError> {
    let (root, _) = Root::parse(src);
    let e = root.entries().next().unwrap();
    field_edits(&root, &e, spec(&e, name), &new).map(|edits| apply_edits(src, &edits).unwrap())
}

#[test]
fn a_value_that_took_other_text_is_not_replaced_or_removed() {
    // `where` has taken `cmd`, `image` has taken `title`, the string has taken everything.
    for (src, name) in [
        ("item(where=a && cmd='c')", "where"),
        ("item(where=f( cmd='c')\nitem(title='x')", "where"),
        ("item(image= title='a')", "image"),
        ("item(where=sel. cmd='c')", "where"),
        ("item(title='a cmd=b)\nitem(cmd=c)", "title"),
    ] {
        for new in [
            FieldState::Unset,
            FieldState::Expr("x".into()),
            FieldState::Literal(Literal::Text("x".into())),
        ] {
            assert_eq!(set(src, name, new), Err(EditError::BrokenValue), "{src}");
        }
    }
    let src = "theme{\n  background.color = \n  border.size = 2\n}\n";
    let plan = key("theme", "background.color");
    assert_eq!(
        plan(&Root::parse(src).0, "#fff"),
        Err(EditError::BrokenValue)
    );
    let src = "$a = \n$b = 2\n";
    assert_eq!(
        decl()(&Root::parse(src).0, "1"),
        Err(EditError::BrokenValue)
    );
    // With nothing after it the missing value can be filled in.
    assert_eq!(
        set(
            "item(title='a' image=)",
            "image",
            FieldState::Expr("b".into())
        )
        .unwrap(),
        "item(title='a' image=b)"
    );
}

#[test]
fn literals_never_break_out_of_their_value() {
    let after = " cmd='x')\nitem(title='second')\n";
    for quote in ["'", "`", "\""] {
        for typed in [
            "it's \"a\" `b` c",
            "100%",
            "a/*b*/",
            "C:\\x\\",
            "me@home",
            "@(",
            "a\"\\",
        ] {
            let mut text = format!("item(title={quote}{quote}{after}");
            for (i, ch) in typed.char_indices() {
                let now = &typed[..i + ch.len_utf8()];
                let new = FieldState::Literal(Literal::Text(now.into()));
                text = set(&text, "title", new.clone()).unwrap();
                assert!(text.starts_with("item(title="), "{text}");
                assert!(text.ends_with(after), "{text}");
                let (root, errors) = Root::parse(&text);
                assert!(errors.is_empty(), "{text}");
                let e = root.entries().next().unwrap();
                assert_eq!(field_state(&e, spec(&e, "title")), new, "{text}");
            }
        }
    }
    // A glyph beyond the BMP needs the long form.
    let glyph = FieldState::Literal(Literal::Glyph('\u{1F600}'));
    assert_eq!(
        set("item(image=\\uE0F3)", "image", glyph).unwrap(),
        "item(image=\\U0001F600)"
    );
    // `inf` would be read back as a name.
    for n in [f64::INFINITY, f64::NAN] {
        let n = FieldState::Literal(Literal::Number(n));
        assert!(matches!(
            set("item(pos=1)", "pos", n),
            Err(EditError::InvalidValue(_))
        ));
    }
}

fn first_item(src: &str) -> Item {
    match Root::parse(src).0.entries().next() {
        Some(Entry::Item(i)) => i,
        e => panic!("{e:?}"),
    }
}

/// `name` of the first item set to `value` (added when it has none).
fn with(src: &str, name: &str, value: NewValue) -> String {
    apply_edits(src, &set_property(&first_item(src), name, value).unwrap()).unwrap()
}

#[test]
fn a_new_property_is_not_taken_by_an_unfinished_one() {
    let cmd = || NewValue::Raw("'c'".into());
    for (src, want) in [
        ("item(title='x' image=)", "item(title='x' cmd='c' image=)"),
        (
            "item(title='x' where=a &&)",
            "item(title='x' cmd='c' where=a &&)",
        ),
        ("item(image=)", "item(cmd='c' image=)"),
        (
            "item(title='x' where=sel.)",
            "item(title='x' cmd='c' where=sel.)",
        ),
        (
            "item(\r\n\ttitle='x'\r\n\timage= // todo\r\n)",
            "item(\r\n\ttitle='x'\r\n\tcmd='c'\r\n\timage= // todo\r\n)",
        ),
    ] {
        assert_eq!(with(src, "cmd", cmd()), want);
    }
}

#[test]
fn a_new_key_is_not_taken_by_an_unfinished_one() {
    let field = key_fields("theme")
        .iter()
        .find(|f| f.key == "font.size")
        .unwrap();
    for (src, want) in [
        (
            "theme{\n\tdark = true\n\tborder.size = \n}\n",
            "theme{\n\tdark = true\n\tfont.size = 9\n\tborder.size = \n}\n",
        ),
        ("$x =\n", "theme{\n    font.size = 9\n}\n$x =\n"),
    ] {
        let edits = set_key(&Root::parse(src).0, "theme", field, "9").unwrap();
        assert_eq!(apply_edits(src, &edits).unwrap(), want);
    }
}

#[test]
fn words_stay_apart_without_blanks_between_properties() {
    let src = "item(image=x title='a'cmd='b')";
    assert_eq!(
        apply_edits(src, &remove_property(&first_item(src), "title")).unwrap(),
        "item(image=x cmd='b')"
    );
    assert_eq!(
        with(src, "title", NewValue::Raw("name".into())),
        "item(image=x title=name cmd='b')"
    );
    assert_eq!(
        with("item(image='x'admin=1)", "image", NewValue::Bare),
        "item(image admin=1)"
    );
    // Nothing to keep apart: nothing added.
    assert_eq!(
        with(src, "title", NewValue::Raw("'c'".into())),
        "item(image=x title='c'cmd='b')"
    );
    assert_eq!(
        apply_edits(
            "item(title='a'cmd='b')",
            &remove_property(&first_item("item(title='a'cmd='b')"), "title")
        )
        .unwrap(),
        "item(cmd='b')"
    );
}
