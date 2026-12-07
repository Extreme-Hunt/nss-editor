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
