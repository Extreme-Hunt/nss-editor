use nss_syntax::SyntaxKind::{self, *};
use nss_syntax::lexer::{InterpSegment, interp_segments, lex};
use nss_syntax::{parse_expression, parse_statements};

#[test]
fn parse_expression_round_trips() {
    for src in ["a.b(1)+2", "x = y ? 1 : 2", "sel.path.quote", "''", "("] {
        let (node, _) = parse_expression(src);
        assert_eq!(node.kind(), ROOT);
        assert_eq!(node.to_string(), src);
    }
    let (node, errors) = parse_expression("x = y ? 1 : 2");
    assert!(errors.is_empty());
    assert!(node.descendants().any(|n| n.kind() == ASSIGN_EXPR));
    let (_, errors) = parse_expression("(");
    assert!(!errors.is_empty());
}

#[test]
fn parse_expression_trailing_tokens_are_an_error_node() {
    let (node, errors) = parse_expression("a b");
    assert_eq!(node.to_string(), "a b");
    assert!(!errors.is_empty());
    assert!(node.children().any(|n| n.kind() == ERROR));
}

#[test]
fn parse_expression_incomplete_does_not_panic() {
    let (node, errors) = parse_expression("1+");
    assert!(!errors.is_empty());
    assert_eq!(node.to_string(), "1+");
    let (node, errors) = parse_expression("");
    assert!(!errors.is_empty());
    assert_eq!(node.to_string(), "");
}

#[test]
fn parse_statements_wraps_in_synthetic_block() {
    for src in ["y=2", " a = 1, b(2) \n", "if(x){y=1} else {y=2}", "}", ""] {
        let (node, _) = parse_statements(src);
        assert_eq!(node.kind(), ROOT);
        assert_eq!(node.to_string(), src);
    }
    let (node, errors) = parse_statements("y=2 z=3");
    assert!(errors.is_empty(), "{errors:?}");
    let block = node.children().next().unwrap();
    assert_eq!(block.kind(), BLOCK_EXPR);
    assert_eq!(
        block.children().filter(|n| n.kind() == ASSIGN_EXPR).count(),
        2
    );
    assert!(parse_statements("}").1.len() == 1);
}

#[derive(Debug, PartialEq)]
enum K {
    Text,
    At,
    Expr,
    Block,
    Str,
}

fn kind(s: &InterpSegment) -> K {
    match s {
        InterpSegment::Text(_) => K::Text,
        InterpSegment::At => K::At,
        InterpSegment::Expr(_) => K::Expr,
        InterpSegment::Block(_) => K::Block,
        InterpSegment::Str(_) => K::Str,
    }
}

#[test]
fn segments_cover_text() {
    let tok = r#"'a @sel.path b @@ @(x+1) @{y=2} @"q" @ end'"#;
    let segs = interp_segments(tok);
    let kinds: Vec<K> = segs.iter().map(kind).collect();
    assert_eq!(
        kinds,
        [
            K::Text,
            K::Expr,
            K::Text,
            K::At,
            K::Text,
            K::Expr,
            K::Text,
            K::Block,
            K::Text,
            K::Str,
            K::Text
        ]
    );
    let slices: Vec<&str> = segs
        .iter()
        .filter_map(|s| match s {
            InterpSegment::Expr(r) | InterpSegment::Block(r) | InterpSegment::Str(r) => {
                Some(&tok[r.clone()])
            }
            _ => None,
        })
        .collect();
    assert_eq!(slices, ["sel.path", "x+1", "y=2", "q"]);

    // Rebuild the inner text from the ranges plus the delimiters.
    let mut rebuilt = String::new();
    for s in &segs {
        match s {
            InterpSegment::Text(r) => rebuilt.push_str(&tok[r.clone()]),
            InterpSegment::At => rebuilt.push_str("@@"),
            InterpSegment::Expr(r) => {
                if tok[..r.start].ends_with("@(") {
                    rebuilt.push_str(&format!("@({})", &tok[r.clone()]));
                } else {
                    assert!(tok[..r.start].ends_with('@'));
                    rebuilt.push('@');
                    rebuilt.push_str(&tok[r.clone()]);
                }
            }
            InterpSegment::Block(r) => rebuilt.push_str(&format!("@{{{}}}", &tok[r.clone()])),
            InterpSegment::Str(r) => rebuilt.push_str(&format!("@\"{}\"", &tok[r.clone()])),
        }
    }
    assert_eq!(rebuilt, &tok[1..tok.len() - 1]);
}

