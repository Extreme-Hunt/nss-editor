use nss_model::edit::{TextEdit, apply_edits};
use nss_model::format::{FormatError, FormatOptions, Indent, format};
use nss_syntax::{SyntaxKind, parse};
use std::path::{Path, PathBuf};

const TABS: FormatOptions = FormatOptions {
    indent: Indent::Tabs,
};

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../nss-syntax/tests/fixtures")
}

/// Every `.nss` fixture as (path relative to the fixtures dir, text), sorted.
fn fixtures() -> Vec<(String, String)> {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, root, out);
            } else if path.extension().is_some_and(|e| e == "nss") {
                let rel = path.strip_prefix(root).unwrap().to_string_lossy();
                let text = std::fs::read_to_string(&path).unwrap();
                out.push((rel.replace('\\', "/"), text));
            }
        }
    }
    let root = fixtures_dir();
    let mut out = Vec::new();
    walk(&root, &root, &mut out);
    out.sort();
    assert_eq!(out.len(), 21, "fixture count changed");
    out
}

fn fixture(rel: &str) -> String {
    std::fs::read_to_string(fixtures_dir().join(rel)).unwrap()
}

/// Fixtures that parse cleanly; the others must be refused. Prints what was skipped.
fn clean_fixtures() -> Vec<(String, String)> {
    let mut clean = Vec::new();
    for (name, text) in fixtures() {
        let errors = parse(&text).errors().len();
        if errors == 0 {
            clean.push((name, text));
        } else {
            println!("skipped {name}: {errors} parse errors");
            assert_eq!(
                format(&text, &FormatOptions::default()),
                Err(FormatError::ParseErrors { errors })
            );
        }
    }
    assert!(
        clean.len() >= 18,
        "only {} fixtures parse cleanly",
        clean.len()
    );
    clean
}

fn fmt_with(src: &str, opts: &FormatOptions) -> String {
    let edits = format(src, opts).expect("formats");
    assert_minimal(src, &edits);
    let out = apply_edits(src, &edits).unwrap();
    assert!(
        parse(&out).errors().is_empty(),
        "formatting broke the parse:\n{out}"
    );
    out
}

fn fmt(src: &str) -> String {
    fmt_with(src, &TABS)
}

/// Sorted, non-overlapping, and each edit really changes something.
fn assert_minimal(src: &str, edits: &[TextEdit]) {
    for pair in edits.windows(2) {
        assert!(
            pair[0].range.end() <= pair[1].range.start(),
            "unsorted or overlapping: {pair:?}"
        );
    }
    for e in edits {
        assert_ne!(&src[e.range], e.insert, "no-op edit {e:?}");
        assert!(
            src[e.range].chars().all(char::is_whitespace),
            "edit touches non-whitespace: {e:?}"
        );
        assert!(
            e.insert.chars().all(char::is_whitespace),
            "edit inserts non-whitespace: {e:?}"
        );
    }
}

/// (kind, text) of every non-whitespace token: comments and strings included, so their text
/// must match byte for byte.
fn significant_tokens(src: &str) -> Vec<(SyntaxKind, String)> {
    parse(src)
        .syntax()
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() != SyntaxKind::WHITESPACE)
        .map(|t| (t.kind(), t.text().to_string()))
        .collect()
}

fn texts_of(src: &str, kinds: &[SyntaxKind]) -> Vec<String> {
    significant_tokens(src)
        .into_iter()
        .filter(|(k, _)| kinds.contains(k))
        .map(|(_, t)| t)
        .collect()
}

const COMMENTS: &[SyntaxKind] = &[SyntaxKind::LINE_COMMENT, SyntaxKind::BLOCK_COMMENT];
const STRINGS: &[SyntaxKind] = &[
    SyntaxKind::SQ_STRING,
    SyntaxKind::BT_STRING,
    SyntaxKind::DQ_STRING,
];

