//! Expression parsing: a Pratt parser over the token stream.
//!
//! Assignment (`=`, `+=`, `-=`) is only recognised where `allow_assign` is set
//! (block statements, parentheses, interpolation and argument lists); in a
//! property value a following `=` ends the expression so that the next
//! property can start.

use super::Parser;
use crate::SyntaxKind::{self, *};

const ASSIGN_BP: u8 = 1;
const TERNARY_BP: u8 = 2;

/// Parses one expression without assignment (property values, array elements).
pub(crate) fn expr(p: &mut Parser) {
    expr_bp(p, 0, false);
}

/// Parses one expression where assignment is allowed.
pub(crate) fn expr_allow_assign(p: &mut Parser) {
    expr_bp(p, 0, true);
}

/// `{` statement* `}`, assuming the current token is `{`.
pub(crate) fn block_expr(p: &mut Parser) {
    p.start_node(BLOCK_EXPR);
    p.bump();
    loop {
        match p.current() {
            Some(R_BRACE) => {
                p.bump();
                break;
            }
            None => {
                p.error("expected `}`");
                break;
            }
            _ => statement_or_error(p),
        }
    }
    p.finish_node();
}

/// The statements of an `@{…}` block without its braces, as one `BLOCK_EXPR`. A stray `}`
/// is an error rather than a closer.
pub(crate) fn bare_block(p: &mut Parser) {
    p.start_node(BLOCK_EXPR);
    while p.current().is_some() {
        statement_or_error(p);
    }
    p.finish_node();
}

/// One item of a block body: a separator, a statement, or an error token.
fn statement_or_error(p: &mut Parser) {
    match p.current() {
        Some(COMMA) => p.bump(),
        Some(_) if at_expr_start(p) => statement(p),
        _ => p.error_bump("expected an expression"),
    }
}

/// A whole standalone expression (the text of an `@(…)` interpolation or a string-embedded
/// expression), with assignment allowed. Anything left over is wrapped in an `ERROR` node.
pub(crate) fn standalone(p: &mut Parser) {
    if at_expr_start(p) {
        expr_allow_assign(p);
    } else {
        p.error("expected an expression");
    }
    if p.current().is_some() {
        p.error("unexpected tokens after the expression");
        p.start_node(ERROR);
        while p.current().is_some() {
            p.bump();
        }
        p.finish_node();
    }
}

/// A block statement: an expression, where a call may be followed by a block
/// and an `else` clause (`if(c){…} else {…}`).
fn statement(p: &mut Parser) {
    if !p.enter() {
        p.skip_deep(false);
        return;
    }
    let before = p.position();
    let top = expr_bp(p, 0, true);
    if top == Some(CALL_EXPR) && p.at(L_BRACE) {
        block_expr(p);
        if p.at_ident("else") {
            p.start_node(ELSE_CLAUSE);
            p.bump();
            if p.at(L_BRACE) {
                block_expr(p);
            } else if at_expr_start(p) {
                statement(p);
            } else {
                p.error("expected `{` after `else`");
            }
            p.finish_node();
        }
    }
    debug_assert!(p.position() > before, "statement made no progress");
    p.leave();
}

/// Binding power of the binary operator at the current token, if any.
fn binary_bp(p: &Parser) -> Option<u8> {
    Some(match p.current()? {
        PIPE2 => 3,
        AMP2 => 4,
        PIPE => 5,
        CARET => 6,
        AMP => 7,
        EQ2 => 8,
        NEQ => 9,
        LT | LE | GT | GE => 10,
        SHL | SHR => 11,
        PLUS => 12,
        MINUS => 13,
        STAR => 14,
        SLASH => 15,
        PERCENT => 16,
        IDENT if p.at_ident("or") => 3,
        IDENT if p.at_ident("and") => 4,
        _ => return None,
    })
}

