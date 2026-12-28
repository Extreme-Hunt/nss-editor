use nss_model::edit::{EditError, TextEdit, apply_edits};
use nss_model::edit_entries::*;
use nss_model::*;

fn menu_container(src: &str) -> Container {
    let (root, _) = Root::parse(src);
    root.entries()
        .find_map(|e| match e {
            Entry::Menu(m) => Some(Container::Menu(m)),
            _ => None,
        })
        .expect("a menu")
}

fn root_container(src: &str) -> Container {
    Container::Root(Root::parse(src).0)
}

fn entry_at(src: &str, i: usize) -> Entry {
    Root::parse(src).0.entries().nth(i).expect("entry")
}

/// Move entry `i` into the first menu, entry and target from one parse.
fn move_in_menu(src: &str, i: usize, idx: usize) -> Result<Vec<TextEdit>, EditError> {
    let (root, _) = Root::parse(src);
    let target = root
        .entries()
        .find_map(|e| match e {
            Entry::Menu(m) => Some(Container::Menu(m)),
            _ => None,
        })
        .expect("a menu");
    move_entry(&root.entries().nth(i).expect("entry"), &target, idx)
}

/// Move entry `i` within the root, entry and target from one parse.
fn move_in_root(src: &str, i: usize, idx: usize) -> Result<Vec<TextEdit>, EditError> {
    let (root, _) = Root::parse(src);
    let e = root.entries().nth(i).expect("entry");
    move_entry(&e, &Container::Root(root), idx)
}

#[test]
fn insert_into_menu_matches_tabs() {
    let src = "menu(title='m'){\n\titem(title='a')\n}\n";
    let out = apply_edits(
        src,
        &insert_entry(&menu_container(src), 1, "item(title='b')").unwrap(),
    )
    .unwrap();
    assert_eq!(
        out,
        "menu(title='m'){\n\titem(title='a')\n\titem(title='b')\n}\n"
    );
}

#[test]
fn insert_preserves_crlf() {
    let src = "menu(title='m'){\r\n    item(title='a')\r\n}\r\n";
    let out = apply_edits(
        src,
        &insert_entry(&menu_container(src), 0, "separator").unwrap(),
    )
    .unwrap();
    assert_eq!(
        out,
        "menu(title='m'){\r\n    separator\r\n    item(title='a')\r\n}\r\n"
    );
}

#[test]
fn insert_into_empty_inline_body() {
    let src = "menu(title='m'){ }\n";
    let out = apply_edits(
        src,
        &insert_entry(&menu_container(src), 0, "item(title='a')").unwrap(),
    )
    .unwrap();
    assert_eq!(out, "menu(title='m'){\n    item(title='a')\n}\n");
}

#[test]
fn insert_into_empty_body_uses_file_tabs_and_parent_indent() {
    let src = "menu(title='o'){\n\tmenu(title='m'){\n\t}\n\titem(title='z')\n}\n";
    let (root, _) = Root::parse(src);
    let Entry::Menu(outer) = root.entries().next().unwrap() else {
        panic!()
    };
    let Entry::Menu(inner) = outer.body().remove(0) else {
        panic!()
    };
    let out = apply_edits(
        src,
        &insert_entry(&Container::Menu(inner), 0, "item(title='a')").unwrap(),
    )
    .unwrap();
    assert_eq!(
        out,
        "menu(title='o'){\n\tmenu(title='m'){\n\t\titem(title='a')\n\t}\n\titem(title='z')\n}\n"
    );
}

#[test]
fn insert_multiline_entry_indents_every_line() {
    let src = "menu(title='m'){\n\titem(title='a')\n}\n";
    let out = apply_edits(
        src,
        &insert_entry(&menu_container(src), 0, "item(title='b'\n\tcmd='c')").unwrap(),
    )
    .unwrap();
    assert_eq!(
        out,
        "menu(title='m'){\n\titem(title='b'\n\t\tcmd='c')\n\titem(title='a')\n}\n"
    );
}

#[test]
fn insert_keeps_attached_comment_glued_to_its_entry() {
    let src = "item(title='a')\n// about b\nitem(title='b')\n";
    let out = apply_edits(
        src,
        &insert_entry(&root_container(src), 1, "separator").unwrap(),
    )
    .unwrap();
    assert_eq!(
        out,
        "item(title='a')\nseparator\n// about b\nitem(title='b')\n"
    );
}

