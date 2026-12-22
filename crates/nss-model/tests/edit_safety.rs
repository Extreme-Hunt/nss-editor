use nss_model::edit::{EditError, TextEdit, apply_edits};
use nss_model::edit_entries::*;
use nss_model::*;
use rowan::{TextRange, TextSize};

fn edit(start: u32, end: u32, insert: &str) -> TextEdit {
    TextEdit {
        range: TextRange::new(TextSize::from(start), TextSize::from(end)),
        insert: insert.to_string(),
    }
}

fn menu_in(root: &Root) -> Menu {
    root.entries()
        .find_map(|e| match e {
            Entry::Menu(m) => Some(m),
            _ => None,
        })
        .expect("a menu")
}

fn error_count(text: &str) -> usize {
    Root::parse(text).1.len()
}

#[test]
fn overlapping_edits_are_rejected() {
    let r = apply_edits("abcdef", &[edit(0, 3, "x"), edit(2, 4, "y")]);
    assert_eq!(r, Err(EditError::Overlap));
    // Edits are checked regardless of the order they are given in.
    let r = apply_edits("abcdef", &[edit(2, 4, "y"), edit(0, 3, "x")]);
    assert_eq!(r, Err(EditError::Overlap));
    // Touching edits do not overlap.
    assert_eq!(
        apply_edits("abcdef", &[edit(0, 2, "x"), edit(2, 4, "y")]).as_deref(),
        Ok("xyef")
    );
}

#[test]
fn same_offset_inserts_apply_in_given_order() {
    let out = apply_edits("tail", &[edit(0, 0, "a"), edit(0, 0, "b")]).unwrap();
    assert_eq!(out, "abtail");
}

#[test]
fn out_of_range_edit_is_rejected() {
    assert_eq!(
        apply_edits("abc", &[edit(2, 9, "")]),
        Err(EditError::OutOfRange)
    );
    // `é` is two bytes: offset 1 splits it.
    assert_eq!(
        apply_edits("é", &[edit(1, 1, "x")]),
        Err(EditError::OutOfRange)
    );
}

#[test]
fn sections_cannot_go_into_menus() {
    let src = "menu(title='m'){\n    item(title='a')\n}\n";
    let (root, _) = Root::parse(src);
    let menu = Container::Menu(menu_in(&root));
    for (text, kind) in [
        ("theme{ x=1 }", "section"),
        ("@img = x", "image"),
        ("theme.x = 1", "assign"),
    ] {
        assert_eq!(
            insert_entry(&menu, 0, text),
            Err(EditError::NotAllowedHere {
                entry: kind,
                container: "menu"
            }),
            "{text}"
        );
    }
    for text in [
        "item(title='b')",
        "menu(title='n'){}",
        "separator",
        "modify(find='x')",
        "remove(find='x')",
        "$v = 1",
        "import 'x'",
    ] {
        assert!(insert_entry(&menu, 0, text).is_ok(), "{text}");
    }
    let root_c = Container::Root(root);
    for text in [
        "theme{ x=1 }",
        "@img = x",
        "theme.x = 1",
        "item(title='b')",
        "$v = 1",
    ] {
        assert!(insert_entry(&root_c, 0, text).is_ok(), "{text}");
    }
}

#[test]
fn allowed_in_matches_container_rules() {
    let (root, _) = Root::parse("menu(title='m'){}\n");
    let menu = Container::Menu(menu_in(&root));
    let root = Container::Root(root);
    for kind in [
        "item",
        "menu",
        "separator",
        "modify",
        "remove",
        "section",
        "assign",
        "variable",
        "image",
        "import",
        "error",
    ] {
        assert!(allowed_in(kind, &root), "{kind}");
    }
    for kind in ["section", "assign", "image", "error"] {
        assert!(!allowed_in(kind, &menu), "{kind}");
    }
    assert!(allowed_in("item", &menu));
}

#[test]
fn invalid_source_is_rejected() {
    let (root, _) = Root::parse("item(title='a')\n");
    let c = Container::Root(root);
    for text in ["", "item(a) item(b)", "item(title='x'", "item(title=)"] {
        assert_eq!(insert_entry(&c, 0, text), Err(EditError::InvalidSource));
    }
}

#[test]
fn an_inserted_comment_does_not_swallow_the_line() {
    let new = "item(title='x') // c";
    let src = "  menu(title='m'){ item(title='a') }\n";
    let menu = Container::Menu(menu_in(&Root::parse(src).0));
    assert_eq!(
        apply_edits(src, &insert_entry(&menu, 0, new).unwrap()).unwrap(),
        "  menu(title='m'){ item(title='x') // c\n  item(title='a') }\n"
    );
    // At the end of a one-line block.
    let src = "theme{ a = 1 }\n";
    let Some(Entry::Section(s)) = Root::parse(src).0.entries().next() else {
        panic!("a section")
    };
    let c = Container::Section(s);
    assert_eq!(
        apply_edits(src, &insert_entry(&c, 1, "b = 2 // c").unwrap()).unwrap(),
        "theme{ a = 1 b = 2 // c\n }\n"
    );
}

