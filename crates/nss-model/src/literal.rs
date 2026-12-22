//! Decoding of literal expressions into plain values.

use nss_syntax::{SyntaxKind, SyntaxNode};

#[derive(Debug, Clone, PartialEq)]
pub enum LiteralValue {
    Str(String),
    Number(f64),
    /// The colour token as written, e.g. `#fff`.
    Color(String),
    Glyph(char),
}

/// The value of a literal expression: a `LITERAL` node, or a `-`/`+` prefix applied to a number.
/// `None` for anything that is not a plain literal (names, calls, interpolated strings, ...).
pub fn literal_value(expr: &SyntaxNode) -> Option<LiteralValue> {
    match expr.kind() {
        SyntaxKind::LITERAL => {
            let tok = expr.first_token()?;
            match tok.kind() {
                SyntaxKind::SQ_STRING | SyntaxKind::BT_STRING | SyntaxKind::DQ_STRING => {
                    string_value(tok.text()).map(LiteralValue::Str)
                }
                // A leading-dot number (`.5`) is a DOT token followed by a NUMBER.
                SyntaxKind::NUMBER | SyntaxKind::DOT => {
                    number(&expr.text().to_string()).map(LiteralValue::Number)
                }
                SyntaxKind::COLOR => Some(LiteralValue::Color(tok.text().to_string())),
                SyntaxKind::GLYPH => glyph(tok.text()).map(LiteralValue::Glyph),
                _ => None,
            }
        }
        SyntaxKind::PREFIX_EXPR => {
            let sign = match expr.first_token()?.kind() {
                SyntaxKind::MINUS => -1.0,
                SyntaxKind::PLUS => 1.0,
                _ => return None,
            };
            let inner = expr.children().next()?;
            match literal_value(&inner)? {
                LiteralValue::Number(n) => Some(LiteralValue::Number(sign * n)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// `[r, g, b, a]` of a colour token: `#RGB #RGBA #RGBAA #RRGGBB #RRGGBBAA` (`#RGBAA` is a
/// 3-digit colour with a two-digit alpha), as Shell reads them. `None` for any other length.
pub fn parse_color(text: &str) -> Option<[u8; 4]> {
    let hex = text.strip_prefix('#')?;
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |i: usize| u8::from_str_radix(&hex[i..=i], 16).ok().map(|d| d * 17);
    let pair = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
    Some(match hex.len() {
        3 => [digit(0)?, digit(1)?, digit(2)?, 255],
        4 => [digit(0)?, digit(1)?, digit(2)?, digit(3)?],
        5 => [digit(0)?, digit(1)?, digit(2)?, pair(3)?],
        6 => [pair(0)?, pair(2)?, pair(4)?, 255],
        8 => [pair(0)?, pair(2)?, pair(4)?, pair(6)?],
        _ => return None,
    })
}

/// A colour token Shell reads, as written.
pub(crate) fn color_of(expr: &SyntaxNode) -> Option<String> {
    match literal_value(expr)? {
        LiteralValue::Color(c) if parse_color(&c).is_some() => Some(c),
        _ => None,
    }
}

/// The source text of a glyph: `\uXXXX` (`\UXXXXXXXX` beyond the BMP).
pub(crate) fn glyph_literal(ch: char) -> String {
    let n = u32::from(ch);
    if n <= 0xFFFF {
        format!("\\u{n:04X}")
    } else {
        format!("\\U{n:08X}")
    }
}

fn number(text: &str) -> Option<f64> {
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(hex, 16).ok().map(|n| n as f64),
        None => text.parse().ok(),
    }
}

/// `\uHHHH`, `\UHHHHHHHH` or `\xHHHH` (any number of hex digits, as the lexer scans them).
fn glyph(text: &str) -> Option<char> {
    let hex = text.get(2..)?;
    char::from_u32(u32::from_str_radix(hex, 16).ok()?)
}

/// The text a string-literal token denotes, or `None` when it interpolates (`@name`, `@(..)`,
/// `@{..}`, `@".."`). `"…"` decodes its escapes; `'…'` and backtick strings drop `/* */`
/// comments and turn `@@` into `@`; `%VAR%` stays as written. An unterminated literal is
/// decoded up to the end of the token.
pub fn string_value(token_text: &str) -> Option<String> {
    let quote = token_text.chars().next()?;
    if !matches!(quote, '"' | '\'' | '`') {
        return None;
    }
    let body = &token_text[1..];
    // An unterminated literal has no closing quote to drop (a lone quote has no body at all).
    let inner = body.strip_suffix(quote).unwrap_or(body);
    if quote == '"' {
        Some(unescape_dq(inner))
    } else {
        decode_interpolated(inner)
    }
}

fn decode_interpolated(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix("/*") {
            rest = after.find("*/").map_or("", |i| &after[i + 2..]);
        } else if c == '@' {
            // Mirrors the lexer's `interpolation_len` dispatch: `@@` is a literal `@`; a quote,
            // bracket or identifier start after `@` begins an interpolation; any other `@`
            // stands alone.
            match rest[1..].chars().next() {
                Some('@') => {
                    out.push('@');
                    rest = &rest[2..];
                }
                Some('"' | '(' | '{') => return None,
                Some(n) if n.is_ascii_alphabetic() || n == '_' => return None,
                _ => {
                    out.push('@');
                    rest = &rest[1..];
                }
            }
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    Some(out)
}

/// Decode the escapes of a `"…"` body: `\" \\ \0 \n \r \t \v \f \b \xHHHH \uHHHH \UHHHHHHHH`,
/// `\q` for `"` and `\a` for `'`. Anything else is kept as written.
fn unescape_dq(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if c != '\\' {
            out.push(c);
            continue;
        }
        let Some(e) = rest.chars().next() else {
            out.push('\\');
            break;
        };
        let simple = match e {
            '"' | 'q' => Some('"'),
            '\\' => Some('\\'),
            'a' => Some('\''),
            '0' => Some('\0'),
            'n' => Some('\n'),
            'r' => Some('\r'),
            't' => Some('\t'),
            'v' => Some('\u{B}'),
            'f' => Some('\u{C}'),
            'b' => Some('\u{8}'),
            _ => None,
        };
        if let Some(ch) = simple {
            out.push(ch);
            rest = &rest[1..];
            continue;
        }
        let max = match e {
            'x' | 'u' => 4,
            'U' => 8,
            _ => 0,
        };
        let after = &rest[e.len_utf8()..];
        let digits = after
            .chars()
            .take(max)
            .take_while(char::is_ascii_hexdigit)
            .count();
        let decoded = (digits > 0)
            .then(|| u32::from_str_radix(&after[..digits], 16).ok())
            .flatten()
            .and_then(char::from_u32);
        match decoded {
            Some(ch) => {
                out.push(ch);
                rest = &after[digits..];
            }
            None => out.push('\\'),
        }
    }
    out
}
