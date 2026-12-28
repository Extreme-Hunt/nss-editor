//! Duplicate, copy, cut, paste and move as text edits, byte for byte.

use nss_model::edit::{TextEdit, apply_edits};
use nss_model::edit_entries::actions::*;
use nss_model::{AstNode, Entry, Root, entry_at};
use rowan::TextSize;

/// The entry `needle` starts (or is in).
fn find(root: &Root, needle: &str) -> Entry {
    let at = root.syntax().text().to_string().find(needle).expect(needle);
    entry_at(root, TextSize::new(at as u32)).expect("an entry")
}

fn apply(src: &str, edits: &[TextEdit]) -> String {
    apply_edits(src, edits).unwrap()
}

/// The new text, and the text of the entry the action selects in it.
fn done(src: &str, action: Action) -> (String, String) {
    let new = apply(src, &action.edits);
    let root = Root::parse(&new).0;
    let entry = entry_at(&root, action.entry).unwrap();
    assert_eq!(entry.syntax().text_range().start(), action.entry);
    (new, entry.syntax().text().to_string())
}

fn duplicate(src: &str, needle: &str) -> Result<(String, String), ActionError> {
    let root = Root::parse(src).0;
    duplicate_entry(&find(&root, needle), &[]).map(|a| done(src, a))
}

fn shift(src: &str, needle: &str, to: Direction) -> Result<(String, String), ActionError> {
    let root = Root::parse(src).0;
    shift_entry(&find(&root, needle), to).map(|a| done(src, a))
}

fn paste(src: &str, at: Option<&str>, clip: &str) -> Result<(String, String), ActionError> {
    let root = Root::parse(src).0;
    let at = at.map(|n| find(&root, n));
    paste_entries(&root, at.as_ref(), clip, &[]).map(|a| done(src, a))
}

fn cut(src: &str, needle: &str) -> (String, String) {
    let root = Root::parse(src).0;
    let e = find(&root, needle);
    (entry_text(&e).unwrap(), apply(src, &cut_entry(&e).unwrap()))
}

/// Comments, blank lines, CRLF, tabs, non-ASCII text, odd spacing and unfinished text at the end.
const MESSY: &str = "// Überschrift\r\n\r\n// gehört zu Größe\r\nitem(title='Größe'\r\n\tcmd='ä')   // ß\r\n\r\n\r\nmenu(title='日本') {\r\n\t/* erst */\r\n\titem( title = 'a' )\t// eins\r\n\r\n\tseparator\r\n\timport 'x.nss'\r\n}\r\n\r\nitem(title=";

#[test]
fn duplicate_is_verbatim_and_right_below() {
    let (new, selected) = duplicate(MESSY, "item(title='Gr").unwrap();
    let copied = "// gehört zu Größe\r\nitem(title='Größe'\r\n\tcmd='ä')   // ß\r\n";
    assert_eq!(new, MESSY.replacen(copied, &copied.repeat(2), 1));
    assert_eq!(selected, "item(title='Größe'\r\n\tcmd='ä')");
    let (new, _) = duplicate(MESSY, "item( title").unwrap();
    let copied = "\t/* erst */\r\n\titem( title = 'a' )\t// eins\r\n";
    assert_eq!(new, MESSY.replacen(copied, &copied.repeat(2), 1));
}

#[test]
fn duplicate_shapes() {
    let cases = [
        // No line break at the end of the file.
        (
            "item(title='a')",
            "item",
            "item(title='a')\nitem(title='a')",
        ),
        // Entries that share a line.
        (
            "menu(title='m') { item(title='a') }\n",
            "item",
            "menu(title='m') { item(title='a') item(title='a') }\n",
        ),
        // The comment behind it is not the entry's: it stays with the first.
        (
            "  item(title='a') /* x */\n",
            "item",
            "  item(title='a') /* x */\n  item(title='a')\n",
        ),
        (
            "theme {\n  a = 1\n}\n",
            "a = 1",
            "theme {\n  a = 1\n  a = 1\n}\n",
        ),
        (
            "theme {\n  import 'a.nss'\n}\n",
            "import",
            "theme {\n  import 'a.nss'\n  import 'a.nss'\n}\n",
        ),
        // A line break inside a string is part of its value.
        (
            "\titem(title='a\n b')\r\n",
            "item",
            "\titem(title='a\n b')\n\titem(title='a\n b')\r\n",
        ),
    ];
    for (src, needle, want) in cases {
        assert_eq!(duplicate(src, needle).unwrap().0, want, "{src:?}");
    }
}