#[test]
fn only_whitespace_changes() {
    for opts in [
        FormatOptions::default(),
        TABS,
        FormatOptions {
            indent: Indent::Spaces(2),
        },
    ] {
        for (name, src) in clean_fixtures() {
            let out = fmt_with(&src, &opts);
            assert!(
                parse(&out).errors().is_empty(),
                "{name}: formatting broke the parse"
            );
            let non_trivia = |s: &str| -> Vec<(SyntaxKind, String)> {
                significant_tokens(s)
                    .into_iter()
                    .filter(|(k, _)| !k.is_trivia())
                    .collect()
            };
            assert_eq!(non_trivia(&src), non_trivia(&out), "{name}: tokens changed");
            assert_eq!(
                texts_of(&src, COMMENTS),
                texts_of(&out, COMMENTS),
                "{name}: comments"
            );
            assert_eq!(
                texts_of(&src, STRINGS),
                texts_of(&out, STRINGS),
                "{name}: strings"
            );
            assert_eq!(
                src.ends_with('\n'),
                out.ends_with('\n'),
                "{name}: final newline"
            );
        }
    }
}

#[test]
fn idempotent() {
    for opts in [FormatOptions::default(), TABS] {
        for (name, src) in clean_fixtures() {
            let once = fmt_with(&src, &opts);
            let again = format(&once, &opts).unwrap();
            assert!(again.is_empty(), "{name}: second pass edits {again:?}");
        }
    }
}

#[test]
fn formatted_text_yields_no_edits() {
    let src = "menu(title='a') {\n\titem(title='b')\n\n\t// c\n\titem(title='d' cmd='e')\n}\n";
    assert_eq!(format(src, &TABS).unwrap(), Vec::new());
}

#[test]
fn strings_untouched() {
    let src = fixture("user/imports/images.nss");
    let out = fmt_with(&src, &FormatOptions::default());
    assert_eq!(texts_of(&src, STRINGS), texts_of(&out, STRINGS));
    let svg_lines = |s: &str| s.lines().filter(|l| l.starts_with("  <")).count();
    assert!(svg_lines(&src) > 100);
    assert_eq!(svg_lines(&src), svg_lines(&out));
    assert!(out.contains("='<svg fill=\"none\" viewBox=\"0 0 16 16\">\n  <path fill=\"@color3\""));
}

#[test]
fn stray_space_line_reindented() {
    let src = fixture("user/imports/terminal.nss");
    assert!(src.contains("\n    item(title='Git Bash'"));
    let out = fmt_with(&src, &FormatOptions::default());
    assert!(out.contains("\n\titem(title='Git Bash'"), "{out}");
    assert!(!out.contains("    item(title='Git Bash'"));
}

#[test]
fn comment_after_open_brace() {
    assert_eq!(
        fmt("menu(title='a') { // note\n\n  item(title='b')\n}\n"),
        "menu(title='a') { // note\n\titem(title='b')\n}\n"
    );
}

#[test]
fn comment_between_properties() {
    assert_eq!(
        fmt("item(title='a'   /* c */   cmd='b')\n"),
        "item(title='a' /* c */ cmd='b')\n"
    );
    assert_eq!(
        fmt("item(title='a' // first\n      cmd='b')\n"),
        "item(title='a' // first\n\tcmd='b')\n"
    );
}

#[test]
fn comment_before_close_brace() {
    assert_eq!(
        fmt("menu(title='a') {\n\titem(title='b')\n\n    // last\n\n}\n"),
        "menu(title='a') {\n\titem(title='b')\n\n\t// last\n}\n"
    );
}

#[test]
fn block_comment_spanning_lines() {
    assert_eq!(
        fmt("menu(title='a') {\n      /* one\n   two  \n  */\n\titem(title='b')\n}\n"),
        "menu(title='a') {\n\t/* one\n   two  \n  */\n\titem(title='b')\n}\n"
    );
}

#[test]
fn comment_last_line_without_newline() {
    assert_eq!(
        fmt("item(title='a')\n   // end  "),
        "item(title='a')\n// end  "
    );
    assert_eq!(
        fmt("menu(title='a') {\n}\n   /* end */"),
        "menu(title='a') {\n}\n/* end */"
    );
}

#[test]
fn trailing_whitespace_and_blank_lines() {
    assert_eq!(
        fmt("item(title='a')   \n \t\n\n\n\nitem(title='b')\t\n"),
        "item(title='a')\n\nitem(title='b')\n"
    );
    assert_eq!(fmt("item(title='a')  "), "item(title='a')");
    assert_eq!(
        fmt("menu(title='a') {\n\n\titem(title='b')\n\n\n}\n"),
        "menu(title='a') {\n\titem(title='b')\n}\n"
    );
}

