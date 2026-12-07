//! Expression parsing (stub: a single primary until the Pratt parser lands).

use super::Parser;
use crate::SyntaxKind::*;

/// Parses one expression. Consumes nothing (after recording an error) if none starts here.
pub(crate) fn expr(p: &mut Parser) {
    match p.current() {
        Some(SQ_STRING | BT_STRING | DQ_STRING | NUMBER | COLOR | GLYPH) => {
            p.start_node(LITERAL);
            p.bump();
            p.finish_node();
        }
        Some(IDENT) => {
            p.start_node(NAME_REF);
            p.bump();
            while p.at_joined_ident(&[DOT]) {
                p.bump();
                p.bump();
            }
            p.finish_node();
        }
        _ => p.error("expected a value"),
    }
}
