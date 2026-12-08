//! Top-level and menu-body entries.

use super::{Parser, expr, props};
use crate::SyntaxKind::{self, *};

/// The keywords that start an entry, and the node kind each one starts.
pub(crate) const ENTRY_KEYWORDS: [(&str, SyntaxKind); 9] = [
    ("item", ITEM),
    ("menu", MENU),
    ("separator", SEPARATOR),
    ("sep", SEPARATOR),
    ("modify", MODIFY),
    ("set", MODIFY),
    ("update", MODIFY),
    ("change", MODIFY),
    ("remove", REMOVE),
];

/// The entry node kind introduced by the current token, if it is an entry head.
/// At top level, an entry keyword followed by `{`, `=`, `:` or `.` is a section
/// key (`item.radius = 3`), not an entry: Shell entries need `(`.
fn entry_head(p: &Parser, in_body: bool) -> Option<SyntaxKind> {
    if !p.at(IDENT) {
        return None;
    }
    if !in_body && matches!(p.nth(1), Some(L_BRACE | EQ | COLON | DOT)) {
        return None;
    }
    let t = p.current_text();
    ENTRY_KEYWORDS
        .iter()
        .find(|(kw, _)| t.eq_ignore_ascii_case(kw))
        .map(|&(_, kind)| kind)
}

/// True when the current token can begin an entry (including forms parsed later).
fn at_entry_start(p: &Parser, in_body: bool) -> bool {
    entry_head(p, in_body).is_some()
        || matches!(p.current(), Some(DOLLAR | AT))
        || p.at_ident("import")
        || (!in_body && p.at(IDENT) && matches!(p.nth(1), Some(L_BRACE | EQ | COLON | DOT)))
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
        if let Some(kind) = entry_head(p, in_body) {
            entry(p, kind);
        } else if p.at(DOLLAR) && p.nth(1) == Some(IDENT) {
            var_decl(p);
        } else if p.at_ident("import") {
            import(p);
        } else if !in_body && p.at(AT) && at_image_decl(p) {
            image_decl(p);
        } else if !in_body && p.at(IDENT) {
            key_entry(p);
        } else {
            error_run(p, in_body);
        }
        debug_assert!(p.position() > before, "entries made no progress");
    }
}

/// `$name = expr`, assuming the current token is `$` followed by an `IDENT`.
fn var_decl(p: &mut Parser) {
    p.start_node(VAR_DECL);
    p.bump();
    p.bump();
    value_after_eq(p);
    p.finish_node();
}

/// `= expr`, or an error when the `=` is missing.
fn value_after_eq(p: &mut Parser) {
    if p.at(EQ) {
        p.bump();
        expr::expr(p);
    } else {
        p.error("expected `=`");
    }
}

/// True when `@` is followed by a name and then `,` or `=`.
fn at_image_decl(p: &Parser) -> bool {
    matches!(p.nth(1), Some(IDENT | DQ_STRING | SQ_STRING)) && matches!(p.nth(2), Some(COMMA | EQ))
}

/// `@name[, name]* = expr`, assuming `at_image_decl`.
fn image_decl(p: &mut Parser) {
    p.start_node(IMAGE_DECL);
    p.bump();
    p.start_node(IMAGE_NAMES);
    p.bump();
    while p.at(COMMA) {
        p.bump();
        if matches!(p.current(), Some(IDENT | DQ_STRING | SQ_STRING)) {
            p.bump();
        } else {
            p.error("expected an image name");
            break;
        }
    }
    p.finish_node();
    value_after_eq(p);
    p.finish_node();
}

/// `import [lang|loc] expr`, assuming the current token is `import`.
fn import(p: &mut Parser) {
    p.start_node(IMPORT);
    p.bump();
    if (p.at_ident("lang") || p.at_ident("loc")) && !matches!(p.nth(1), None | Some(DOT | L_PAREN))
    {
        p.bump();
    }
    expr::expr(p);
    p.finish_node();
}

/// KEY_PATH: `IDENT ((DOT|MINUS) IDENT)*` with every piece adjacent.
fn key_path(p: &mut Parser) {
    p.start_node(KEY_PATH);
    p.bump();
    while p.at_joined_ident(&[DOT, MINUS]) {
        p.bump();
        p.bump();
    }
    p.finish_node();
}

/// A key path followed by a block (`SECTION`) or by `=`/`:` and a value (`ASSIGN`),
/// assuming the current token is an `IDENT`.
fn key_entry(p: &mut Parser) {
    let cp = p.checkpoint();
    key_path(p);
    match p.current() {
        Some(L_BRACE) => {
            p.start_node_at(cp, SECTION);
            if p.enter() {
                block(p);
                p.leave();
            } else {
                p.skip_deep(true);
            }
        }
        Some(EQ | COLON) => {
            p.start_node_at(cp, ASSIGN);
            p.bump();
            expr::expr(p);
        }
        _ => {
            p.error("expected `{`, `=` or `:` after the name");
            p.start_node_at(cp, ERROR);
        }
    }
    p.finish_node();
}

/// `{` (ASSIGN | SECTION | IMPORT)* `}`, assuming the current token is `{`.
fn block(p: &mut Parser) {
    p.start_node(BLOCK);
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
            Some(IDENT) if p.at_ident("import") => import(p),
            Some(IDENT) => key_entry(p),
            Some(_) => p.error_bump("expected a setting or section"),
        }
        debug_assert!(p.position() > before, "block made no progress");
    }
    p.finish_node();
}

/// Wraps unexpected tokens in one `ERROR` node up to the next entry start, `}` or EOF.
fn error_run(p: &mut Parser, in_body: bool) {
    p.error("expected an entry");
    p.start_node(ERROR);
    p.bump();
    while p.current().is_some_and(|k| k != R_BRACE) && !at_entry_start(p, in_body) {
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
    if !p.enter() {
        p.skip_deep(true);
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
    p.leave();
}
