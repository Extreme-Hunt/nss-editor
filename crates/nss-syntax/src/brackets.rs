//! Bracket matching on the syntax tree.

use rowan::{Direction, TextRange, TextSize, TokenAtOffset};

use crate::{SyntaxKind, SyntaxNode, SyntaxToken};

/// The opening and closing bracket kinds of a pair, if `kind` is one of `( ) [ ] { }`.
fn pair_of(kind: SyntaxKind) -> Option<(SyntaxKind, SyntaxKind)> {
    use SyntaxKind::*;
    match kind {
        L_PAREN | R_PAREN => Some((L_PAREN, R_PAREN)),
        L_BRACK | R_BRACK => Some((L_BRACK, R_BRACK)),
        L_BRACE | R_BRACE => Some((L_BRACE, R_BRACE)),
        _ => None,
    }
}

/// The bracket pair at a cursor `offset`, as (opening, closing) ranges: the bracket token right
/// before the cursor, else the one right after it, and its partner. Brackets inside strings and
/// comments are part of those tokens, so they never match. `None` when there is no bracket at
/// the cursor or it has no partner.
///
/// The parser keeps a pair as tokens of the same node, so the partner is searched among the
/// bracket's siblings, counting nesting of the same kind.
pub fn matching_bracket(root: &SyntaxNode, offset: TextSize) -> Option<(TextRange, TextRange)> {
    if offset > root.text_range().end() {
        return None;
    }
    let (before, after) = match root.token_at_offset(offset) {
        TokenAtOffset::None => return None,
        TokenAtOffset::Single(t) => (Some(t), None),
        TokenAtOffset::Between(l, r) => (Some(l), Some(r)),
    };
    let is_bracket = |t: &SyntaxToken| pair_of(t.kind()).is_some();
    // A single token covers the offset: it is a bracket next to the cursor only when it starts
    // or ends there.
    let touches =
        |t: &SyntaxToken| t.text_range().end() == offset || t.text_range().start() == offset;
    let token = [before, after]
        .into_iter()
        .flatten()
        .find(|t| is_bracket(t) && touches(t))?;
    let partner = partner_of(&token)?;
    let (a, b) = (token.text_range(), partner.text_range());
    Some(if a.start() < b.start() {
        (a, b)
    } else {
        (b, a)
    })
}

fn partner_of(token: &SyntaxToken) -> Option<SyntaxToken> {
    let (open, close) = pair_of(token.kind())?;
    let (direction, same, other) = if token.kind() == open {
        (Direction::Next, open, close)
    } else {
        (Direction::Prev, close, open)
    };
    let mut depth = 0usize;
    for sibling in token
        .siblings_with_tokens(direction)
        .skip(1)
        .filter_map(|e| e.into_token())
    {
        if sibling.kind() == same {
            depth += 1;
        } else if sibling.kind() == other {
            if depth == 0 {
                return Some(sibling);
            }
            depth -= 1;
        }
    }
    None
}
