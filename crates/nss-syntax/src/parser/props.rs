//! Property lists, properties and their values.

use super::{Parser, expr};
use crate::SyntaxKind::*;

/// `(` PROPERTY* `)`, assuming the current token is `(`.
pub(crate) fn prop_list(p: &mut Parser) {
    p.start_node(PROP_LIST);
    p.bump();
    loop {
        let before = p.position();
        match p.current() {
            Some(R_PAREN) => {
                p.bump();
                break;
            }
            None | Some(R_BRACE) => {
                p.error("expected `)`");
                break;
            }
            Some(IDENT) => property(p),
            Some(_) => p.error_bump("expected a property"),
        }
        debug_assert!(p.position() > before, "prop_list made no progress");
    }
    p.finish_node();
}

/// `{` (PROPERTY | `,`)* `}` for command groups, assuming the current token is `{`.
pub(crate) fn item_body(p: &mut Parser) {
    p.start_node(ITEM_BODY);
    braced_props(p);
    p.finish_node();
}

/// A `{ … }` property value (parsed as properties until the full block parser lands).
fn block_value(p: &mut Parser) {
    p.start_node(BLOCK_EXPR);
    braced_props(p);
    p.finish_node();
}

fn braced_props(p: &mut Parser) {
    p.bump();
    loop {
        let before = p.position();
        match p.current() {
            Some(R_BRACE) => {
                p.bump();
                break;
            }
            None => {
                p.error("expected `}`");
                break;
            }
            Some(IDENT) => property(p),
            Some(COMMA) => p.bump(),
            Some(_) => p.error_bump("expected a property"),
        }
        debug_assert!(p.position() > before, "braced_props made no progress");
    }
}

/// PROPERTY: `name [(=|:) value]`, assuming the current token is an `IDENT`.
fn property(p: &mut Parser) {
    p.start_node(PROPERTY);
    prop_name(p);
    if matches!(p.current(), Some(EQ | COLON)) {
        p.bump();
        if p.at(L_BRACE) {
            block_value(p);
        } else {
            expr::expr(p);
        }
    }
    p.finish_node();
}

/// PROP_NAME: `IDENT ((DOT|MINUS) IDENT)*` with every piece adjacent.
fn prop_name(p: &mut Parser) {
    p.start_node(PROP_NAME);
    p.bump();
    while p.at_joined_ident(&[DOT, MINUS]) {
        p.bump();
        p.bump();
    }
    p.finish_node();
}
