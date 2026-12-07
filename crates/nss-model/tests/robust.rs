//! Views must tolerate partial trees and ERROR nodes.

use nss_model::*;
use nss_syntax::SyntaxKind;

/// Calls every view method on an entry, recursing into bodies.
fn touch(e: &Entry) {
    let _ = e.syntax();
    match e {
        Entry::Item(i) => {
            touch_props(i);
            let _ = i.command_groups();
        }
        Entry::Menu(m) => {
            touch_props(m);
            m.body().iter().for_each(touch);
        }
        Entry::Separator(s) => touch_props(s),
        Entry::Modify(m) => touch_props(m),
        Entry::Remove(r) => touch_props(r),
        Entry::Section(s) => {
            let _ = s.key();
            s.children().iter().for_each(touch);
        }
        Entry::Assign(a) => {
            let _ = (a.key(), a.value());
        }
        Entry::VarDecl(v) => {
            let _ = (v.name(), v.value());
        }
        Entry::ImageDecl(d) => {
            let _ = (d.names(), d.value());
        }
        Entry::Import(i) => {
            let _ = (i.is_lang(), i.path_literal(), i.is_partial());
        }
        Entry::Error(_) => {}
    }
}

fn touch_props<T: HasProps>(n: &T) {
    for p in n.props() {
        let _ = (p.name_text(), p.canonical(), p.value(), p.value_text());
    }
    let _ = n.prop("title");
}

#[test]
fn partial_trees_do_not_panic() {
    for src in [
        "item(",
        "item(title=",
        "menu(title='m')",
        "menu(title='m'){ item(",
        "theme{ background{",
        "@ = x",
        "@\"a",
        "$",
        "$x =",
        "import",
        "import lang",
        "import 'abc",
        "a.b =",
        "= 1",
        "item(title='a'){ cmd=",
        "}}) item()",
    ] {
        let (root, _) = Root::parse(src);
        root.entries().for_each(|e| touch(&e));
        let _ = flatten(&root, "theme");
    }
}

#[test]
fn bare_vs_broken_value() {
    let props = |src: &str| {
        let (root, _) = Root::parse(src);
        let Some(Entry::Item(i)) = root.entries().next() else {
            panic!()
        };
        i.props()
    };
    let p = &props("item(admin)")[0];
    assert!(matches!(p.value(), PropValue::Bare) && !p.has_assign());
    let p = &props("item(title=)")[0];
    assert!(matches!(p.value(), PropValue::Bare) && p.has_assign());
    let p = &props("item(title= ] )")[0];
    assert!(matches!(p.value(), PropValue::Bare) && p.has_assign());
    let p = &props("item(title:'x')")[0];
    assert!(matches!(p.value(), PropValue::Expr(_)) && p.has_assign());
}

/// The parser currently places ERROR nodes beside (not inside) an entry, so
/// `expr_child`'s ERROR exclusion is defensive; this pins both facts.
#[test]
fn error_nodes_are_not_values() {
    for src in ["a.b = )", "$x = )", "@a = )", "item(title=)"] {
        let (root, errs) = Root::parse(src);
        assert!(!errs.is_empty(), "{src}");
        for e in root.entries() {
            match e {
                Entry::Assign(a) => assert!(a.value().is_none(), "{src}"),
                Entry::VarDecl(v) => assert!(v.value().is_none(), "{src}"),
                Entry::ImageDecl(d) => assert!(d.value().is_none(), "{src}"),
                Entry::Item(i) => {
                    for p in i.props() {
                        assert!(
                            !matches!(p.value(), PropValue::Expr(n) if n.kind() == SyntaxKind::ERROR),
                            "{src}"
                        );
                    }
                }
                _ => {}
            }
        }
    }
}

#[test]
fn unterminated_literals_keep_content() {
    let (root, _) = Root::parse("import 'abc");
    let Some(Entry::Import(i)) = root.entries().next() else {
        panic!()
    };
    assert_eq!(i.path_literal().as_deref(), Some("abc"));
    let (root, _) = Root::parse("import 'путь");
    let Some(Entry::Import(i)) = root.entries().next() else {
        panic!()
    };
    assert_eq!(i.path_literal().as_deref(), Some("путь"));
    let (root, _) = Root::parse("import \"a\\\\\"");
    let Some(Entry::Import(i)) = root.entries().next() else {
        panic!()
    };
    assert_eq!(i.path_literal().as_deref(), Some("a\\"));
}