#[test]
fn duplicated_declarations_get_a_free_name() {
    let cases = [
        ("$x = 1 // c\n", "$x", "$x = 1 // c\n$x_2 = 1 // c\n"),
        ("$x=1\n$X_2=2\n", "$x", "$x=1\n$x_3=1\n$X_2=2\n"),
        ("$x_2 = $x_2\n", "$x", "$x_2 = $x_2\n$x_3 = $x_2\n"),
        (
            "@a, 'my Icon' = \\uE1\n",
            "@a",
            "@a, 'my Icon' = \\uE1\n@a_2, 'my Icon_2' = \\uE1\n",
        ),
        // A menu's own variables are only seen in it.
        (
            "menu(title='m') {\n\t$x = 1\n}\n",
            "menu",
            "menu(title='m') {\n\t$x = 1\n}\nmenu(title='m') {\n\t$x = 1\n}\n",
        ),
        (
            "menu(title='m') {\n\t$x = 1\n}\n",
            "$x",
            "menu(title='m') {\n\t$x = 1\n\t$x_2 = 1\n}\n",
        ),
    ];
    for (src, needle, want) in cases {
        assert_eq!(duplicate(src, needle).unwrap().0, want, "{src:?}");
    }
    let root = Root::parse("$x = 1\n").0;
    let action = duplicate_entry(&find(&root, "$x"), &["$x_2".into()]).unwrap();
    assert_eq!(action.renamed, [("$x".to_string(), "$x_3".to_string())]);
}

#[test]
fn a_quoted_image_name_is_free_as_the_id_it_makes() {
    let src = "@'size-16' = 1\n@size_16_2 = 2\n";
    let root = Root::parse(src).0;
    let copied = duplicate_entry(&find(&root, "@'size"), &[]).unwrap();
    let pasted = paste_entries(&root, None, "@'size-16' = 1\n", &[]).unwrap();
    let renamed = [("@size_16".to_string(), "@size_16_3".to_string())];
    assert_eq!(copied.renamed, renamed);
    assert_eq!(pasted.renamed, renamed);
    let line = "@'size-16_3' = 1\n";
    assert_eq!(
        apply(src, &copied.edits),
        format!("@'size-16' = 1\n{line}@size_16_2 = 2\n")
    );
    assert_eq!(apply(src, &pasted.edits), format!("{src}{line}"));
}

