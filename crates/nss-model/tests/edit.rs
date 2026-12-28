use nss_model::edit::*;
use nss_model::*;

fn te(start: u32, end: u32, insert: &str) -> TextEdit {
    TextEdit {
        range: rowan::TextRange::new(start.into(), end.into()),
        insert: insert.into(),
    }
}

fn string_literal(s: &str) -> String {
    string_literal_styled(s, QuoteStyle::Single)
}

fn r(start: u32, end: u32) -> rowan::TextRange {
    rowan::TextRange::new(start.into(), end.into())
}

#[test]
fn map_range_cases() {
    // Before the range: it shifts by the length change.
    assert_eq!(map_range(r(10, 20), &[te(0, 2, "abcde")]), Some(r(13, 23)));
    assert_eq!(map_range(r(10, 20), &[te(3, 3, "xy")]), Some(r(12, 22)));
    assert_eq!(map_range(r(10, 20), &[te(0, 4, "")]), Some(r(6, 16)));
    // An insert right at the start counts as before it.
    assert_eq!(map_range(r(10, 20), &[te(10, 10, "ab")]), Some(r(12, 22)));
    // After the range (or at its end): unchanged.
    assert_eq!(map_range(r(10, 20), &[te(20, 20, "zz")]), Some(r(10, 20)));
    assert_eq!(map_range(r(10, 20), &[te(25, 30, "")]), Some(r(10, 20)));
    // Inside: the end moves, the start stays.
    assert_eq!(map_range(r(10, 20), &[te(12, 14, "abcd")]), Some(r(10, 22)));
    assert_eq!(map_range(r(10, 20), &[te(15, 15, "x")]), Some(r(10, 21)));
    // Over the start: no answer.
    assert_eq!(map_range(r(10, 20), &[te(8, 12, "")]), None);
    assert_eq!(map_range(r(10, 20), &[te(10, 15, "n")]), None);
    assert_eq!(map_range(r(10, 20), &[te(5, 25, "")]), None);
    // Several edits, given out of order.
    assert_eq!(
        map_range(
            r(10, 20),
            &[te(30, 31, "q"), te(0, 1, "abc"), te(12, 13, "")]
        ),
        Some(r(12, 21))
    );
    // An edit cutting the end keeps the start and ends after the new text.
    assert_eq!(map_range(r(10, 20), &[te(15, 25, "ab")]), Some(r(10, 17)));
}

fn first_item(src: &str) -> Item {
    let (root, _) = Root::parse(src);
    root.entries()
        .find_map(|e| match e {
            Entry::Item(i) => Some(i),
            _ => None,
        })
        .expect("an item")
}

fn raw(s: &str) -> NewValue {
    NewValue::Raw(s.into())
}

