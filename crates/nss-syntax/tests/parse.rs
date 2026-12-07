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
