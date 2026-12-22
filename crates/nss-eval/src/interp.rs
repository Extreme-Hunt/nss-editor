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
                out.push_str(&expand_vars(ev, &strip_comments(text))?);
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

/// `text` with each `%NAME%` replaced by what `lookup` gives for it; an unknown name and a lone
/// `%` stay as written. A name is letters, digits and `_().-` (Shell's own rule), so `5% of 10%`
/// holds none.
pub fn expand_env(text: &str, mut lookup: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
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
        let end = start + name_len + 2;
        match lookup(&after[..name_len]) {
            Some(v) => out.push_str(&v),
            None => out.push_str(&rest[start..end]),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// [`expand_env`] through the context's `sys.var.NAME`. Stops growing at the evaluation caps.
fn expand_vars(ev: &mut Evaluator, text: &str) -> Result<String, EvalError> {
    let ctx = ev.context();
    let mut failed = None;
    let out = expand_env(text, |name| {
        if failed.is_some() {
            return None;
        }
        let path = ["sys".to_string(), "var".to_string(), name.to_lowercase()];
        match ctx.member(ev, &path) {
            Ok(Value::Null) | Err(EvalError::Undetermined(_)) => None,
            Ok(v) => match ev.charge(cost(&v)) {
                Ok(()) => Some(v.to_text()),
                Err(e) => {
                    failed = Some(e);
                    None
                }
            },
            Err(e) => {
                failed = Some(e);
                None
            }
        }
    });
    failed.map_or(Ok(out), Err)
}
