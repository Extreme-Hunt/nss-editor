//! What an entry's own properties say about when it shows, read from the text alone.

use crate::matchers::mode_matches;
use crate::pipeline::{Prop, Vis, parse_vis, prop_of};
use nss_eval::{Scenario, Target, Value};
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
    let narrow = |m: &str| matches!(m.trim(), "none" | "multi_unique" | "multi_single");
    match written_mode(entry) {
        Mode::Absent => false,
        Mode::Word(word) => word.split('|').all(narrow),
        Mode::Computed => true,
    }
}

/// Whether the entry's `mode` leaves out several selected things. Without one it is for one thing
/// at the top level, and follows its menu in a submenu.
pub(crate) fn is_for_one(entry: &Entry, in_submenu: bool) -> bool {
    let several = Scenario {
        target: Target::File,
        paths: vec!["a.x".into(), "b.x".into()],
        ..Scenario::default()
    };
    match written_mode(entry) {
        Mode::Absent => !in_submenu,
        Mode::Word(word) => !mode_matches(Some(&word), &several),
        Mode::Computed => false,
    }
}

/// Whether the entry's `mode` can let it show on `target`, whatever is selected there: on a title
/// bar, say, nothing ever is.
pub(crate) fn mode_allows(entry: &Entry, target: Target) -> bool {
    let Mode::Word(word) = written_mode(entry) else {
        return true;
    };
    let selections: [&[&str]; 4] = [&[], &["a.x"], &["a.x", "b.x"], &["a.x", "b.y"]];
    selections.iter().any(|paths| {
        let scenario = Scenario {
            target,
            paths: paths.iter().map(|p| p.to_string()).collect(),
            ..Scenario::default()
        };
        mode_matches(Some(&word), &scenario)
    })
}

enum Mode {
    Absent,
    /// In lowercase.
    Word(String),
    Computed,
}

fn written_mode(entry: &Entry) -> Mode {
    let Prop::Val(value) = prop_of(entry, "mode") else {
        return Mode::Absent;
    };
    let word = choice(entry, "mode").or_else(|| match literal_value(&value)? {
        LiteralValue::Str(s) => Some(s.to_lowercase()),
        _ => None,
    });
    word.map_or(Mode::Computed, Mode::Word)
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
