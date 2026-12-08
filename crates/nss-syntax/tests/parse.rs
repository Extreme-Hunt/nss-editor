use nss_syntax::SyntaxKind::*;
use nss_syntax::parse;

fn tree(src: &str) -> String {
    parse(src).debug_tree()
}

#[test]
fn item_with_bare_props() {
    insta::assert_snapshot!(tree("item(title='x' admin image cmd='a')"));
}

#[test]
fn separator_then_item() {
    insta::assert_snapshot!(tree("separator\nitem(title='y')"));
}

#[test]
fn menu_with_body() {
    insta::assert_snapshot!(tree("menu(title='m'){ item(title='a') sep(sep=both) }"));
}

#[test]
fn item_command_groups() {
    insta::assert_snapshot!(tree(
        "item(mode=\"single\" title='t'){ cmd='a' args='x', cmd='b' }"
    ));
}

#[test]
fn modify_entry() {
    insta::assert_snapshot!(tree(r#"modify(find="pin*" pos="top" menu="Pin/Unpin")"#));
}

#[test]
fn dashed_and_dotted_names() {
    insta::assert_snapshot!(tree(r"item(title='x' cmd-line='/C a' image.sel=\uE001)"));
}

#[test]
fn bare_prop_then_next_prop() {
    let p = parse("item(admin cmd='a')");
    assert!(p.errors().is_empty());
    let props: Vec<_> = p
        .syntax()
        .descendants()
        .filter(|n| n.kind() == PROPERTY)
        .map(|n| n.to_string())
        .collect();
    assert_eq!(props, vec!["admin", "cmd='a'"]);
}

#[test]
fn where_or_chain() {
    insta::assert_snapshot!(tree(
        "item(where=sel.count or wnd.is_taskbar or wnd.is_edit)"
    ));
}

#[test]
fn or_then_next_prop() {
    insta::assert_snapshot!(tree("item(vis=key.shift() or key.lbutton() pos=0)"));
}

#[test]
fn array_value() {
    let src = format!("item(image=[{}uE194,#f00])", '\\');
    insta::assert_snapshot!(tree(&src));
}

#[test]
fn interpolation() {
    insta::assert_snapshot!(tree("item(where=@(this.count == 0))"));
}

#[test]
fn call_with_args() {
    insta::assert_snapshot!(tree("item(pos=indexof('Open with VSCodium', 1))"));
}

#[test]
fn nested_call_member_args() {
    insta::assert_snapshot!(tree("item(image=icon.settings(auto, image.color1))"));
}

#[test]
fn logical_with_array_arg() {
    insta::assert_snapshot!(tree(
        r#"item(where=str.equals(this.name, ["a","b"]) || this.id==id.x)"#
    ));
}

#[test]
fn mod_binds_tighter_than_mul() {
    insta::assert_snapshot!(tree("item(x=a*b%c)"));
}

#[test]
fn ternary() {
    insta::assert_snapshot!(tree("item(x=c ? 1 : 2)"));
}

#[test]
fn block_if_else() {
    insta::assert_snapshot!(tree("item(args { if(a){ x=1 } else { x=2 } })"));
}

#[test]
fn space_before_paren_is_not_call() {
    let p = parse("item(image (title='x'))");
    assert!(p.syntax().descendants().all(|n| n.kind() != CALL_EXPR));
    assert!(!p.errors().is_empty(), "stray `(` must be reported");
    let image = p
        .syntax()
        .descendants()
        .find(|n| n.kind() == PROPERTY)
        .expect("property");
    assert_eq!(image.to_string(), "image");
    assert!(image.children().all(|c| c.kind() == PROP_NAME));
}

fn first(src: &str, kind: nss_syntax::SyntaxKind) -> nss_syntax::SyntaxNode {
    parse(src)
        .syntax()
        .descendants()
        .find(|n| n.kind() == kind)
        .unwrap_or_else(|| panic!("no {kind:?} in {src:?}"))
}

fn count(src: &str, kind: nss_syntax::SyntaxKind) -> usize {
    parse(src)
        .syntax()
        .descendants()
        .filter(|n| n.kind() == kind)
        .count()
}

fn kid_texts(n: &nss_syntax::SyntaxNode) -> Vec<String> {
    n.children().map(|c| c.to_string()).collect()
}

fn kid_kinds(n: &nss_syntax::SyntaxNode) -> Vec<nss_syntax::SyntaxKind> {
    n.children().map(|c| c.kind()).collect()
}

#[test]
fn assignment_is_right_associative() {
    let n = first("item(args{ a = b = 1 })", ASSIGN_EXPR);
    assert_eq!(kid_texts(&n), vec!["a", "b = 1"]);
    assert_eq!(kid_kinds(&n), vec![NAME_REF, ASSIGN_EXPR]);
}

#[test]
fn compound_assignment() {
    assert_eq!(
        first("item(args{ a += 1 })", ASSIGN_EXPR).to_string(),
        "a += 1"
    );
    assert_eq!(
        first("item(args{ a -= 1 })", ASSIGN_EXPR).to_string(),
        "a -= 1"
    );
}

#[test]
fn prefix_operators() {
    for (src, text) in [
        ("item(x=!a)", "!a"),
        ("item(x=-a)", "-a"),
        ("item(x=~a)", "~a"),
        ("item(x=not a)", "not a"),
        ("item(x=NOT a)", "NOT a"),
    ] {
        let n = first(src, PREFIX_EXPR);
        assert_eq!(n.to_string(), text);
        assert_eq!(kid_kinds(&n), vec![NAME_REF]);
    }
}

#[test]
fn index_postfix() {
    let n = first("item(x=a[1])", INDEX_EXPR);
    assert_eq!(kid_texts(&n), vec!["a", "1"]);
}

#[test]
fn member_after_call_and_color() {
    let n = first("item(x=foo().bar)", MEMBER_EXPR);
    assert_eq!(n.to_string(), "foo().bar");
    assert_eq!(kid_kinds(&n), vec![CALL_EXPR]);

    let call = first("item(x=#f00.light(2))", CALL_EXPR);
    assert_eq!(call.to_string(), "#f00.light(2)");
    assert_eq!(kid_kinds(&call), vec![MEMBER_EXPR, ARG_LIST]);
    let member = first("item(x=#f00.light(2))", MEMBER_EXPR);
    assert_eq!(kid_texts(&member), vec!["#f00"]);
}

#[test]
fn leading_dot_number() {
    let p = parse("item(x=.5)");
    assert!(p.errors().is_empty());
    assert_eq!(first("item(x=.5)", LITERAL).to_string(), ".5");
}

#[test]
fn sigil_names() {
    let names: Vec<_> = parse("item(x=$name y=@name)")
        .syntax()
        .descendants()
        .filter(|n| n.kind() == NAME_REF)
        .map(|n| n.to_string())
        .collect();
    assert_eq!(names, vec!["$name", "@name"]);
}

#[test]
fn else_if_chain() {
    let src = "item(args{ if(a){x=1} else if(b){x=2} else {x=3} })";
    assert_eq!(count(src, ELSE_CLAUSE), 2);
    assert!(parse(src).errors().is_empty());
}

#[test]
fn ternary_is_right_associative() {
    let n = first("item(x=a ? b : c ? d : e)", TERNARY_EXPR);
    assert_eq!(kid_kinds(&n), vec![NAME_REF, NAME_REF, TERNARY_EXPR]);
    assert_eq!(kid_texts(&n)[2], "c ? d : e");
}

#[test]
fn property_value_ends_at_eq() {
    let p = parse("item(title='a' image=b x=c)");
    assert!(p.errors().is_empty());
    assert_eq!(
        p.syntax()
            .descendants()
            .filter(|n| n.kind() == PROPERTY)
            .count(),
        3
    );
    assert!(p.syntax().descendants().all(|n| n.kind() != ASSIGN_EXPR));
}

#[test]
fn assignment_allowed_only_in_statement_contexts() {
    for src in [
        "item(x=(a = 1))",
        "item(x=@(a = 1))",
        "item(args{ a = 1 })",
        "item(x=f(a = 1))",
    ] {
        assert_eq!(count(src, ASSIGN_EXPR), 1, "{src}");
        assert!(parse(src).errors().is_empty(), "{src}");
    }
    // Array elements are property-value context: no assignment.
    assert_eq!(count("item(x=[a = 1])", ASSIGN_EXPR), 0);
}

#[test]
fn unclosed_block_stops_at_eof() {
    let src = "item(args { x=1 ";
    let p = parse(src);
    assert_eq!(p.syntax().to_string(), src);
    assert!(!p.errors().is_empty());
}

fn has_direct_comment(n: &nss_syntax::SyntaxNode, text: &str) -> bool {
    n.children_with_tokens()
        .filter_map(|c| c.into_token())
        .any(|t| t.kind() == LINE_COMMENT && t.text() == text)
}

#[test]
fn trivia_placement() {
    let src =
        "// a\nitem(title='x')\n\n// b\nmenu(title='m'){\n\t// c\n\titem(title='y')\n}\n// end\n";
    let root = parse(src).syntax();
    for c in ["// a", "// b", "// end"] {
        assert!(
            has_direct_comment(&root, c),
            "{c} should be a child of ROOT"
        );
    }
    let body = root
        .descendants()
        .find(|n| n.kind() == MENU_BODY)
        .expect("menu body");
    assert!(has_direct_comment(&body, "// c"));
    for n in root
        .descendants()
        .filter(|n| matches!(n.kind(), ITEM | MENU))
    {
        let t = n.to_string();
        assert!(
            !t.starts_with(char::is_whitespace) && !t.starts_with("//"),
            "{t:?}"
        );
        assert!(
            !t.ends_with(char::is_whitespace) && !t.contains("// end"),
            "{t:?}"
        );
    }
}

#[test]
fn settings_section() {
    insta::assert_snapshot!(tree(
        "settings{ priority=1 exclude.where = !process.is_explorer tip.enabled=true }"
    ));
}

#[test]
fn theme_nested_sections() {
    insta::assert_snapshot!(tree(
        "theme{ background{ color=#24273a effect=2 } item{ text{ normal-disabled = #a5adcb } } }"
    ));
}

#[test]
fn theme_dotted_assign() {
    insta::assert_snapshot!(tree(r#"theme.name = "modern""#));
}

#[test]
fn var_decl() {
    insta::assert_snapshot!(tree("$color3 = @if(theme.islight,image.color3,'none')"));
}

#[test]
fn image_decl_multiple_names() {
    insta::assert_snapshot!(tree("@move_to, move_here='<svg/>'"));
}

#[test]
fn image_decl_quoted_name() {
    insta::assert_snapshot!(tree(r#"@"Copy as path" = icon.copy"#));
}

#[test]
fn import_with_trailing_comment() {
    insta::assert_snapshot!(tree("import 'imports/theme.nss' // trailing"));
}

#[test]
fn import_inside_section() {
    insta::assert_snapshot!(tree("theme{ import 'x.nss' }"));
}

#[test]
fn import_lang() {
    insta::assert_snapshot!(tree("import lang 'en.nss'"));
}

#[test]
fn menu_with_var_decl() {
    insta::assert_snapshot!(tree(
        "menu(title='t'){ $atrr = io.attributes(sel.path) item(title='h' checked=io.attribute.hidden(atrr)) }"
    ));
}

#[test]
fn unclosed_prop_list_stops_at_next_entry() {
    let src = "item(title='a'\nitem(title='b')\n  menu(title='m'){}\n";
    let p = parse(src);
    assert_eq!(p.syntax().to_string(), src);
    let top: Vec<_> = p.syntax().children().map(|n| n.kind()).collect();
    assert_eq!(top, [ITEM, ITEM, MENU]);
    assert_eq!(p.errors().len(), 1);
    assert_eq!(p.errors()[0].message, "expected `)`");
}

#[test]
fn keyword_props_are_not_entries() {
    // `menu=`, a bare `sep` on its own line, and same-line `item(` stay inside the list.
    for src in [
        "item(title='a' menu='x')",
        "item(title='a'\n  sep\n  image=x)",
        "item(title='a' item(x))",
    ] {
        let p = parse(src);
        let top: Vec<_> = p.syntax().children().map(|n| n.kind()).collect();
        // `item(x))` leaves one stray `)` at top level (pre-existing recovery); no second entry.
        assert_eq!(top.iter().filter(|k| **k == ITEM).count(), 1, "{src}");
        assert_eq!(top[0], ITEM, "{src}");
        assert!(top.iter().all(|k| matches!(*k, ITEM | ERROR)), "{src}");
    }
}

fn kinds(src: &str) -> Vec<nss_syntax::SyntaxKind> {
    let p = parse(src);
    assert!(p.errors().is_empty(), "{:?}", p.errors());
    p.syntax().children().map(|n| n.kind()).collect()
}

fn child_kinds(n: &nss_syntax::SyntaxNode) -> Vec<nss_syntax::SyntaxKind> {
    n.children_with_tokens()
        .map(|e| e.kind())
        .filter(|k| !k.is_trivia())
        .collect()
}

#[test]
fn node_shapes() {
    assert_eq!(
        kinds("settings{} theme.x=1 static{}"),
        [SECTION, ASSIGN, SECTION]
    );
    let p = parse("settings{ a-b = 1 c{ } import 'x' }");
    let sec = p.syntax().first_child().unwrap();
    assert_eq!(child_kinds(&sec), [KEY_PATH, BLOCK]);
    let block = sec.last_child().unwrap();
    let inner: Vec<_> = block.children().map(|n| n.kind()).collect();
    assert_eq!(inner, [ASSIGN, SECTION, IMPORT]);
    let assign = block.first_child().unwrap();
    assert_eq!(child_kinds(&assign), [KEY_PATH, EQ, LITERAL]);
    assert_eq!(assign.first_child().unwrap().text().to_string(), "a-b");

    let p = parse("a: 1");
    assert_eq!(
        child_kinds(&p.syntax().first_child().unwrap()),
        [KEY_PATH, COLON, LITERAL]
    );

    let p = parse("$x = 1");
    assert_eq!(
        child_kinds(&p.syntax().first_child().unwrap()),
        [DOLLAR, IDENT, EQ, LITERAL]
    );

    let p = parse("@a, \"b c\" = 'x'");
    let decl = p.syntax().first_child().unwrap();
    assert_eq!(child_kinds(&decl), [AT, IMAGE_NAMES, EQ, LITERAL]);
    assert_eq!(
        child_kinds(&decl.first_child().unwrap()),
        [IDENT, COMMA, DQ_STRING]
    );

    let p = parse("import lang 'a'");
    assert_eq!(
        child_kinds(&p.syntax().first_child().unwrap()),
        [IDENT, IDENT, LITERAL]
    );
    let p = parse("IMPORT 'a'");
    assert_eq!(
        child_kinds(&p.syntax().first_child().unwrap()),
        [IDENT, LITERAL]
    );
}

#[test]
fn menu_body_allows_var_and_import() {
    let p = parse("menu(title='t'){ $a = 1 import 'x' item }");
    assert!(p.errors().is_empty(), "{:?}", p.errors());
    let body = p.syntax().first_child().unwrap().last_child().unwrap();
    let ks: Vec<_> = body.children().map(|n| n.kind()).collect();
    assert_eq!(ks, [VAR_DECL, IMPORT, ITEM]);
}

#[test]
fn unterminated_block_comment_keeps_everything() {
    let src = "item(title='a')\n/*\nmenu(title='b'){ item(title='c') }\n";
    let p = parse(src);
    assert_eq!(p.syntax().to_string(), src);
    let e = p
        .errors()
        .iter()
        .find(|e| e.message.contains("unterminated block comment"))
        .unwrap();
    assert_eq!(usize::from(e.range.start()), 16);
    assert_eq!(usize::from(e.range.end()), src.len());
    assert_eq!(
        p.syntax().children().filter(|n| n.kind() == ITEM).count(),
        1
    );
}

#[test]
fn unterminated_string_reports_error() {
    let src = "item(title='abc cmd='x')\nitem(title='ok')";
    let p = parse(src);
    assert_eq!(p.syntax().to_string(), src);
    assert!(!p.errors().is_empty());
    let p = parse("item(title='abc");
    assert!(
        p.errors()
            .iter()
            .any(|e| e.message.contains("unterminated string"))
    );
}

#[test]
fn recovery_resyncs_at_section_head() {
    let src = ") settings{ a=1 } item(title='b')";
    let p = parse(src);
    assert_eq!(p.syntax().to_string(), src);
    let count = |k| p.syntax().children().filter(|n| n.kind() == k).count();
    assert_eq!((count(ERROR), count(SECTION), count(ITEM)), (1, 1, 1));
}

#[test]
fn image_decl_alias_may_be_a_quoted_string() {
    let src = "@select_all, 'Выбрать все' = 'x'";
    assert_eq!(count(src, ERROR), 0);
    assert_eq!(
        first(src, IMAGE_NAMES).to_string(),
        "select_all, 'Выбрать все'"
    );
}

#[test]
fn unbalanced_interpolation_is_an_error_not_silent() {
    let src = "item(title='@if(a' cmd='b')\nitem(title='z' cmd=')')\nitem(title='w')";
    let p = parse(src);
    assert!(!p.errors().is_empty());
    assert_eq!(p.syntax().to_string(), src);
}

#[test]
fn stray_tokens_become_error_and_parsing_resumes() {
    let p = parse("item(title='a') ))) item(title='b')");
    assert_eq!(
        p.syntax().children().filter(|n| n.kind() == ITEM).count(),
        2
    );
    assert_eq!(
        p.syntax().children().filter(|n| n.kind() == ERROR).count(),
        1
    );
}

fn top_kinds(src: &str) -> Vec<nss_syntax::SyntaxKind> {
    let p = parse(src);
    assert!(p.errors().is_empty(), "{src}: {:?}", p.errors());
    assert_eq!(p.syntax().to_string(), src);
    p.syntax().children().map(|n| n.kind()).collect()
}

#[test]
fn entry_keywords_as_top_level_section_keys() {
    assert_eq!(top_kinds("item.radius = 3"), [ASSIGN]);
    assert_eq!(top_kinds("item{ opacity = 1 }"), [SECTION]);
    assert_eq!(top_kinds("separator.size = 2"), [ASSIGN]);
    assert_eq!(top_kinds("modify.remove.duplicate = 1"), [ASSIGN]);
    assert_eq!(top_kinds("Item.Text.Normal = #fff"), [ASSIGN]);
    assert_eq!(top_kinds("menu : 1"), [ASSIGN]);
}

#[test]
fn entry_keywords_with_parens_stay_entries() {
    assert_eq!(top_kinds("separator\nitem(title='x')"), [SEPARATOR, ITEM]);
    assert_eq!(top_kinds("sep(where=1)"), [SEPARATOR]);
    assert_eq!(top_kinds("modify(find='x' title='y')"), [MODIFY]);
    assert_eq!(top_kinds("menu(title='m'){ item(title='i') }"), [MENU]);
}
