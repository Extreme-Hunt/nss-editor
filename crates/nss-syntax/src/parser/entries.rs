//! Top-level and menu-body entries.

use super::{Parser, props};
use crate::SyntaxKind::{self, *};

/// The entry node kind introduced by the current token, if it is an entry head.
fn entry_head(p: &Parser) -> Option<SyntaxKind> {
    if !p.at(IDENT) {
        return None;
    }
    let t = p.current_text();
    let is = |s: &str| t.eq_ignore_ascii_case(s);
    if is("item") {
        Some(ITEM)
    } else if is("menu") {
        Some(MENU)
    } else if is("separator") || is("sep") {
        Some(SEPARATOR)
    } else if ["modify", "set", "update", "change"].iter().any(|k| is(k)) {
        Some(MODIFY)
    } else if is("remove") {
        Some(REMOVE)
    } else {
        None
    }
}

/// True when the current token can begin an entry (including forms parsed later).
fn at_entry_start(p: &Parser) -> bool {
    entry_head(p).is_some() || matches!(p.current(), Some(DOLLAR | AT)) || p.at_ident("import")
}

/// Parses entries until end of input, or until `}` when `in_body`.
pub(crate) fn entries(p: &mut Parser, in_body: bool) {
    loop {
        let before = p.position();
        match p.current() {
            None => break,
            Some(R_BRACE) if in_body => break,
            _ => {}
        }
        if let Some(kind) = entry_head(p) {
            entry(p, kind);
        } else {
            error_run(p);
        }
        debug_assert!(p.position() > before, "entries made no progress");
    }
}

/// Wraps unexpected tokens in one `ERROR` node up to the next entry start, `}` or EOF.
fn error_run(p: &mut Parser) {
    p.error("expected an entry");
    p.start_node(ERROR);
    p.bump();
    while p.current().is_some_and(|k| k != R_BRACE) && !at_entry_start(p) {
        p.bump();
    }
    p.finish_node();
}

fn entry(p: &mut Parser, kind: SyntaxKind) {
    p.start_node(kind);
    p.bump();
    if p.at(L_PAREN) {
        props::prop_list(p);
    }
    match kind {
        MENU => menu_body(p),
        ITEM if p.at(L_BRACE) => props::item_body(p),
        _ => {}
    }
    p.finish_node();
}

fn menu_body(p: &mut Parser) {
    if !p.at(L_BRACE) {
        p.error("expected `{` to open the menu body");
        return;
    }
    p.start_node(MENU_BODY);
    p.bump();
    entries(p, true);
    if p.at(R_BRACE) {
        p.bump();
    } else {
        p.error("expected `}`");
    }
    p.finish_node();
}