/// Pratt loop. Returns the kind of the outermost node produced, or `None` if
/// nothing was parsed (an error has been recorded in that case).
fn expr_bp(p: &mut Parser, min_bp: u8, allow_assign: bool) -> Option<SyntaxKind> {
    if !p.enter() {
        return p.skip_deep(false);
    }
    let r = expr_loop(p, min_bp, allow_assign);
    p.leave();
    r
}

/// True when the current token continues the expression at `min_bp` with some operator.
fn at_operator(p: &Parser, min_bp: u8, allow_assign: bool) -> bool {
    binary_bp(p).is_some_and(|bp| bp >= min_bp)
        || (p.at(QUESTION) && TERNARY_BP >= min_bp)
        || (allow_assign
            && matches!(p.current(), Some(EQ | PLUS_EQ | MINUS_EQ))
            && ASSIGN_BP >= min_bp)
}

fn expr_loop(p: &mut Parser, min_bp: u8, allow_assign: bool) -> Option<SyntaxKind> {
    let cp = p.checkpoint();
    let mut top = unary(p)?;
    // Each link wraps the left operand one level deeper; see `MAX_TREE_DEPTH`.
    let mut links = 0usize;
    while at_operator(p, min_bp, allow_assign) {
        if !p.can_wrap() {
            p.chain_too_deep(cp);
            top = ERROR;
            break;
        }
        if let Some(bp) = binary_bp(p) {
            p.wrap_chain(cp, BIN_EXPR, |p| {
                p.bump();
                expr_bp(p, bp + 1, allow_assign);
            });
            top = BIN_EXPR;
        } else if p.at(QUESTION) {
            p.wrap_chain(cp, TERNARY_EXPR, |p| {
                p.bump();
                expr_bp(p, TERNARY_BP, allow_assign);
                if p.at(COLON) {
                    p.bump();
                } else {
                    p.error("expected `:` in conditional expression");
                }
                expr_bp(p, TERNARY_BP, allow_assign);
            });
            top = TERNARY_EXPR;
        } else {
            p.wrap_chain(cp, ASSIGN_EXPR, |p| {
                p.bump();
                expr_bp(p, ASSIGN_BP, allow_assign);
            });
            top = ASSIGN_EXPR;
        }
        links += 1;
    }
    p.unwrap_chain(links);
    Some(top)
}

/// Prefix operators, then a postfix expression. Prefix chains recurse, so they are
/// depth-limited.
fn unary(p: &mut Parser) -> Option<SyntaxKind> {
    if matches!(p.current(), Some(BANG | TILDE | MINUS | PLUS)) || p.at_ident("not") {
        if !p.enter() {
            return p.skip_deep(false);
        }
        p.start_node(PREFIX_EXPR);
        p.bump();
        unary(p);
        p.finish_node();
        p.leave();
        return Some(PREFIX_EXPR);
    }
    postfix(p)
}

fn postfix(p: &mut Parser) -> Option<SyntaxKind> {
    let cp = p.checkpoint();
    let mut top = primary(p)?;
    // Each link wraps the left operand one level deeper; see `MAX_TREE_DEPTH`.
    let mut links = 0usize;
    loop {
        let kind = if p.at(L_PAREN) && p.adjacent() {
            CALL_EXPR
        } else if p.at(L_BRACK) && p.adjacent() {
            INDEX_EXPR
        } else if p.at_joined_ident(&[DOT]) {
            MEMBER_EXPR
        } else {
            break;
        };
        if !p.can_wrap() {
            p.chain_too_deep(cp);
            top = ERROR;
            break;
        }
        p.wrap_chain(cp, kind, |p| match kind {
            CALL_EXPR => arg_list(p),
            INDEX_EXPR => {
                p.bump();
                expr_allow_assign(p);
                expect(p, R_BRACK, "expected `]`");
            }
            _ => {
                p.bump();
                p.bump();
            }
        });
        top = kind;
        links += 1;
    }
    p.unwrap_chain(links);
    Some(top)
}

