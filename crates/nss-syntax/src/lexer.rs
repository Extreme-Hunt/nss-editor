//! A lossless lexer: every input byte belongs to exactly one token.

use crate::SyntaxKind::{self, *};
use rowan::TextSize;

/// A token kind and its length in bytes.
#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub struct Token {
    pub kind: SyntaxKind,
    pub len: TextSize,
}

/// Splits `text` into tokens whose lengths sum to `text.len()`.
pub fn lex(text: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut pos = 0;
    while pos < text.len() {
        let (kind, len) = next_token(&text[pos..]);
        debug_assert!(len > 0);
        tokens.push(Token {
            kind,
            len: TextSize::try_from(len).expect("token longer than u32::MAX bytes"),
        });
        pos += len;
    }
    tokens
}

/// Maximum string/interpolation nesting; deeper input is treated as unterminated (runs to
/// EOF), which bounds the lexer's recursion.
const MAX_NESTING: usize = 128;

fn is_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n' | '\u{FEFF}')
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

/// Length in bytes of the leading run of chars satisfying `pred`.
fn run(s: &str, pred: impl Fn(char) -> bool) -> usize {
    s.find(|c| !pred(c)).unwrap_or(s.len())
}

/// Lexes one token from the start of non-empty `s`, returning its kind and byte length.
fn next_token(s: &str) -> (SyntaxKind, usize) {
    let mut chars = s.chars();
    let c = chars.next().expect("next_token on empty input");
    let rest = chars.as_str();
    let next = rest.chars().next();
    let c_len = c.len_utf8();

    match c {
        c if is_ws(c) => (WHITESPACE, run(s, is_ws)),
        '/' if next == Some('/') => (LINE_COMMENT, s.find('\n').unwrap_or(s.len())),
        '/' if next == Some('*') => {
            let len = s[2..].find("*/").map_or(s.len(), |i| i + 4);
            (BLOCK_COMMENT, len)
        }
        '\'' => (SQ_STRING, quoted(s, '\'', 0)),
        '`' => (BT_STRING, quoted(s, '`', 0)),
        '"' => (DQ_STRING, dq_string(s)),
        '0' if matches!(next, Some('x' | 'X')) => {
            let hex = run(&rest[1..], |c| c.is_ascii_hexdigit());
            if hex > 0 {
                (NUMBER, 2 + hex)
            } else {
                (NUMBER, 1)
            }
        }
        '0'..='9' => {
            let int = run(s, |c| c.is_ascii_digit());
            let frac = match s[int..].strip_prefix('.') {
                Some(after) => run(after, |c| c.is_ascii_digit()),
                None => 0,
            };
            (NUMBER, if frac > 0 { int + 1 + frac } else { int })
        }
        '#' => match run(rest, |c| c.is_ascii_hexdigit()) {
            0 => (ERROR_TOKEN, c_len),
            n => (COLOR, 1 + n),
        },
        '\\' if matches!(next, Some('u' | 'U' | 'x')) => {
            match run(&rest[1..], |c| c.is_ascii_hexdigit()) {
                0 => (ERROR_TOKEN, c_len),
                n => (GLYPH, 2 + n),
            }
        }
        c if is_ident_start(c) => (IDENT, run(s, |c| c.is_ascii_alphanumeric() || c == '_')),
        _ => punct(c, next, c_len),
    }
}

/// Length of a `'...'` / backtick string (no escapes) starting at `s`; runs to EOF if
/// unterminated. Like Shell's lexer, each `@` starts an interpolation that is scanned as a
/// unit, so it may contain the quote character (`'@if(a,'b')'`).
fn quoted(s: &str, quote: char, depth: usize) -> usize {
    if depth >= MAX_NESTING {
        return s.len();
    }
    let mut i = 1;
    while let Some(c) = s[i..].chars().next() {
        if c == quote {
            return i + 1;
        }
        i += match c {
            '@' => interpolation_len(&s[i..], depth + 1),
            _ => c.len_utf8(),
        };
    }
    s.len()
}