#[test]
fn insert_append_to_root_and_without_trailing_newline() {
    let src = "item(title='a')\n";
    let out = apply_edits(
        src,
        &insert_entry(&root_container(src), 1, "separator").unwrap(),
    )
    .unwrap();
    assert_eq!(out, "item(title='a')\nseparator\n");
    let src = "item(title='a')";
    let out = apply_edits(
        src,
        &insert_entry(&root_container(src), 9, "separator").unwrap(),
    )
    .unwrap();
    assert_eq!(out, "item(title='a')\nseparator\n");
    let out = apply_edits(
        "",
        &insert_entry(&root_container(""), 0, "separator").unwrap(),
    )
    .unwrap();
    assert_eq!(out, "separator\n");
}

#[test]
fn insert_at_root_start_with_bom_stays_after_bom() {
    let src = "\u{FEFF}item(title='a')\n";
    let out = apply_edits(
        src,
        &insert_entry(&root_container(src), 0, "separator").unwrap(),
    )
    .unwrap();
    assert_eq!(out, "\u{FEFF}separator\nitem(title='a')\n");
}

#[test]
fn insert_after_inline_sibling_before_close_brace() {
    let src = "menu(title='m'){ item(title='a') }\n";
    let out = apply_edits(
        src,
        &insert_entry(&menu_container(src), 1, "item(title='b')").unwrap(),
    )
    .unwrap();
    assert_eq!(
        out,
        "menu(title='m'){ item(title='a')\n    item(title='b')\n}\n"
    );
}

#[test]
fn delete_keeps_comment_above() {
    let src = "// Git Bash\nitem(title='a') // gone\nitem(title='b')\n";
    let first = entry_at(src, 0);
    assert_eq!(
        apply_edits(src, &delete_entry(&first)).unwrap(),
        "// Git Bash\nitem(title='b')\n"
    );
}

#[test]
fn delete_multiline_entry_and_crlf() {
    let src = "item(title='a'\r\n\tcmd='x')\r\nitem(title='b')\r\n";
    assert_eq!(
        apply_edits(src, &delete_entry(&entry_at(src, 0))).unwrap(),
        "item(title='b')\r\n"
    );
}

#[test]
fn delete_last_entry_without_trailing_newline() {
    let src = "item(title='a')\nitem(title='b')";
    assert_eq!(
        apply_edits(src, &delete_entry(&entry_at(src, 1))).unwrap(),
        "item(title='a')\n"
    );
}

#[test]
fn delete_inline_entry_takes_one_space() {
    let src = "menu(title='m'){ item(title='a') item(title='b') }\n";
    let (root, _) = Root::parse(src);
    let Entry::Menu(m) = root.entries().next().unwrap() else {
        panic!()
    };
    let body = m.body();
    assert_eq!(
        apply_edits(src, &delete_entry(&body[0])).unwrap(),
        "menu(title='m'){ item(title='b') }\n"
    );
    assert_eq!(
        apply_edits(src, &delete_entry(&body[1])).unwrap(),
        "menu(title='m'){ item(title='a') }\n"
    );
}

#[test]
fn move_into_submenu_reindents() {
    let src = "item(title='x'\n\tcmd='y')\nmenu(title='m'){\n\titem(title='a')\n}\n";
    let edits = move_in_menu(src, 0, 1).unwrap();
    assert_eq!(
        apply_edits(src, &edits).unwrap(),
        "menu(title='m'){\n\titem(title='a')\n\titem(title='x'\n\t\tcmd='y')\n}\n"
    );
}

/// At the top level `menu {` is a settings section, so a submenu gets its `( )` on the way there.
#[test]
fn a_submenu_without_a_list_gets_one_at_the_top_level() {
    let src = "menu(title='o') {\n\t// c\n\tmenu {\n\t\titem(title='a')\n\t}\n\tseparator\n}\n";
    let root = Root::parse(src).0;
    let Some(Entry::Menu(outer)) = root.entries().next() else {
        panic!()
    };
    let sub = outer.body().remove(0);
    let moved = "// c\nmenu() {\n\titem(title='a')\n}\n";
    let left = "menu(title='o') {\n\tseparator\n}\n";
    let edits = move_entry(&sub, &Container::Root(root.clone()), 1).unwrap();
    let new = apply_edits(src, &edits).unwrap();
    assert_eq!(new, format!("{left}{moved}"));
    assert_eq!(Root::parse(&new).1, []);

    let other = Root::parse("// other\r\n").0;
    let mv = move_entry_between(&sub, &Container::Root(other), 0).unwrap();
    assert_eq!(apply_edits(src, &mv.source).unwrap(), left);
    assert_eq!(
        apply_edits("// other\r\n", &mv.target).unwrap(),
        format!("// other\n{moved}").replace('\n', "\r\n")
    );

    // Into another menu it stays as it is.
    let src = "menu(title='o') {\n\tmenu {}\n}\nmenu(title='p') {\n}\n";
    let root = Root::parse(src).0;
    let menus: Vec<Entry> = root.entries().collect();
    let [Entry::Menu(o), Entry::Menu(p)] = &menus[..] else {
        panic!()
    };
    let edits = move_entry(&o.body()[0], &Container::Menu(p.clone()), 0).unwrap();
    assert_eq!(
        apply_edits(src, &edits).unwrap(),
        "menu(title='o') {\n}\nmenu(title='p') {\n\tmenu {}\n}\n"
    );
}

