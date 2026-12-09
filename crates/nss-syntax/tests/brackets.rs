//! `matching_bracket`: the bracket pair at a cursor offset, from the CST.

use nss_syntax::{matching_bracket, parse};
use rowan::{TextRange, TextSize};

/// The (opening, closing) pair for the cursor at byte `at` of `src`, as text slices' ranges.
fn pair_at(src: &str, at: usize) -> Option<(TextRange, TextRange)> {
    let root = parse(src).syntax();
    matching_bracket(&root, TextSize::new(u32::try_from(at).unwrap()))
}

fn r(start: u32, end: u32) -> TextRange {
    TextRange::new(start.into(), end.into())
}

const SRC: &str = "menu(title='m'){ item(title='a') }";

#[test]
fn cursor_after_opening_paren() {
    assert_eq!(pair_at(SRC, 5), Some((r(4, 5), r(14, 15))));
}

#[test]
fn cursor_before_closing_paren() {
    assert_eq!(pair_at(SRC, 14), Some((r(4, 5), r(14, 15))));
}

#[test]
fn cursor_after_closing_brace() {
    assert_eq!(pair_at(SRC, SRC.len()), Some((r(15, 16), r(33, 34))));
}

#[test]
fn cursor_between_brackets_prefers_the_one_before() {
    // At 15: ")" ends here and "{" starts here; the one before the cursor wins.
    assert_eq!(pair_at(SRC, 15), Some((r(4, 5), r(14, 15))));
}

#[test]
fn nested_brackets_match_their_own_level() {
    let src = "item(cmd=if(a, (b)))";
    // "(" of `if(` at 11 closes at 18; the inner "(b)" is 15..18.
    assert_eq!(pair_at(src, 12), Some((r(11, 12), r(18, 19))));
    assert_eq!(pair_at(src, 16), Some((r(15, 16), r(17, 18))));
    assert_eq!(pair_at(src, src.len()), Some((r(4, 5), r(19, 20))));
}

#[test]
fn square_brackets_match() {
    let src = "$x = [1, 2]";
    assert_eq!(pair_at(src, 6), Some((r(5, 6), r(10, 11))));
}

#[test]
fn no_bracket_at_cursor() {
    assert_eq!(pair_at(SRC, 8), None);
}

#[test]
fn brackets_in_strings_and_comments_do_not_count() {
    let src = "item(title='(x)') // (y)\n";
    // Inside the string, next to its "(": not a bracket token.
    assert_eq!(pair_at(src, 12), None);
    // Inside the comment.
    assert_eq!(pair_at(src, 22), None);
    // The real parens still match.
    assert_eq!(pair_at(src, 5), Some((r(4, 5), r(16, 17))));
}

#[test]
fn unmatched_bracket_has_no_pair() {
    assert_eq!(pair_at("item(title='a'", 5), None);
}