#[test]
fn move_requires_same_tree() {
    let src = "item(title='a')\nmenu(title='m'){\n}\n";
    let (one, _) = Root::parse(src);
    let (two, _) = Root::parse(src);
    let e = one.entries().next().unwrap();
    assert_eq!(
        move_entry(&e, &Container::Menu(menu_in(&two)), 0),
        Err(EditError::DifferentFiles)
    );
    // The same tree works.
    assert!(move_entry(&e, &Container::Menu(menu_in(&one)), 0).is_ok());
}

#[test]
fn move_between_files() {
    let a = "item(title='keep')\n// c\nitem(title='x')\n";
    let b = "menu(title='m'){\n\titem(title='b')\n}\n";
    let (root_a, _) = Root::parse(a);
    let (root_b, _) = Root::parse(b);
    let e = root_a.entries().nth(1).unwrap();
    let target = Container::Menu(menu_in(&root_b));
    let mv = move_entry_between(&e, &target, 1).unwrap();
    let new_a = apply_edits(a, &mv.source).unwrap();
    let new_b = apply_edits(b, &mv.target).unwrap();
    assert_eq!(new_a, "item(title='keep')\n");
    assert_eq!(
        new_b,
        "menu(title='m'){\n\titem(title='b')\n\t// c\n\titem(title='x')\n}\n"
    );
    assert_eq!(error_count(&new_a), 0);
    assert_eq!(error_count(&new_b), 0);

    // Within one tree it is `move_entry`'s job.
    let own = Container::Root(root_a.clone());
    assert_eq!(move_entry_between(&e, &own, 0), Err(EditError::SameFile));
}

fn between(a: &str, b: &str, idx: usize) -> (String, String) {
    let (root_a, _) = Root::parse(a);
    let (root_b, _) = Root::parse(b);
    let e = root_a.entries().last().unwrap();
    let mv = move_entry_between(&e, &Container::Menu(menu_in(&root_b)), idx).unwrap();
    (
        apply_edits(a, &mv.source).unwrap(),
        apply_edits(b, &mv.target).unwrap(),
    )
}

#[test]
fn move_between_files_uses_the_target_line_endings() {
    let lf = "item(title='keep')\n// c\nitem(title='x'\n\tcmd='y')\n";
    let crlf = "menu(title='m'){\r\n\titem(title='b')\r\n}\r\n";
    let (a, b) = between(lf, crlf, 1);
    assert_eq!(a, "item(title='keep')\n");
    assert_eq!(
        b,
        "menu(title='m'){\r\n\titem(title='b')\r\n\t// c\r\n\titem(title='x'\r\n\t\tcmd='y')\r\n}\r\n"
    );

    let lf_target = "menu(title='m'){\n\titem(title='b')\n}\n";
    let crlf_src = "item(title='keep')\r\n// c\r\nitem(title='x'\r\n\tcmd='y')\r\n";
    let (a, b) = between(crlf_src, lf_target, 1);
    assert_eq!(a, "item(title='keep')\r\n");
    assert_eq!(
        b,
        "menu(title='m'){\n\titem(title='b')\n\t// c\n\titem(title='x'\n\t\tcmd='y')\n}\n"
    );
    assert!(!b.contains('\r'));
}

#[test]
fn move_between_files_keeps_line_endings_inside_strings() {
    // A raw CRLF inside a string literal is part of its value: leave it alone.
    let src = "item(title='x' image='<svg>\r\n  <p/>\r\n</svg>'\r\n\tcmd='y')\r\n";
    let target = "menu(title='m'){\n\titem(title='b')\n}\n";
    let (_, b) = between(src, target, 0);
    assert_eq!(
        b,
        "menu(title='m'){\n\titem(title='x' image='<svg>\r\n  <p/>\r\n</svg>'\n\t\tcmd='y')\n\titem(title='b')\n}\n"
    );
}

#[test]
fn move_between_files_rejects_a_menu_target_for_a_section() {
    let (root_a, _) = Root::parse("theme{ x=1 }\n");
    let (root_b, _) = Root::parse("menu(title='m'){\n}\n");
    let e = root_a.entries().next().unwrap();
    assert_eq!(
        move_entry_between(&e, &Container::Menu(menu_in(&root_b)), 0),
        Err(EditError::NotAllowedHere {
            entry: "section",
            container: "menu"
        })
    );
}