#[test]
fn replace_value_keeps_everything_else() {
    let src = "// c\nitem(title='a'  image=\\uE115 /* keep */ cmd='x') // tail\n";
    let out = apply_edits(
        src,
        &set_property(&first_item(src), "title", raw("'b'")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        out,
        "// c\nitem(title='b'  image=\\uE115 /* keep */ cmd='x') // tail\n"
    );
}

#[test]
fn alias_name_preserved() {
    let src = "item(text='a')";
    assert_eq!(
        apply_edits(
            src,
            &set_property(&first_item(src), "title", raw("'b'")).unwrap()
        )
        .unwrap(),
        "item(text='b')"
    );
}

#[test]
fn bare_to_valued_and_back() {
    let src = "item(title='a' admin)";
    let s1 = apply_edits(
        src,
        &set_property(&first_item(src), "admin", raw("key.shift()")).unwrap(),
    )
    .unwrap();
    assert_eq!(s1, "item(title='a' admin=key.shift())");
    assert_eq!(
        apply_edits(
            &s1,
            &set_property(&first_item(&s1), "admin", NewValue::Bare).unwrap()
        )
        .unwrap(),
        src
    );
}

#[test]
fn broken_value_gets_single_assign() {
    for (src, name, want) in [
        ("item(title=)", "title", "item(title='b')"),
        ("item(title= )", "title", "item(title='b' )"),
        ("item(title='a' tip=)", "tip", "item(title='a' tip='b')"),
    ] {
        let out = apply_edits(
            src,
            &set_property(&first_item(src), name, raw("'b'")).unwrap(),
        )
        .unwrap();
        assert_eq!(out, want);
    }
}

#[test]
fn add_to_single_line() {
    let src = "item(title='a')";
    assert_eq!(
        apply_edits(
            src,
            &set_property(&first_item(src), "tip", raw("'t'")).unwrap()
        )
        .unwrap(),
        "item(title='a' tip='t')"
    );
}

#[test]
fn add_to_multiline_matches_indent() {
    let src = "item(title='a'\n\t\tcmd='x')";
    assert_eq!(
        apply_edits(
            src,
            &set_property(&first_item(src), "admin", NewValue::Bare).unwrap()
        )
        .unwrap(),
        "item(title='a'\n\t\tcmd='x'\n\t\tadmin)"
    );
}

#[test]
fn add_to_empty_and_bare_separator() {
    let src = "item()";
    assert_eq!(
        apply_edits(
            src,
            &set_property(&first_item(src), "title", raw("'a'")).unwrap()
        )
        .unwrap(),
        "item(title='a')"
    );
    let src = "separator\nitem(title='a')";
    let (root, _) = Root::parse(src);
    let Some(Entry::Separator(s)) = root.entries().next() else {
        panic!()
    };
    assert_eq!(
        apply_edits(src, &set_property(&s, "vis", raw("1")).unwrap()).unwrap(),
        "separator(vis=1)\nitem(title='a')"
    );
}

#[test]
fn remove_own_line_and_inline() {
    let src = "item(title='a'\n\tcmd='x'\n\tadmin)";
    assert_eq!(
        apply_edits(src, &remove_property(&first_item(src), "cmd")).unwrap(),
        "item(title='a'\n\tadmin)"
    );
    let src2 = "item(title='a' admin cmd='x')";
    assert_eq!(
        apply_edits(src2, &remove_property(&first_item(src2), "admin")).unwrap(),
        "item(title='a' cmd='x')"
    );
}

#[test]
fn remove_first_and_last_and_only() {
    let src = "item(title='a' admin)";
    assert_eq!(
        apply_edits(src, &remove_property(&first_item(src), "title")).unwrap(),
        "item(admin)"
    );
    assert_eq!(
        apply_edits(src, &remove_property(&first_item(src), "admin")).unwrap(),
        "item(title='a')"
    );
    let src = "item(title='a')";
    assert_eq!(
        apply_edits(src, &remove_property(&first_item(src), "text")).unwrap(),
        "item"
    );
    assert!(remove_property(&first_item(src), "tip").is_empty());
}

/// At the top level `menu {` and `item {` are settings sections: the list stays, also empty.
#[test]
fn the_last_property_leaves_the_list_of_an_entry_with_a_body() {
    let cases = [
        ("menu(title='a') {}\n", "menu", "menu() {}\n"),
        (
            "menu( title='a' ){ item(cmd='x') }",
            "menu",
            "menu( ){ item(cmd='x') }",
        ),
        (
            "menu(\r\n\ttitle='a'\r\n)\r\n{\r\n}\r\n",
            "menu",
            "menu(\r\n)\r\n{\r\n}\r\n",
        ),
        ("menu(title='a' title='b') {}", "menu", "menu() {}"),
        ("item(title='a') { cmd='x' }", "item", "item() { cmd='x' }"),
    ];
    for (src, kind, want) in cases {
        let edits = match Root::parse(src).0.entries().next() {
            Some(Entry::Menu(m)) => remove_property(&m, "title"),
            Some(Entry::Item(i)) => remove_property(&i, "title"),
            _ => panic!("{src:?}"),
        };
        let new = apply_edits(src, &edits).unwrap();
        assert_eq!(new, want);
        let (root, errors) = Root::parse(&new);
        assert_eq!(errors, [], "{new:?}");
        assert_eq!(root.entries().next().unwrap().kind_name(), kind);
    }
}

#[test]
fn remove_duplicates() {
    let src = "item(title='a' title='b' tip='t')";
    assert_eq!(
        apply_edits(src, &remove_property(&first_item(src), "title")).unwrap(),
        "item(tip='t')"
    );
}

#[test]
fn multibyte_before_edit_point() {
    let src = "item(title='héllo ✓' tip='a')";
    assert_eq!(
        apply_edits(
            src,
            &set_property(&first_item(src), "tip", raw("'b'")).unwrap()
        )
        .unwrap(),
        "item(title='héllo ✓' tip='b')"
    );
    assert_eq!(
        apply_edits(src, &remove_property(&first_item(src), "tip")).unwrap(),
        "item(title='héllo ✓')"
    );
    assert_eq!(
        apply_edits(
            src,
            &set_property(&first_item(src), "cmd", raw("'c'")).unwrap()
        )
        .unwrap(),
        "item(title='héllo ✓' tip='a' cmd='c')"
    );
}

#[test]
fn diff_edit_is_minimal() {
    let e = diff_edit("abcXdef", "abcYYdef").unwrap();
    assert_eq!(e, te(3, 4, "YY"));
    assert_eq!(diff_edit("same", "same"), None);
    assert_eq!(diff_edit("ab", "aXb"), Some(te(1, 1, "X")));
    assert_eq!(diff_edit("aXb", "ab"), Some(te(1, 2, "")));
    // Never splits a character.
    let e = diff_edit("aé", "aè").unwrap();
    assert_eq!(apply_edits("aé", &[e]).unwrap(), "aè");
}

#[test]
fn literal_quoting() {
    assert_eq!(string_literal("Open"), "'Open'");
    assert_eq!(string_literal("me@home"), "'me@@home'");
    assert_eq!(string_literal("it's"), "`it's`");
    assert_eq!(string_literal("it's `x` @y"), r#""it's `x` @y""#);
    assert_eq!(string_literal(r#"C:\a "b""#), r#"'C:\a "b"'"#);
    assert_eq!(string_literal("it's `x`\nz"), r#""it's `x`\nz""#);
}

#[test]
fn literal_round_trips_through_parser() {
    for s in [
        "a",
        "it's @home",
        "x'y`z\"w\\",
        "l1\nl2",
        "it's\nx",
        "it's `\nx",
    ] {
        let src = format!("item(title={})", string_literal(s));
        assert!(nss_syntax::parse(&src).errors().is_empty(), "{src}");
    }
}

#[test]
fn styled_and_preferred_quote() {
    assert_eq!(
        string_literal_styled("Open", QuoteStyle::Backtick),
        "`Open`"
    );
    assert_eq!(
        string_literal_styled("Open", QuoteStyle::Double),
        "\"Open\""
    );
    assert_eq!(string_literal_styled("it's", QuoteStyle::Single), "`it's`");
    let (root, _) = Root::parse("item(title=\"a\" tip='x')\nitem(title=\"b\")\nitem(title='c')");
    assert_eq!(preferred_quote(&root, "title"), QuoteStyle::Double);
    assert_eq!(preferred_quote(&root, "text"), QuoteStyle::Double);
    assert_eq!(preferred_quote(&root, "nothing"), QuoteStyle::Single);
}

#[test]
fn literal_avoids_comment_stripping_and_env_expansion() {
    assert_eq!(string_literal("a /* b */ c"), r#""a /* b */ c""#);
    assert_eq!(string_literal("see /* this"), r#""see /* this""#);
    assert_eq!(string_literal("100%done%"), r#""100%done%""#);
    // Any `%` in a `'…'` or backtick string reads as interpolation (the evaluator's rule), so a
    // single one goes in `"…"` too.
    assert_eq!(string_literal("50%"), r#""50%""#);
    assert_eq!(
        string_literal_styled("50%", QuoteStyle::Backtick),
        r#""50%""#
    );
    assert_eq!(
        string_literal_styled("a /* b", QuoteStyle::Backtick),
        r#""a /* b""#
    );
    assert_eq!(
        string_literal_styled("%a% b", QuoteStyle::Single),
        r#""%a% b""#
    );
}

#[test]
fn literal_double_escapes_control_chars() {
    assert_eq!(string_literal("x\r\ny'`"), r#""x\r\ny'`""#);
    assert_eq!(string_literal("a\tb'`"), r#""a\tb'`""#);
    assert_eq!(string_literal("a\u{1}b'`"), r#""a\x0001b'`""#);
    let src = format!("item(title={})", string_literal("x\r\ny'`\t\u{1}"));
    assert!(nss_syntax::parse(&src).errors().is_empty(), "{src}");
}

#[test]
fn crlf_append_and_remove() {
    let src = "item(title='a'\r\n\tcmd='x')";
    assert_eq!(
        apply_edits(
            src,
            &set_property(&first_item(src), "admin", NewValue::Bare).unwrap()
        )
        .unwrap(),
        "item(title='a'\r\n\tcmd='x'\r\n\tadmin)"
    );
    let src = "item(title='a'\r\n\tcmd='x'\r\n\tadmin)";
    assert_eq!(
        apply_edits(src, &remove_property(&first_item(src), "cmd")).unwrap(),
        "item(title='a'\r\n\tadmin)"
    );
}

#[test]
fn set_decl_value_replaces_only_the_value() {
    let src = "$x = 'a' // keep\n@icon_y = \\uE10F\nitem(title='t')\n$z =";
    let (root, _) = Root::parse(src);
    let entries: Vec<Entry> = root.entries().collect();
    // A variable: only the value's range changes; spacing and the comment stay.
    let edits = set_decl_value(&entries[0], "key.shift()").unwrap();
    assert_eq!(
        apply_edits(src, &edits).unwrap(),
        "$x = key.shift() // keep\n@icon_y = \\uE10F\nitem(title='t')\n$z ="
    );
    // An image declaration.
    let edits = set_decl_value(&entries[1], "'x.svg'").unwrap();
    assert!(
        apply_edits(src, &edits)
            .unwrap()
            .contains("\n@icon_y = 'x.svg'\n")
    );
    // Unchanged: no edits.
    assert!(set_decl_value(&entries[0], "'a'").unwrap().is_empty());
    // Not a declaration, or a declaration without a value: nothing to replace.
    assert!(set_decl_value(&entries[2], "1").unwrap().is_empty());
    assert!(matches!(entries[3], Entry::VarDecl(_)), "{:?}", entries[3]);
    assert!(set_decl_value(&entries[3], "1").unwrap().is_empty());
}

#[test]
fn set_decl_name_replaces_only_the_name() {
    let text = "$old = 1 // $old\n@a, 'b c' = \\uE115\n";
    let (root, _) = Root::parse(text);
    let entries: Vec<_> = root.entries().collect();
    let named = |i: usize, name: &str| {
        let edits = set_decl_name(&entries[i], name).map_err(|e| e.to_string())?;
        Ok::<_, String>(apply_edits(text, &edits).unwrap())
    };
    let new = text.replacen("$old", "$new_1", 1);
    for typed in ["new_1", " $new_1 "] {
        assert_eq!(named(0, typed), Ok(new.clone()), "{typed}");
    }
    assert_eq!(named(0, "$old"), Ok(text.to_string()));
    assert_eq!(named(1, "@pic"), Ok(text.replace("a, 'b c'", "pic")));
    assert_eq!(named(1, "x, y"), Ok(text.replace("a, 'b c'", "x, y")));
    // As it is, however that is written.
    assert_eq!(named(1, "a, b_c"), Ok(text.to_string()));
    for bad in ["", "a b", "1a", "a.b", "a-b", "a,", "x, y"] {
        assert!(named(0, bad).is_err(), "{bad}");
    }
    assert!(named(1, "x,").is_err());
}

/// Without the list in between, the words of two entries would be one.
#[test]
fn removing_the_only_property_leaves_two_entries_two() {
    for (src, prop, expected) in [
        (
            "remove(find='b')change(find='c')",
            "find",
            "remove change(find='c')",
        ),
        (
            "separator(menu='x')item(title='a')",
            "menu",
            "separator item(title='a')",
        ),
        ("separator (menu='x')\nitem()", "menu", "separator\nitem()"),
    ] {
        let edits = match Root::parse(src).0.entries().next() {
            Some(Entry::Remove(e)) => remove_property(&e, prop),
            Some(Entry::Separator(e)) => remove_property(&e, prop),
            _ => panic!("{src:?}"),
        };
        let new = apply_edits(src, &edits).unwrap();
        assert_eq!(new, expected);
    }
}
