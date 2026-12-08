//! Pathologically deep input must never overflow the stack: the editor reparses on the UI
//! thread, so a stack overflow would abort the process. Each case parses, prints and drops a
//! 100_000-deep input on a 1 MB stack.

use nss_syntax::parse;

const N: usize = 100_000;

fn check(name: &'static str, src: String, expect_errors: bool) {
    let handle = std::thread::Builder::new()
        .name(name.into())
        .stack_size(1 << 20)
        .spawn(move || {
            let parsed = parse(&src);
            assert_eq!(parsed.syntax().to_string(), src, "{name}: not lossless");
            let _ = format!("{:?}", parsed.syntax());
            if expect_errors {
                assert!(!parsed.errors().is_empty(), "{name}: no errors");
            }
            drop(parsed);
        })
        .unwrap();
    handle.join().unwrap_or_else(|_| panic!("{name}: panicked"));
}

#[test]
fn deep_menu_nesting() {
    check("menu", "menu{".repeat(N), true);
}

#[test]
fn deep_section_nesting() {
    check("sections", "a{".repeat(N), true);
}

#[test]
fn deep_parens() {
    check("paren", format!("x={}", "(".repeat(N)), true);
}

#[test]
fn deep_brackets() {
    check("bracket", format!("x={}", "[".repeat(N)), true);
}

#[test]
fn deep_braces() {
    check("brace", format!("item(args={})", "{".repeat(N)), true);
}

#[test]
fn deep_calls() {
    check("call", format!("x={}", "f(".repeat(N)), true);
}

#[test]
fn deep_interpolation_in_string() {
    // Unterminated by design; the lexer treats it like any unterminated string.
    check("interp", "'@(".repeat(N), true);
    check("interp-key", format!("x={}", "'@(".repeat(N)), true);
}

#[test]
fn deep_prefix_chain() {
    check("prefix", format!("x={}1", "!".repeat(N)), true);
    check("prefix-not", format!("x={}1", "not ".repeat(N)), true);
}

#[test]
fn deep_ternary_chain() {
    check("ternary", format!("x={}c", "a?b:".repeat(N)), true);
}

#[test]
fn deep_assignment_chain_in_block() {
    check("assign", format!("x{{{}1", "a=".repeat(N)), true);
}

#[test]
fn deep_left_assoc_chain() {
    check("binary", format!("x={}1", "1+".repeat(N)), true);
    check("binary-mixed", format!("x={}1", "1+2*3-".repeat(N)), true);
}

#[test]
fn deep_else_chain() {
    check("else", format!("x{{{}", "f(){} else ".repeat(N)), true);
}

#[test]
fn deep_mixed_garbage() {
    let pieces = [
        "menu{", "a{", "(", "[", "{", "f(", "!", "a?", "b:", "a=", "1+", "'@(", "x ", "item(", "}",
        ")", "]", "\"", "/*",
    ];
    let mut state = 0x2545_f491_4f6c_dd1du64;
    let mut src = String::new();
    while src.len() < N * 3 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        src.push_str(pieces[(state % pieces.len() as u64) as usize]);
    }
    check("mixed", src, true);
}

#[test]
fn deep_postfix_chains() {
    check("postfix-call", format!("x=f{}", "()".repeat(N)), true);
    check("postfix-index", format!("x=a{}", "[0]".repeat(N)), true);
    // A dotted name is one flat NAME_REF: long but not deep, so no error.
    check("postfix-member", format!("x=a{}", ".b".repeat(N)), false);
    check("postfix-mixed", format!("x=a{}", "()[0].b".repeat(N)), true);
}

#[test]
fn long_flat_chains_are_not_nesting() {
    // A generated `where` clause over many extensions is a long chain, not deep nesting.
    let alts: Vec<_> = (0..300).map(|i| format!("sel.file.ext=='.e{i}'")).collect();
    let src = format!("item(title='t' where={})", alts.join("||"));
    assert!(
        parse(&src).errors().is_empty(),
        "{:?}",
        parse(&src).errors()
    );
    let calls = format!("x=f{}", "()".repeat(300));
    assert!(parse(&calls).errors().is_empty());
}

#[test]
fn errors_are_sorted_by_position() {
    let p = parse("theme{ /*");
    let starts: Vec<_> = p.errors().iter().map(|e| e.range.start()).collect();
    assert!(starts.len() >= 2, "{:?}", p.errors());
    assert!(starts.windows(2).all(|w| w[0] <= w[1]), "{:?}", p.errors());
    assert_eq!(p.errors()[0].message, "unterminated block comment");
    assert_eq!(p.errors()[1].message, "expected `}`");
}

#[test]
fn nesting_limit_is_far_above_real_configs() {
    let ok = format!("{}{}", "menu{".repeat(60), "}".repeat(60));
    assert!(parse(&ok).errors().is_empty());
}