#[test]
fn segments_paren_does_not_continue_with_member() {
    let tok = "'@(dt).txt'";
    let segs = interp_segments(tok);
    assert_eq!(segs.len(), 2);
    assert!(matches!(&segs[0], InterpSegment::Expr(r) if &tok[r.clone()] == "dt"));
    assert!(matches!(&segs[1], InterpSegment::Text(r) if &tok[r.clone()] == ".txt"));

    let tok = "'@sel.path.quote'";
    let segs = interp_segments(tok);
    assert_eq!(segs.len(), 1);
    assert!(matches!(&segs[0], InterpSegment::Expr(r) if &tok[r.clone()] == "sel.path.quote"));
}

#[test]
fn segments_handle_odd_strings() {
    for tok in [
        "''",
        "'",
        "'@'",
        "'@",
        "'@(",
        "'@(a'",
        "'@\"abc",
        "`@{x}`",
        "'@a(1)[2].b'",
    ] {
        let _ = interp_segments(tok);
    }
    assert!(interp_segments("''").is_empty());
    let tok = "'@\"abc";
    assert!(matches!(&interp_segments(tok)[0], InterpSegment::Str(r) if &tok[r.clone()] == "abc"));
}

/// Unclosed groups run to the end of the token: the inner range keeps everything the
/// scanner consumed, even when the last char happens to equal the closer.
#[test]
fn unclosed_groups_keep_their_whole_body() {
    let expr = |tok: &str| match &interp_segments(tok)[..] {
        [InterpSegment::Expr(r)] => tok[r.clone()].to_string(),
        other => panic!("{tok}: {other:?}"),
    };
    assert_eq!(expr("'@((a)"), "(a)");
    assert_eq!(expr("'@(x'"), "x'");
    let block = |tok: &str| match &interp_segments(tok)[..] {
        [InterpSegment::Block(r)] => tok[r.clone()].to_string(),
        other => panic!("{tok}: {other:?}"),
    };
    assert_eq!(block("'@{{a}"), "{a}");
    // A closed group drops exactly its closer.
    assert_eq!(expr("'@((a))'"), "(a)");
    // An unterminated `@"` stops before the newline and keeps its whole body.
    let tok = "'@\"a\\\n";
    assert!(
        matches!(&interp_segments(tok)[..], [InterpSegment::Str(r), ..] if &tok[r.clone()] == "a\\")
    );
}

fn walk(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out.sort();
    out
}

/// Fixture files (path suffix) whose interpolations may fail to parse. Empty: every
/// interpolation in every fixture parses cleanly.
const UPSTREAM_ALLOWLIST: &[&str] = &[];

#[test]
fn segments_match_lexer() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let (mut files, mut strings, mut exprs) = (0, 0, 0);
    let mut failures = Vec::new();
    for path in walk(&dir)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e == "nss"))
    {
        let raw = String::from_utf8(std::fs::read(&path).unwrap()).unwrap();
        let text = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw);
        let rel = path
            .strip_prefix(&dir)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let allowed = UPSTREAM_ALLOWLIST.iter().any(|a| rel.ends_with(a));
        let mut at = 0usize;
        for t in lex(text) {
            let len = usize::from(t.len);
            let tok = &text[at..at + len];
            at += len;
            if !matches!(t.kind, SyntaxKind::SQ_STRING | SyntaxKind::BT_STRING) {
                continue;
            }
            strings += 1;
            for seg in interp_segments(tok) {
                let (inner, is_block) = match &seg {
                    InterpSegment::Expr(r) => (&tok[r.clone()], false),
                    InterpSegment::Block(r) => (&tok[r.clone()], true),
                    _ => continue,
                };
                exprs += 1;
                let (node, errors) = if is_block {
                    parse_statements(inner)
                } else {
                    parse_expression(inner)
                };
                assert_eq!(node.to_string(), inner);
                if !errors.is_empty() && !allowed {
                    failures.push(format!("{rel}: {inner:?}: {errors:?}"));
                }
            }
        }
        files += 1;
    }
    assert_eq!(files, 21);
    assert!(strings > 0 && exprs > 0);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

proptest::proptest! {
    #![proptest_config(proptest::prelude::ProptestConfig::with_cases(2000))]
    #[test]
    fn entry_points_are_lossless(s in "[a-z(){}\\[\\]='\"`@$#.,:\\-+*/!<>&|?\\\\ \n\t0-9]{0,200}") {
        proptest::prop_assert_eq!(parse_expression(&s).0.to_string(), s.clone());
        proptest::prop_assert_eq!(parse_statements(&s).0.to_string(), s.clone());
        let tok = format!("'{s}'");
        for seg in interp_segments(&tok) {
            if let InterpSegment::Text(r)
            | InterpSegment::Expr(r)
            | InterpSegment::Block(r)
            | InterpSegment::Str(r) = seg
            {
                proptest::prop_assert!(r.start <= r.end && r.end <= tok.len());
                let _ = &tok[r];
            }
        }
    }
}
