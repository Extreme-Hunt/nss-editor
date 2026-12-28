//! A `where` in words, and which quick pick it is.

use nss_model::conditions::{QuickPick, in_words};

fn words(expr: &str) -> String {
    in_words(expr).unwrap_or_else(|| panic!("no words for {expr}"))
}

#[test]
fn conditions_in_words() {
    for (expr, expected) in [
        ("sel.count>1", "more than one is selected"),
        ("key.shift()", "Shift is held"),
        ("sel.file.ext.len>0", "the file has an extension"),
        (
            "package.exists(\"Terminal\")",
            "the app package Terminal is installed",
        ),
        ("path.exists('C:\\Tools\\a.exe')", "C:\\Tools\\a.exe exists"),
        ("sel.file.ext=='.x'", "the file's extension is .x"),
        ("not sel.count>1", ""),
        ("not (sel.count>1)", "no more than one is selected"),
        ("!key.shift()", "Shift isn't held"),
        ("!(sel.file.ext.len > 0)", "the file has no extension"),
        (
            "not package.exists('T')",
            "the app package T isn't installed",
        ),
        ("!path.exists('C:\\x')", "C:\\x doesn't exist"),
        ("sel.file.ext != \".x\"", "the file's extension isn't .x"),
        ("!!key.shift()", "Shift is held"),
        (
            "sel.count>1 and key.shift()",
            "more than one is selected and Shift is held",
        ),
        (
            "sel.count>1 && key.shift()",
            "more than one is selected and Shift is held",
        ),
        (
            "sel.count>1 or key.shift()",
            "more than one is selected or Shift is held",
        ),
        (
            "sel.count>1 || key.shift() || path.exists('x')",
            "more than one is selected, Shift is held or x exists",
        ),
        // Which of them belong together stays clear.
        (
            "(sel.count>1 or key.shift()) and path.exists('x')",
            "either more than one is selected or Shift is held, and x exists",
        ),
        (
            "sel.count>1 or key.shift() and path.exists('x')",
            "more than one is selected, or both Shift is held and x exists",
        ),
        (
            "not (sel.count>1 or key.shift())",
            "no more than one is selected and Shift isn't held",
        ),
    ] {
        // `not` takes only `sel.count` here.
        if expected.is_empty() {
            assert_eq!(in_words(expr), None, "{expr}");
        } else {
            assert_eq!(words(expr), expected, "{expr}");
        }
    }
}

#[test]
fn anything_else_has_no_words() {
    for expr in [
        "",
        "true",
        "sel.count>2",
        "sel.count>1 and this.count==0",
        "key.shift(1)",
        // The key's name, which is always true.
        "key.shift",
        "!key.shift",
        "key.shift and sel.count>1",
        "$sel.count>1",
        "package.exists(a)",
        "package.exists('a', 'b')",
        "path.exists('@sel.path')",
        "path.exists('')",
        "sel.file.ext=='.x'+a",
        "sel.count>1 key.shift()",
        "sel.count>1 and",
        "'sel.count>1'",
        "{ sel.count>1 }",
        "(a=sel.count>1)",
        "(sel.count>1 or key.shift() and path.exists('x')) and path.exists('y')",
    ] {
        assert_eq!(in_words(expr), None, "{expr}");
    }
    // However deep.
    assert_eq!(in_words(&"!".repeat(5000)), None);
    in_words(&vec!["key.shift()"; 5000].join(" and "));
}

#[test]
fn a_quick_pick_is_known_however_it_is_spelled() {
    for (pick, spellings) in [
        (
            QuickPick::Several,
            &[
                "sel.count>1",
                " sel.count > 1 ",
                "Sel.Count>1",
                "(sel.count>1)",
                "@(sel.count /**/> 1)",
            ][..],
        ),
        (QuickPick::Shift, &["key.shift()", "KEY.SHIFT( )"]),
        (
            QuickPick::HasExtension,
            &["sel.file.ext.len>0", "sel.file.ext.len > 0"],
        ),
    ] {
        assert!(spellings.contains(&pick.expr()));
        for text in spellings {
            assert_eq!(QuickPick::of(text), Some(pick), "{text}");
        }
    }
    for other in [
        "",
        "sel.count>0",
        "sel.count>1 and key.shift()",
        "!key.shift()",
        "key.shift",
        "!key.shift",
    ] {
        assert_eq!(QuickPick::of(other), None, "{other}");
    }
}