/// Length of the interpolation at the start of `s` (which begins with `@`), following Shell's
/// dispatch: `@@` is a literal `@`; `@"..."` is a string; `@(...)` and `@{...}` are balanced
/// groups; `@name` may continue with `[...]`, `(...)` and `.name` pieces. A group that never
/// closes consumes the rest of `s`, like an unterminated quote. Linear: every scan either
/// consumes what it looked at or reaches the end.
fn interpolation_len(s: &str, depth: usize) -> usize {
    let after = &s[1..];
    let Some(c) = after.chars().next() else {
        return 1;
    };
    match c {
        '@' => 2,
        '"' => 1 + dq_string(after),
        '(' | '{' => 1 + group_len(after, depth),
        c if is_ident_start(c) => {
            let word = |s: &str| run(s, |c| c.is_ascii_alphanumeric() || c == '_');
            let mut len = word(after);
            loop {
                let rest = &after[len..];
                if rest.starts_with(['(', '[']) {
                    len += group_len(rest, depth);
                } else if let Some(name) = rest
                    .strip_prefix('.')
                    .filter(|n| n.starts_with(is_ident_start))
                {
                    len += 1 + word(name);
                } else {
                    break;
                }
            }
            1 + len
        }
        _ => 1,
    }
}

/// Length of the balanced group starting at the opening bracket of `s`, skipping nested
/// strings; the whole of `s` if it never closes.
fn group_len(s: &str, nesting: usize) -> usize {
    if nesting >= MAX_NESTING {
        return s.len();
    }
    let open = s.chars().next().expect("group_len on empty input");
    let close = match open {
        '(' => ')',
        '[' => ']',
        _ => '}',
    };
    let mut depth = 0usize;
    let mut i = 0;
    while let Some(c) = s[i..].chars().next() {
        let mut step = c.len_utf8();
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                return i + step;
            }
        } else if matches!(c, '"' | '\'' | '`') {
            // A string glued to the end of an operand (`a'`, `)'`) cannot be a valid nested
            // string: the group is malformed, so it runs to EOF like an unterminated quote.
            let glued = s[..i]
                .chars()
                .next_back()
                .is_some_and(|p| p.is_ascii_alphanumeric() || matches!(p, '_' | ')' | ']' | '}'));
            if glued {
                return s.len();
            }
            step = if c == '"' {
                dq_string(&s[i..])
            } else {
                quoted(&s[i..], c, nesting + 1)
            };
        }
        i += step;
    }
    s.len()
}

/// Length of a double-quoted string: backslash escapes the next char, and an
/// unterminated string ends before a newline or EOF.
fn dq_string(s: &str) -> usize {
    let mut chars = s.char_indices().skip(1);
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return i + 1,
            '\n' => return i,
            '\\' => {
                // The escaped char is consumed, unless it is a newline (which still ends the string).
                if let Some((j, '\n')) = chars.next() {
                    return j;
                }
            }
            _ => {}
        }
    }
    s.len()
}

fn punct(c: char, next: Option<char>, c_len: usize) -> (SyntaxKind, usize) {
    let two = |kind| (kind, 2);
    let one = |kind| (kind, 1);
    match (c, next) {
        ('=', Some('=')) => two(EQ2),
        ('!', Some('=')) => two(NEQ),
        ('<', Some('=')) => two(LE),
        ('<', Some('<')) => two(SHL),
        ('>', Some('=')) => two(GE),
        ('>', Some('>')) => two(SHR),
        ('&', Some('&')) => two(AMP2),
        ('|', Some('|')) => two(PIPE2),
        ('+', Some('=')) => two(PLUS_EQ),
        ('-', Some('=')) => two(MINUS_EQ),
        ('(', _) => one(L_PAREN),
        (')', _) => one(R_PAREN),
        ('{', _) => one(L_BRACE),
        ('}', _) => one(R_BRACE),
        ('[', _) => one(L_BRACK),
        (']', _) => one(R_BRACK),
        (',', _) => one(COMMA),
        ('.', _) => one(DOT),
        ('=', _) => one(EQ),
        (':', _) => one(COLON),
        ('?', _) => one(QUESTION),
        ('$', _) => one(DOLLAR),
        ('@', _) => one(AT),
        ('<', _) => one(LT),
        ('>', _) => one(GT),
        ('&', _) => one(AMP),
        ('|', _) => one(PIPE),
        ('^', _) => one(CARET),
        ('!', _) => one(BANG),
        ('~', _) => one(TILDE),
        ('+', _) => one(PLUS),
        ('-', _) => one(MINUS),
        ('*', _) => one(STAR),
        ('/', _) => one(SLASH),
        ('%', _) => one(PERCENT),
        _ => (ERROR_TOKEN, c_len),
    }
}
