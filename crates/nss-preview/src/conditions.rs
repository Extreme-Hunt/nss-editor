//! What an entry's own properties say about when it shows, read from the text alone.

use crate::pipeline::{Prop, Vis, parse_vis, prop_of};
use nss_eval::Value;
use nss_model::form::{FieldState, Literal, Widget, field_state, fields_for, value_state};
use nss_model::{Entry, LiteralValue, literal_value};

/// The properties of `entry` that decide at each right-click whether it shows. Its `type` is not
/// one: what that leaves out is known.
pub(crate) fn conditions(entry: &Entry) -> Vec<&'static str> {
    let written = |name: &str| matches!(prop_of(entry, name), Prop::Val(_));
    let decides = |name: &&str| match *name {
        "mode" => has_narrow_mode(entry),
        "vis" => written("vis") && fixed_vis(entry).is_none(),
        name => written(name),
    };
    let names = ["where", "find", "mode", "vis"];
    names.into_iter().filter(decides).collect()
}

/// Whether a plain `vis` hides the entry at every right-click.
pub(crate) fn always_hidden(entry: &Entry) -> bool {
    fixed_vis(entry).is_some_and(|v| matches!(parse_vis(&v, ""), Vis::Hide(_)))
}

/// The value of `name` when it is one of the words the form offers for it, in lowercase.
fn choice(entry: &Entry, name: &str) -> Option<String> {
    let spec = fields_for("item").into_iter().find(|f| f.name == name)?;
    match field_state(entry, spec) {
        FieldState::Literal(Literal::Choice(word, _)) => Some(word.to_lowercase()),
        _ => None,
    }
}

/// Whether the entry's `mode` leaves out one selected thing, or may: nearly every submenu says
/// "one or several", and that is no condition to a reader.
fn has_narrow_mode(entry: &Entry) -> bool {
    let Prop::Val(value) = prop_of(entry, "mode") else {
        return false;
    };
    let word = choice(entry, "mode").or_else(|| match literal_value(&value)? {
        LiteralValue::Str(s) => Some(s.to_lowercase()),
        _ => None,
    });
    let narrow = |m: &str| matches!(m.trim(), "none" | "multi_unique" | "multi_single");
    word.is_none_or(|w| w.split('|').all(narrow))
}

/// The value of `vis` when it is a plain one; `None` when it is computed, or not set.
fn fixed_vis(entry: &Entry) -> Option<Value> {
    let Prop::Val(value) = prop_of(entry, "vis") else {
        return None;
    };
    if let Some(word) = choice(entry, "vis") {
        return Some(Value::Str(word));
    }
    if let FieldState::Literal(Literal::Bool(on, _)) =
        value_state(Some(&value), &Widget::Bool, false)
    {
        return Some(Value::Bool(on));
    }
    Some(match literal_value(&value)? {
        LiteralValue::Str(s) => Value::Str(s),
        LiteralValue::Number(n) => Value::Number(n),
        // Neither hides anything.
        LiteralValue::Color(_) | LiteralValue::Glyph(_) => Value::Null,
    })
}