#[test]
fn property_spacing() {
    assert_eq!(
        fmt("item(  title = 'a'\t\tcmd='b'  )\n"),
        "item(title = 'a' cmd='b')\n"
    );
    // Around `=` the spacing is kept as written, however wide; between properties it is one.
    assert_eq!(
        fmt("item(title   =  'a'     cmd='b' // c\n)\n"),
        "item(title   =  'a' cmd='b' // c\n)\n"
    );
    // Outside property lists horizontal spacing is kept.
    assert_eq!(
        fmt("import 'a.nss'      // why\n"),
        "import 'a.nss'      // why\n"
    );
}

#[test]
fn close_brace_not_moved() {
    let src = "menu(title='a') { item(title='b') }\n";
    assert_eq!(fmt(src), src);
}

#[test]
fn continuation_lines() {
    assert_eq!(fmt("item(\ntitle='a')\n"), "item(\n\ttitle='a')\n");
    assert_eq!(
        fmt("modify(mode=mode.multiple\nwhere=this.id(\nid.a,\n      id.b\n   )\npos=1)\n"),
        "modify(mode=mode.multiple\n\twhere=this.id(\n\t\tid.a,\n\t\tid.b\n\t)\n\tpos=1)\n"
    );
    // Brackets opened on one line count once.
    assert_eq!(
        fmt("menu(title='a') {\nitem(cmd=if(a(1),\nb()))\n}\n"),
        "menu(title='a') {\n\titem(cmd=if(a(1),\n\t\tb()))\n}\n"
    );
}

#[test]
fn indent_options() {
    let src = "menu(title='a') {\n\titem(title='b')\n}\n";
    let two = FormatOptions {
        indent: Indent::Spaces(2),
    };
    assert_eq!(
        fmt_with(src, &two),
        "menu(title='a') {\n  item(title='b')\n}\n"
    );
    let detect = FormatOptions::default();
    assert_eq!(
        fmt_with(
            "menu(title='a') {\n  menu(title='b') {\n item(title='c')\n }\n}\n",
            &detect
        ),
        "menu(title='a') {\n menu(title='b') {\n  item(title='c')\n }\n}\n"
    );
}

#[test]
fn edits_are_minimal() {
    let src = "menu(title='a') {\n    item(title='b')\n\titem(title='c')\n    item(title='d')\n}\n";
    let edits = format(src, &TABS).unwrap();
    assert_eq!(edits.len(), 2, "{edits:?}");
    for e in &edits {
        assert_eq!(&src[e.range], "    ");
        assert_eq!(e.insert, "\t");
    }
}

#[test]
fn crlf_kept() {
    let lf = fixture("user/imports/terminal.nss");
    let crlf = lf.replace('\n', "\r\n");
    let out = fmt_with(&crlf, &FormatOptions::default());
    assert_eq!(
        out,
        fmt_with(&lf, &FormatOptions::default()).replace('\n', "\r\n")
    );
    // Mixed: every remaining break keeps its bytes.
    assert_eq!(
        fmt("menu(title='a') {\r\n\n\r\n  item(title='b')  \n}\r\n"),
        "menu(title='a') {\r\n\titem(title='b')\n}\r\n"
    );
    // A CRLF line comment keeps its `\r`.
    assert_eq!(
        fmt("menu(title='a') { // c\r\n\r\n  item(title='b')\r\n}"),
        "menu(title='a') { // c\r\n\titem(title='b')\r\n}"
    );
}

#[test]
fn final_newline_kept() {
    assert_eq!(
        fmt("menu(title='a') {\n  item(title='b')\n}"),
        "menu(title='a') {\n\titem(title='b')\n}"
    );
    assert_eq!(
        fmt("menu(title='a') {\n  item(title='b')\n}\n"),
        "menu(title='a') {\n\titem(title='b')\n}\n"
    );
}

