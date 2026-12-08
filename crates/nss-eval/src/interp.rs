//! Evaluation of interpolated `'…'` and backtick string literals.

use crate::eval::{EvalError, Evaluator, MAX_STRING_BYTES, cost};
use crate::value::Value;
use nss_model::string_value;
use nss_syntax::lexer::{InterpSegment, interp_segments};
use nss_syntax::{parse_expression, parse_statements};

/// Evaluates the text of an `SQ_STRING`/`BT_STRING` token (quotes included).
///
/// `Text` loses its `/* */` comments and has `%NAME%` expanded through
/// `ctx.member(["sys", "var", name])` (left as written when that gives Null or is undetermined),
/// `At` is `@`, and `Expr`/`Block`/`Str` segments are evaluated and joined with `to_text`.
pub(crate) fn interpolate(ev: &mut Evaluator, token_text: &str) -> Result<Value, EvalError> {
    let mut out = String::new();
    for segment in interp_segments(token_text) {
        match segment {
            InterpSegment::Text(r) => {
                let text = token_text.get(r).unwrap_or_default();
                expand_env(ev, &strip_comments(text), &mut out)?;
            }
            InterpSegment::At => out.push('@'),
            InterpSegment::Expr(r) => {
                let (root, errors) = parse_expression(token_text.get(r).unwrap_or_default());
                if !errors.is_empty() {
                    return Err(EvalError::Undetermined("syntax".into()));
                }
                if let Some(node) = root.first_child() {
                    out.push_str(&ev.value(&node)?.to_text());
                }
            }
            InterpSegment::Block(r) => {
                let (root, errors) = parse_statements(token_text.get(r).unwrap_or_default());
                if !errors.is_empty() {
                    return Err(EvalError::Undetermined("syntax".into()));
                }
                if let Some(node) = root.first_child() {
                    out.push_str(&ev.value(&node)?.to_text());
                }
            }
            InterpSegment::Str(r) => {
                // Decoded like a `"…"` literal, escapes included.
                let inner = token_text.get(r).unwrap_or_default();
                out.push_str(&string_value(&format!("\"{inner}\"")).unwrap_or_default());
            }
        }
        if out.len() > MAX_STRING_BYTES {
            return Err(EvalError::Limit);
        }
    }
    let v = Value::Str(out);
    ev.charge(cost(&v))?;
    Ok(v)
}

fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("/*") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        rest = after.find("*/").map_or("", |i| &after[i + 2..]);
    }
    out.push_str(rest);
    out
}

fn is_env_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '(' | ')' | '.' | '-')
}

/// Copies `text` to `out`, replacing each `%NAME%` the context can answer.
fn expand_env(ev: &mut Evaluator, text: &str, out: &mut String) -> Result<(), EvalError> {
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let name_len = after.find(|c| !is_env_char(c)).unwrap_or(after.len());
        if name_len == 0 || !after[name_len..].starts_with('%') {
            out.push('%');
            rest = after;
            continue;
        }
        let name = &after[..name_len];
        let ctx = ev.context();
        let path = ["sys".to_string(), "var".to_string(), name.to_lowercase()];
        match ctx.member(ev, &path) {
            Ok(Value::Null) | Err(EvalError::Undetermined(_)) => {
                out.push('%');
                out.push_str(name);
                out.push('%');
            }
            Ok(v) => out.push_str(&v.to_text()),
            Err(e) => return Err(e),
        }
        rest = &after[name_len + 1..];
    }
    out.push_str(rest);
    Ok(())
}