/// `(` (expr | `,`)* `)`, assuming the current token is `(`.
fn arg_list(p: &mut Parser) {
    p.start_node(ARG_LIST);
    p.bump();
    loop {
        match p.current() {
            Some(R_PAREN) => {
                p.bump();
                break;
            }
            Some(COMMA) => p.bump(),
            Some(_) if at_expr_start(p) => expr_allow_assign(p),
            Some(R_BRACE | R_BRACK) | None => {
                p.error("expected `)`");
                break;
            }
            Some(_) => p.error_bump("expected an argument"),
        }
    }
    p.finish_node();
}

fn expect(p: &mut Parser, kind: SyntaxKind, msg: &str) {
    if p.at(kind) {
        p.bump();
    } else {
        p.error(msg);
    }
}

/// Kind of the raw token after the current significant one.
fn raw_next(p: &Parser) -> Option<SyntaxKind> {
    p.kinds.get(p.sig_index() + 1).copied()
}

/// True when the current token is `.` directly followed by a number (`.5`).
fn at_leading_dot_number(p: &Parser) -> bool {
    p.at(DOT) && raw_next(p) == Some(NUMBER)
}

/// True when the current token is `$`/`@` directly followed by an identifier.
fn at_sigil_name(p: &Parser) -> bool {
    matches!(p.current(), Some(DOLLAR | AT)) && raw_next(p) == Some(IDENT)
}

fn at_expr_start(p: &Parser) -> bool {
    match p.current() {
        Some(
            SQ_STRING | BT_STRING | DQ_STRING | NUMBER | COLOR | GLYPH | IDENT | L_PAREN | L_BRACK
            | L_BRACE | BANG | TILDE | MINUS | PLUS,
        ) => true,
        Some(DOT) => at_leading_dot_number(p),
        Some(AT) => at_sigil_name(p) || raw_next(p) == Some(L_PAREN),
        Some(DOLLAR) => at_sigil_name(p),
        _ => false,
    }
}

fn primary(p: &mut Parser) -> Option<SyntaxKind> {
    let kind = match p.current() {
        Some(SQ_STRING | BT_STRING | DQ_STRING | NUMBER | COLOR | GLYPH) => {
            p.start_node(LITERAL);
            p.bump();
            p.finish_node();
            LITERAL
        }
        Some(DOT) if at_leading_dot_number(p) => {
            p.start_node(LITERAL);
            p.bump();
            p.bump();
            p.finish_node();
            LITERAL
        }
        Some(IDENT | DOLLAR | AT) if at_sigil_name(p) || p.at(IDENT) => {
            p.start_node(NAME_REF);
            if !p.at(IDENT) {
                p.bump();
            }
            p.bump();
            while p.at_joined_ident(&[DOT]) {
                p.bump();
                p.bump();
            }
            p.finish_node();
            NAME_REF
        }
        Some(AT) if raw_next(p) == Some(L_PAREN) => {
            p.start_node(INTERP_EXPR);
            p.bump();
            p.bump();
            expr_allow_assign(p);
            expect(p, R_PAREN, "expected `)`");
            p.finish_node();
            INTERP_EXPR
        }
        Some(L_PAREN) => {
            p.start_node(PAREN_EXPR);
            p.bump();
            expr_allow_assign(p);
            expect(p, R_PAREN, "expected `)`");
            p.finish_node();
            PAREN_EXPR
        }
        Some(L_BRACK) => {
            array(p);
            ARRAY_EXPR
        }
        Some(L_BRACE) => {
            block_expr(p);
            BLOCK_EXPR
        }
        _ => {
            p.error("expected a value");
            return None;
        }
    };
    Some(kind)
}

fn array(p: &mut Parser) {
    p.start_node(ARRAY_EXPR);
    p.bump();
    loop {
        match p.current() {
            Some(R_BRACK) => {
                p.bump();
                break;
            }
            Some(COMMA) => p.bump(),
            Some(_) if at_expr_start(p) => expr(p),
            Some(R_PAREN | R_BRACE) | None => {
                p.error("expected `]`");
                break;
            }
            Some(_) => p.error_bump("expected an array element"),
        }
    }
    p.finish_node();
}