#[test]
fn bom_kept() {
    assert_eq!(
        fmt("\u{FEFF}  item(title='a')\n"),
        "\u{FEFF}item(title='a')\n"
    );
    assert_eq!(
        fmt("\u{FEFF}settings\n{\n    priority=1\n}\n"),
        "\u{FEFF}settings\n{\n\tpriority=1\n}\n"
    );
}

#[test]
fn refuses_parse_errors() {
    let src = "menu(title='a') {\n  item(title='b'\n";
    let errors = parse(src).errors().len();
    assert!(errors > 0);
    let err = format(src, &TABS).unwrap_err();
    assert_eq!(err, FormatError::ParseErrors { errors });
    assert_eq!(
        err.to_string(),
        format!(
            "Fix {errors} error{} before formatting",
            if errors == 1 { "" } else { "s" }
        )
    );
    assert_eq!(
        FormatError::ParseErrors { errors: 3 }.to_string(),
        "Fix 3 errors before formatting"
    );
    assert_eq!(
        FormatError::ParseErrors { errors: 1 }.to_string(),
        "Fix 1 error before formatting"
    );
    // Fixtures with errors are refused (checked inside).
    clean_fixtures();
}

#[test]
fn truncated_fixtures_never_panic() {
    for (name, src) in fixtures() {
        let len = src.len();
        for num in 0..=12 {
            let mut at = len * num / 12;
            while !src.is_char_boundary(at) {
                at -= 1;
            }
            let part = &src[..at];
            for opts in [FormatOptions::default(), TABS] {
                if let Ok(edits) = format(part, &opts) {
                    let out =
                        apply_edits(part, &edits).unwrap_or_else(|e| panic!("{name}@{at}: {e}"));
                    assert!(
                        format(&out, &opts).unwrap().is_empty(),
                        "{name}@{at}: not idempotent"
                    );
                }
            }
        }
    }
}

const DETECT: FormatOptions = FormatOptions {
    indent: Indent::Detect,
};

#[test]
fn detect_ignores_block_comment_lines() {
    // ` * ` lines inside the comment must not make the unit one space.
    let src = "/*\n * header\n */\nmenu(title='a') {\n    item(title='b')\n}\n";
    assert_eq!(format(src, &DETECT).unwrap(), Vec::new());
    // A tab inside a block comment of a space file does not switch it to tabs.
    let src = "menu(title='a') {\n    /*\n\tnote\n    */\n  item(title='b')\n}\n";
    assert_eq!(
        fmt_with(src, &DETECT),
        "menu(title='a') {\n  /*\n\tnote\n    */\n  item(title='b')\n}\n"
    );
}

#[test]
fn detect_divides_by_level() {
    // Only the depth-2 line is indented, with 8 spaces: the unit is 4, and a second pass
    // changes nothing.
    let src = "menu(title='a') {\nmenu(title='b') {\n        item(title='c')\n}\n}\n";
    let out = fmt_with(src, &DETECT);
    assert_eq!(
        out,
        "menu(title='a') {\n    menu(title='b') {\n        item(title='c')\n    }\n}\n"
    );
    assert_eq!(format(&out, &DETECT).unwrap(), Vec::new());
    // No indented line: four spaces, as edit_entries::indent_unit gives.
    assert_eq!(
        fmt_with("menu(title='a') {\nitem(title='b')\n}\n", &DETECT),
        "menu(title='a') {\n    item(title='b')\n}\n"
    );
}

#[test]
fn at_most_one_blank_line_at_start() {
    assert_eq!(fmt("\n\n\nitem(title='a')\n"), "\nitem(title='a')\n");
    assert_eq!(
        fmt("\u{FEFF}\r\n\r\n  item(title='a')\n"),
        "\u{FEFF}\r\nitem(title='a')\n"
    );
}

#[test]
fn space_before_comment_after_paren_kept() {
    let src = "item( // note\n\ttitle='a')\n";
    assert_eq!(fmt(src), src);
    assert_eq!(
        fmt("item(   /* c */ title='a')\n"),
        "item( /* c */ title='a')\n"
    );
}

#[test]
fn zero_space_indent_refused() {
    let zero = FormatOptions {
        indent: Indent::Spaces(0),
    };
    assert_eq!(
        format("item(title='a')\n", &zero),
        Err(FormatError::BadIndent)
    );
}