#[test]
fn move_leaves_multiline_string_content_untouched() {
    let src = "\titem(title='x' image='<svg>\n  <path/>\n</svg>')\nmenu(title='m'){\n\titem(title='a')\n}\n";
    let edits = move_in_menu(src, 0, 0).unwrap();
    assert_eq!(
        apply_edits(src, &edits).unwrap(),
        "menu(title='m'){\n\titem(title='x' image='<svg>\n  <path/>\n</svg>')\n\titem(title='a')\n}\n"
    );
}

#[test]
fn move_carries_trailing_comment() {
    let src = "item(title='x') // note\nmenu(title='m'){\n}\n";
    let edits = move_in_menu(src, 0, 0).unwrap();
    assert_eq!(
        apply_edits(src, &edits).unwrap(),
        "menu(title='m'){\n    item(title='x') // note\n}\n"
    );
}

#[test]
fn move_within_root_reorders() {
    let src = "item(title='a')\n// b\nitem(title='b')\nitem(title='c')\n";
    let edits = move_in_root(src, 0, 2).unwrap();
    assert_eq!(
        apply_edits(src, &edits).unwrap(),
        "// b\nitem(title='b')\nitem(title='a')\nitem(title='c')\n"
    );
}

#[test]
fn move_next_to_itself_is_noop() {
    for src in [
        "item(title='a')\nitem(title='b') // t\nitem(title='c')\n",
        "menu(title='m'){\n\titem(title='a')\n\titem(title='b')\n}\n",
    ] {
        let (root, _) = Root::parse(src);
        let (c, e, own) = match root.entries().next().unwrap() {
            Entry::Menu(m) => (Container::Menu(m.clone()), m.body().remove(1), 1),
            _ => (
                Container::Root(root.clone()),
                root.entries().nth(1).unwrap(),
                1,
            ),
        };
        for idx in [own, own + 1] {
            let edits = move_entry(&e, &c, idx).unwrap();
            assert_eq!(apply_edits(src, &edits).unwrap(), src, "index {idx}");
        }
    }
}

#[test]
fn move_next_to_itself_when_last_in_file() {
    let src = "item(title='a')\nitem(title='b')\n";
    assert_eq!(
        apply_edits(src, &move_in_root(src, 1, 2).unwrap()).unwrap(),
        src
    );
}

#[test]
fn move_last_inline_entry_to_end_of_same_menu() {
    let src = "menu(title='m'){ item(title='a') }\n";
    let (root, _) = Root::parse(src);
    let Entry::Menu(m) = root.entries().next().unwrap() else {
        panic!()
    };
    let e = m.body().remove(0);
    let out = apply_edits(src, &move_entry(&e, &Container::Menu(m), 1).unwrap()).unwrap();
    let (_, errs) = Root::parse(&out);
    assert!(errs.is_empty(), "{out:?}");
    assert_eq!(out.matches("item(title='a')").count(), 1);
}