/// What is after a tab or in a comment is not in the id: a number there makes no other one.
#[test]
fn a_copied_image_name_is_numbered_where_that_counts() {
    let cases = [
        (r#""Cut\tCtrl+X""#, r#""Cut_2\tCtrl+X""#, "@cut_2"),
        ("\"Cut\tCtrl+X\"", "\"Cut_2\tCtrl+X\"", "@cut_2"),
        ("'Cut\tCtrl_7'", "'Cut_2\tCtrl_7'", "@cut_2"),
        (r#""Cut_2\bx""#, r#""Cut_3\bx""#, "@cut_3"),
        (r#""a\\tb""#, r#""a\\tb_2""#, "@a_tb_2"),
        ("'Cut/* c'", "'Cut_2/* c'", "@cut_2"),
        ("'\tx'", "'_2\tx'", "@_2"),
    ];
    for (name, written, id) in cases {
        let src = format!("@{name} = 1\n");
        let root = Root::parse(&src).0;
        let copied = duplicate_entry(&find(&root, "@"), &[]).unwrap();
        assert_eq!(copied.renamed[0].1, id, "{src}");
        let both = format!("{src}@{written} = 1\n");
        assert_eq!(apply(&src, &copied.edits), both);
        let pasted = paste_entries(&root, None, &src, &[]).unwrap();
        assert_eq!(pasted.renamed, copied.renamed);
        assert_eq!(apply(&src, &pasted.edits), both);
    }
}

#[test]
fn copied_text_has_no_outer_indentation() {
    let src = "menu(title='o') {\r\n\t\t// c\r\n\t\tmenu(title='m') {\r\n\t\t\titem(title='ü\r\n\t\tb')\r\n\r\n\t\t}  // d\r\n}\r\n";
    let root = Root::parse(src).0;
    assert_eq!(
        entry_text(&find(&root, "menu(title='m'")).unwrap(),
        "// c\r\nmenu(title='m') {\r\n\titem(title='ü\r\n\t\tb')\r\n\r\n}  // d"
    );
}

#[test]
fn cut_takes_the_comments_along() {
    let (clip, rest) = cut(MESSY, "item( title");
    assert_eq!(clip, "/* erst */\r\nitem( title = 'a' )\t// eins");
    assert_eq!(
        rest,
        MESSY.replacen("\t/* erst */\r\n\titem( title = 'a' )\t// eins\r\n", "", 1)
    );
    let (clip, rest) = cut("menu(title='m') { item(title='a') separator }", "item");
    assert_eq!(
        (clip.as_str(), rest.as_str()),
        ("item(title='a')", "menu(title='m') { separator }")
    );
}

#[test]
fn cut_and_paste_after_the_previous_entry_restores_the_text() {
    let src = "menu(title='m') {\r\n\t$v = 1\r\n\t// ü\r\n\titem(title='a'\r\n\t\tcmd='b') // c\r\n\tseparator\r\n}\r\n";
    let (clip, rest) = cut(src, "item");
    // The window hands the clipboard's text over with plain line feeds.
    let clip = clip.replace("\r\n", "\n");
    let (new, selected) = paste(&rest, Some("$v"), &clip).unwrap();
    assert_eq!(new, src);
    assert_eq!(selected, "item(title='a'\r\n\t\tcmd='b')");
}

#[test]
fn paste_places() {
    let two = "item(title='a')\n// b\nitem(title='b')\n";
    let cases: [(&str, Option<&str>, &str, &str); 9] = [
        // After the selected entry; the last one pasted is selected.
        (
            two,
            Some("item(title='a'"),
            two,
            "item(title='a')\nitem(title='a')\n// b\nitem(title='b')\n// b\nitem(title='b')\n",
        ),
        (
            "item(title='a')",
            None,
            "separator\n",
            "item(title='a')\nseparator\n",
        ),
        ("", None, "\n\nseparator\n", "separator\n"),
        // Into an empty menu, after one that has entries.
        (
            "menu(title='m') {}\n",
            Some("menu"),
            "sep",
            "menu(title='m') {\n    sep\n}\n",
        ),
        (
            "menu(title='m') {\n\tsep\n}\n",
            Some("menu"),
            "sep",
            "menu(title='m') {\n\tsep\n}\nsep\n",
        ),
        // A comment does not swallow what follows on the line.
        (
            "menu(title='m') { item(title='a') sep }",
            Some("item"),
            "sep // c",
            "menu(title='m') { item(title='a') sep // c\n sep }",
        ),
        // Selected by hand: the first line has lost its indentation.
        (
            "\tsep\n",
            Some("sep"),
            "menu(title='m') {\n        item(title='a')\n    }\n    sep",
            "\tsep\n\tmenu(title='m') {\n\t\titem(title='a')\n\t}\n\tsep\n",
        ),
        // Tabs into a file with spaces.
        (
            "menu(title='m') {\n  sep\n}\n",
            Some("sep"),
            "\titem(title='a'\n\t\tcmd='b\n\tc')",
            "menu(title='m') {\n  sep\n  item(title='a'\n    cmd='b\n\tc')\n}\n",
        ),
        (
            "theme {\n\ta = 1\n}\n",
            Some("a = 1"),
            "import 'x'\nb { c = 2 }",
            "theme {\n\ta = 1\n\timport 'x'\n\tb { c = 2 }\n}\n",
        ),
    ];
    for (src, at, clip, want) in cases {
        assert_eq!(paste(src, at, clip).unwrap().0, want, "{src:?} <- {clip:?}");
    }
}

#[test]
fn paste_renames_only_what_is_defined_already() {
    let (new, _) = paste("$x = 1\nsep\n", Some("sep"), "$x = 2\n$y = 3").unwrap();
    assert_eq!(new, "$x = 1\nsep\n$x_2 = 2\n$y = 3\n");
    // Another menu's scope.
    let src = "$x = 1\nmenu(title='m') {\n\tsep\n}\n";
    let (new, _) = paste(src, Some("sep"), "$x = 2").unwrap();
    assert_eq!(new, "$x = 1\nmenu(title='m') {\n\tsep\n\t$x = 2\n}\n");
}

#[test]
fn paste_refusals() {
    for clip in [
        "",
        "  \n",
        "hello world",
        "// only a comment",
        "item(title='a'",
        "item(title='a') )",
        "'x'",
    ] {
        let refused = paste("sep\n", None, clip);
        assert!(
            matches!(refused, Err(ActionError::NotEntries(_))),
            "{clip:?}: {refused:?}"
        );
    }
    let not_allowed = paste("theme {\n\ta = 1\n}\n", Some("a = 1"), "item(title='a')");
    assert_eq!(
        not_allowed.unwrap_err().to_string(),
        "an item cannot go in a section"
    );
    let menu = "menu(title='m') {\n\tsep\n}\n";
    for clip in ["@a = \\uE1", "sep\ntheme.a = 1"] {
        let refused = paste(menu, Some("sep"), clip);
        assert!(
            matches!(refused, Err(ActionError::NotAllowedHere { .. })),
            "{clip:?}"
        );
    }
}

#[test]
fn moves_swap_and_keep_blank_lines_and_loose_comments() {
    let src = "// A\r\nitem(title='ä')   // a\r\n\r\n// loose\r\n\r\n\tseparator\r\nitem(title='c'";
    let down =
        "\tseparator\r\n\r\n// loose\r\n\r\n// A\r\nitem(title='ä')   // a\r\nitem(title='c'";
    let (new, selected) = shift(src, "item(title='ä'", Direction::Down).unwrap();
    assert_eq!(new, down);
    assert_eq!(selected, "item(title='ä')");
    assert_eq!(shift(down, "item(title='ä'", Direction::Up).unwrap().0, src);
}

#[test]
fn moves_in_every_container() {
    let cases = [
        (
            "menu(title='m') {\n\tsep\n\timport 'x' // i\n}\n",
            "import",
            "menu(title='m') {\n\timport 'x' // i\n\tsep\n}\n",
        ),
        (
            "menu(title='m') { sep item(title='a') }",
            "item",
            "menu(title='m') { item(title='a') sep }",
        ),
        (
            "theme {\n\ta = 1\n\timport 'x'\n}",
            "import",
            "theme {\n\timport 'x'\n\ta = 1\n}",
        ),
        // The last line has no line break; it still needs none.
        (
            "sep\nitem(title='a') // c",
            "item",
            "item(title='a') // c\nsep",
        ),
        (
            "sep item(title='a')\n$x = 1\n",
            "$x",
            "sep $x = 1 item(title='a')\n",
        ),
    ];
    for (src, needle, want) in cases {
        assert_eq!(
            shift(src, needle, Direction::Up).unwrap().0,
            want,
            "{src:?}"
        );
    }
}

#[test]
fn moves_stop_at_the_ends() {
    let src = "sep\nmenu(title='m') {\n\titem(title='a')\n}\n";
    assert_eq!(shift(src, "sep", Direction::Up), Err(ActionError::First));
    assert_eq!(shift(src, "menu", Direction::Down), Err(ActionError::Last));
    assert_eq!(shift(src, "item", Direction::Up), Err(ActionError::First));
    assert_eq!(shift(src, "item", Direction::Down), Err(ActionError::Last));
}

#[test]
fn broken_entries_are_refused() {
    let src = "item(title='a')\nitem(title=\nseparator\n$x = 1\n";
    let root = Root::parse(src).0;
    let broken = find(&root, "item(title=\n");
    assert_eq!(entry_text(&broken), Err(ActionError::Broken));
    assert_eq!(cut_entry(&broken), Err(ActionError::Broken));
    assert_eq!(duplicate_entry(&broken, &[]), Err(ActionError::Broken));
    assert_eq!(
        shift_entry(&broken, Direction::Up),
        Err(ActionError::Broken)
    );
    // The unclosed `item(` would take the variable in.
    let src = "$x = 1\nitem(title='a'\n";
    assert_eq!(shift(src, "$x", Direction::Down), Err(ActionError::Broken));
    // An unclosed list ends at the next `item(`, but would take a `sep` for a property.
    let src = "item(cmd=sel.\nitem(title='b')\nsep\n// c\nitem(title='c')\n";
    assert_eq!(shift(src, "sep", Direction::Up), Err(ActionError::Broken));
    let (new, _) = shift(src, "sep", Direction::Down).unwrap();
    assert_eq!(
        new,
        "item(cmd=sel.\nitem(title='b')\n// c\nitem(title='c')\nsep\n"
    );
}

/// A submenu may do without `( )`. At the top level it would be a settings section, so the text of
/// its own gets them; in place nothing is added.
#[test]
fn a_submenu_without_a_list_is_whole() {
    let src =
        "menu(title='o') {\n\t// c\n\tmenu {\n\t\titem(title='a')\n\t}\n\titem { cmd='x' }\n}\n";
    let sub = "menu {\n";
    let root = Root::parse(src).0;
    assert_eq!(
        entry_text(&find(&root, sub)).unwrap(),
        "// c\nmenu() {\n\titem(title='a')\n}"
    );
    assert_eq!(
        entry_text(&find(&root, "item {")).unwrap(),
        "item() { cmd='x' }"
    );
    let own = "\t// c\n\tmenu {\n\t\titem(title='a')\n\t}\n";
    let (new, _) = duplicate(src, sub).unwrap();
    assert_eq!(new, src.replacen(own, &own.repeat(2), 1));
    let (new, selected) = shift(src, sub, Direction::Down).unwrap();
    assert_eq!(
        new,
        "menu(title='o') {\n\titem { cmd='x' }\n\t// c\n\tmenu {\n\t\titem(title='a')\n\t}\n}\n"
    );
    assert_eq!(shift(&new, &selected, Direction::Up).unwrap().0, src);
}

#[test]
fn a_line_break_in_a_string_is_pasted_into_any_file() {
    for (from, to) in [("\n", "\r\n"), ("\r\n", "\n")] {
        let clip = format!("item(title='a'{from}cmd='x{from}\ty')");
        let file = format!("item(title='b'){to}");
        let (new, _) = paste(&file, Some("item"), &clip).unwrap();
        assert_eq!(
            new,
            format!("item(title='b'){to}item(title='a'{to}cmd='x{to}\ty'){to}")
        );
    }
}

/// Over every entry of real files: moving down and up again, and cutting what was duplicated,
/// both restore the file.
#[test]
fn actions_on_real_files_undo_each_other() {
    let dir = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../nss-syntax/tests/fixtures/user"
    );
    let mut seen = 0;
    let mut dirs = vec![std::path::PathBuf::from(dir)];
    while let Some(d) = dirs.pop() {
        for f in std::fs::read_dir(d).unwrap().map(|f| f.unwrap().path()) {
            if f.is_dir() {
                dirs.push(f);
                continue;
            }
            if f.extension().is_none_or(|e| e != "nss") {
                continue;
            }
            let src = std::fs::read_to_string(&f).unwrap();
            let src = src.trim_start_matches('\u{FEFF}');
            let (root, _) = Root::parse(src);
            for node in root.syntax().descendants() {
                let Some(e) = Entry::cast(node) else { continue };
                let at = |text: &str, start| entry_at(&Root::parse(text).0, start).unwrap();
                match duplicate_entry(&e, &[]) {
                    Ok(copy) => {
                        let new = apply(src, &copy.edits);
                        let back = apply(&new, &cut_entry(&at(&new, copy.entry)).unwrap());
                        assert_eq!(back.trim_end(), src.trim_end(), "{f:?}: {}", e.syntax());
                        seen += 1;
                    }
                    Err(why) => panic!("{f:?}: {why}: {}", e.syntax()),
                }
                match shift_entry(&e, Direction::Down) {
                    Ok(down) => {
                        let new = apply(src, &down.edits);
                        let up = shift_entry(&at(&new, down.entry), Direction::Up).unwrap();
                        assert_eq!(apply(&new, &up.edits), src, "{f:?}: {}", e.syntax());
                    }
                    Err(why) => assert_ne!(why, ActionError::Broken, "{f:?}: {}", e.syntax()),
                }
            }
        }
    }
    assert!(seen > 100, "{seen}");
}