#[test]
fn move_into_itself_is_noop() {
    let src = "menu(title='m'){\n\tmenu(title='n'){\n\t}\n}\n";
    let (root, _) = Root::parse(src);
    let Entry::Menu(outer) = root.entries().next().unwrap() else {
        panic!()
    };
    let e = Entry::Menu(outer.clone());
    assert!(
        move_entry(&e, &Container::Menu(outer.clone()), 0)
            .unwrap()
            .is_empty()
    );
    let Entry::Menu(inner) = outer.body().remove(0) else {
        panic!()
    };
    assert!(
        move_entry(&e, &Container::Menu(inner), 0)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn newline_style_detection() {
    assert_eq!(newline_style("a\r\nb\n"), "\r\n");
    assert_eq!(newline_style("a\nb\r\n"), "\n");
    assert_eq!(newline_style("abc"), "\n");
}

#[test]
fn indent_unit_detection() {
    assert_eq!(indent_unit("menu{\n\titem\n}\n"), "\t");
    assert_eq!(indent_unit("menu{\n  item\n    x\n}\n"), "  ");
    assert_eq!(indent_unit("item\n"), "    ");
    // Lines inside a multi-line string do not count.
    assert_eq!(
        indent_unit("item(a='x\n\ty\n  z')\nmenu{\n    item\n}\n"),
        "    "
    );
}

#[test]
fn develop_fixture_edit_is_local() {
    let src = include_str!("../../nss-syntax/tests/fixtures/user/imports/develop.nss");
    let (root, _) = Root::parse(src);
    let Entry::Menu(develop) = root
        .entries()
        .find(|e| matches!(e, Entry::Menu(_)))
        .unwrap()
    else {
        unreachable!()
    };
    let git = develop
        .body()
        .into_iter()
        .find_map(|e| match e {
            Entry::Menu(m)
                if m.prop("title").and_then(|p| p.value_text()).as_deref() == Some("'git'") =>
            {
                Some(m)
            }
            _ => None,
        })
        .expect("git submenu");
    let out = apply_edits(
        src,
        &insert_entry(&Container::Menu(git), 1, "item(title='zzz-new' cmd='x')").unwrap(),
    )
    .unwrap();
    let old: Vec<&str> = src.lines().collect();
    let new: Vec<&str> = out.lines().collect();
    assert_eq!(new.len(), old.len() + 1);
    let added = "\t\titem(title='zzz-new' cmd='x')";
    let nl = newline_style(src);
    assert_eq!(out.replacen(&format!("{added}{nl}"), "", 1), src);
    let at = new.iter().position(|l| *l == added).expect("added line");
    let mut rest = new.clone();
    rest.remove(at);
    assert_eq!(rest, old);
    // The line right above is the 'init' item: inserted at index 1.
    assert!(new[at - 1].contains("title='init'"));
}

#[test]
fn insert_before_detached_or_trailing_comment_goes_below_it() {
    // Blank line: the comment is detached from the entry.
    let src = "item(title='a')\n// note\n\nitem(title='b')\n";
    let out = apply_edits(
        src,
        &insert_entry(&root_container(src), 1, "separator").unwrap(),
    )
    .unwrap();
    assert_eq!(
        out,
        "item(title='a')\n// note\n\nseparator\nitem(title='b')\n"
    );
    // A trailing comment on the previous entry's line is not attached.
    let src = "item(title='a') // about a\nitem(title='b')\n";
    let out = apply_edits(
        src,
        &insert_entry(&root_container(src), 1, "separator").unwrap(),
    )
    .unwrap();
    assert_eq!(
        out,
        "item(title='a') // about a\nseparator\nitem(title='b')\n"
    );
    // Multi-line comment blocks and block comments stay glued.
    let src = "item(title='a')\n// l1\n/* l2\n   l3 */\nitem(title='b')\n";
    let out = apply_edits(
        src,
        &insert_entry(&root_container(src), 1, "separator").unwrap(),
    )
    .unwrap();
    assert_eq!(
        out,
        "item(title='a')\nseparator\n// l1\n/* l2\n   l3 */\nitem(title='b')\n"
    );
}

#[test]
fn insert_does_not_reindent_lines_inside_strings() {
    let src = "menu(title='m'){\n\titem(title='a')\n}\n";
    let entry = "item(image='<svg>\n  <p/>\n</svg>'\ntitle='b')";
    let out = apply_edits(src, &insert_entry(&menu_container(src), 1, entry).unwrap()).unwrap();
    assert_eq!(
        out,
        "menu(title='m'){\n\titem(title='a')\n\titem(image='<svg>\n  <p/>\n</svg>'\n\ttitle='b')\n}\n"
    );
}

#[test]
fn move_takes_attached_comment_block_along() {
    let src = "// b\nitem(title='b')\nitem(title='c')\nmenu(title='m'){\n\titem(title='a')\n}\n";
    let edits = move_in_menu(src, 0, 1).unwrap();
    assert_eq!(
        apply_edits(src, &edits).unwrap(),
        "item(title='c')\nmenu(title='m'){\n\titem(title='a')\n\t// b\n\titem(title='b')\n}\n"
    );
    // A detached comment stays behind.
    let src = "// keep\n\nitem(title='b')\nmenu(title='m'){\n}\n";
    let edits = move_in_menu(src, 0, 0).unwrap();
    assert_eq!(
        apply_edits(src, &edits).unwrap(),
        "// keep\n\nmenu(title='m'){\n    item(title='b')\n}\n"
    );
}

#[test]
fn delete_still_leaves_comment_above() {
    let src = "// b\nitem(title='b')\n";
    assert_eq!(
        apply_edits(src, &delete_entry(&entry_at(src, 0))).unwrap(),
        "// b\n"
    );
}

#[test]
fn move_with_comment_before_inline_sibling_does_not_comment_it_out() {
    let src = "item(title='x') // note\nmenu(title='m'){ item(title='a') item(title='b') }\n";
    let (root, _) = Root::parse(src);
    let Entry::Menu(m) = root.entries().nth(1).unwrap() else {
        panic!()
    };
    let edits = move_entry(&root.entries().next().unwrap(), &Container::Menu(m), 1).unwrap();
    let out = apply_edits(src, &edits).unwrap();
    let (root, errs) = Root::parse(&out);
    assert!(errs.is_empty(), "{out:?}");
    let Entry::Menu(m) = root.entries().next().unwrap() else {
        panic!()
    };
    let titles: Vec<_> = m
        .body()
        .iter()
        .map(|e| match e {
            Entry::Item(i) => i.prop("title").and_then(|p| p.value_text()).unwrap(),
            _ => String::new(),
        })
        .collect();
    assert_eq!(titles, ["'a'", "'x'", "'b'"], "{out:?}");
    assert!(out.contains("// note"));
}

#[test]
fn noop_moves_are_byte_exact() {
    let src = "item(title='a')\nitem(title='b')   // t\nitem(title='c')\n";
    for idx in [1, 2] {
        assert!(move_in_root(src, 1, idx).unwrap().is_empty());
    }
    let src = "item(title='a')\nitem(title='b')";
    assert!(move_in_root(src, 1, 2).unwrap().is_empty());
    assert!(move_in_root(src, 1, 99).unwrap().is_empty());
}

#[test]
fn a_comment_holding_an_opener_moves_whole() {
    let src = "item(title='0')\n/* old notes\n/* inner */\nitem(title='a')\nitem(title='b')\n";
    let root = root_container(src);
    let a = root.entries()[1].clone();
    assert_eq!(
        apply_edits(src, &move_entry(&a, &root, 0).unwrap()).unwrap(),
        "/* old notes\n/* inner */\nitem(title='a')\nitem(title='0')\nitem(title='b')\n"
    );
    assert_eq!(
        apply_edits(src, &insert_entry(&root, 1, "separator").unwrap()).unwrap(),
        "item(title='0')\nseparator\n/* old notes\n/* inner */\nitem(title='a')\nitem(title='b')\n"
    );
    // Two comments on one line, and one that spans lines: the whole block.
    let src = "item(title='0')\n/* a */ /* b */\n/* c\n\n d */ // e\nitem(title='a')\n";
    let root = root_container(src);
    let a = root.entries()[1].clone();
    assert_eq!(
        apply_edits(src, &move_entry(&a, &root, 0).unwrap()).unwrap(),
        "/* a */ /* b */\n/* c\n\n d */ // e\nitem(title='a')\nitem(title='0')\n"
    );
}

#[test]
fn a_string_ending_like_a_comment_is_not_one() {
    let src = "item(title='0' cmd='x\n// y')\nitem(title='a')\n";
    let root = root_container(src);
    let a = root.entries()[1].clone();
    assert_eq!(
        apply_edits(src, &move_entry(&a, &root, 0).unwrap()).unwrap(),
        "item(title='a')\nitem(title='0' cmd='x\n// y')\n"
    );
}

/// Finding the indent takes about as long as a parse, however many strings the file has.
#[test]
fn indent_unit_is_linear() {
    let line = "    item(title='a' where=str.len('x')>2 cmd='c' args='d')\n";
    let src = format!("menu(title='m')\n{{\n{}}}\n", line.repeat(20_000));
    let start = std::time::Instant::now();
    Root::parse(&src);
    let parse = start.elapsed();
    let start = std::time::Instant::now();
    assert_eq!(indent_unit(&src), "    ");
    let took = start.elapsed();
    assert!(took < parse * 4, "{took:?}, a parse takes {parse:?}");
}
