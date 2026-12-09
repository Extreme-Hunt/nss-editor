//! Catalog of inspector-form fields per entry kind. Pure data: which
//! properties a form shows, in which section, with which widget; plus reading
//! and writing a field's state without coercion.

use crate::aliases::{ALIASES, canonical_prop};
use crate::ast::{AstNode, Entry, HasProps, PropValue, Property, Root};
use crate::diagnostics::is_type_name;
use crate::edit::{
    NewValue, QuoteStyle, TextEdit, preferred_quote, remove_property, set_property,
    string_literal_styled,
};
use crate::literal::{LiteralValue, literal_value, string_value};
use crate::schema::prop_spec;
use nss_syntax::{SyntaxKind, SyntaxNode, is_unterminated};

/// Form sections, displayed in declaration order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Section {
    Basic,
    Placement,
    Conditions,
    Command,
    State,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Widget {
    /// A string literal.
    Text,
    Number {
        min: Option<f64>,
        max: Option<f64>,
        int: bool,
    },
    Bool,
    /// One constant from the list.
    Choice(&'static [&'static str]),
    /// A constant from the list or an integer (`pos`).
    ChoiceOrInt(&'static [&'static str]),
    TypeList,
    /// A string or glyph literal, or a flag. The full picker comes later.
    Image,
    /// Always an expression (`where`, `id`).
    ExprOnly,
    /// A colour token; alpha allowed.
    Color,
    /// `n`, `[x, y]` or `[l, r, t, b]`.
    Sides,
    /// An array of exactly this many colours.
    ColorList(u8),
    /// A gradient stop (`background.gradient.stop`).
    Gradient,
}

#[derive(Debug, PartialEq)]
pub struct FieldSpec {
    /// Canonical property name.
    pub name: &'static str,
    pub label: &'static str,
    pub section: Section,
    pub widget: Widget,
    /// Whether the property may be written as a bare flag (matches the schema).
    pub bare: bool,
}

const fn f(
    name: &'static str,
    label: &'static str,
    section: Section,
    widget: Widget,
    bare: bool,
) -> FieldSpec {
    FieldSpec {
        name,
        label,
        section,
        widget,
        bare,
    }
}

use Section::{Basic, Command, Conditions, Placement, State};
use Widget::{Bool, Choice, ChoiceOrInt, ExprOnly, Image, Text, TypeList};

const COL: Widget = Widget::Number {
    min: Some(0.0),
    max: None,
    int: true,
};
const CHECKED: Widget = Widget::Number {
    min: Some(0.0),
    max: Some(2.0),
    int: true,
};

static CATALOG: &[FieldSpec] = &[
    f("title", "Title", Basic, Text, false),
    f("image", "Image", Basic, Image, true),
    f("image.sel", "Image (selected)", Basic, Image, false),
    f("tip", "Tip", Basic, Text, false),
    f("keys", "Keys", Basic, Text, false),
    f(
        "pos",
        "Position",
        Placement,
        ChoiceOrInt(&["auto", "top", "middle", "bottom"]),
        false,
    ),
    f(
        "sep",
        "Separator",
        Placement,
        Choice(&["none", "before", "after", "both", "top", "bottom"]),
        true,
    ),
    f("menu", "Parent menu", Placement, Text, false),
    f("col", "Column", Placement, COL, true),
    f("expanded", "Expanded", Placement, Bool, true),
    f("type", "Type", Conditions, TypeList, false),
    f(
        "mode",
        "Selection mode",
        Conditions,
        Choice(&["none", "single", "multi_unique", "multi_single", "multiple"]),
        false,
    ),
    f("where", "Where", Conditions, ExprOnly, false),
    f("find", "Find", Conditions, Text, false),
    f("in", "In", Conditions, Text, false),
    f("clsid", "CLSID", Conditions, Text, false),
    f("cmd", "Command", Command, Text, true),
    f("cmd-line", "Command line", Command, Text, false),
    f("cmd-ps", "PowerShell", Command, Text, false),
    f("cmd-pwsh", "PowerShell Core", Command, Text, false),
    f("cmd-shell", "Shell", Command, Text, false),
    f("cmd-explorer", "Explorer", Command, Text, false),
    f("args", "Arguments", Command, Text, true),
    f("dir", "Directory", Command, Text, true),
    f("admin", "Run as admin", Command, Bool, true),
    f(
        "window",
        "Window",
        Command,
        Choice(&[
            "hidden",
            "show",
            "visible",
            "normal",
            "minimized",
            "maximized",
        ]),
        false,
    ),
    f("wait", "Wait", Command, Bool, true),
    f(
        "invoke",
        "Invoke",
        Command,
        Choice(&["single", "multiple"]),
        true,
    ),
    f(
        "verb",
        "Verb",
        Command,
        Choice(&[
            "open",
            "openas",
            "runas",
            "edit",
            "explore",
            "properties",
            "print",
            "find",
            "null",
        ]),
        false,
    ),
    f(
        "vis",
        "Visibility",
        State,
        Choice(&[
            "normal", "enable", "disable", "hidden", "remove", "static", "label",
        ]),
        false,
    ),
    f("checked", "Checked", State, CHECKED, true),
    f("default", "Default", State, Bool, false),
    f("id", "Id", State, ExprOnly, false),
];

/// The fields the form shows for an entry kind (`Entry::kind_name()`),
/// filtered by the schema and ordered by section, then catalog order.
/// Empty for kinds without properties.
pub fn fields_for(kind_name: &str) -> Vec<&'static FieldSpec> {
    let mut fields: Vec<&'static FieldSpec> = CATALOG
        .iter()
        .filter(|field| prop_spec(field.name).is_some_and(|s| s.on.contains(kind_name)))
        .collect();
    fields.sort_by_key(|field| field.section); // stable: keeps catalog order
    fields
}

/// Alias spellings of a canonical property name, in alias-table order.
pub fn aliases_of(canonical: &str) -> Vec<&'static str> {
    ALIASES
        .iter()
        .filter(|(_, c)| *c == canonical)
        .map(|(alias, _)| *alias)
        .collect()
}

/// How a choice constant is written: `label`, `vis.label` or `'label'`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoiceStyle {
    Ident,
    /// `<canonical property name>.<member>`.
    Namespaced,
    Quoted(QuoteStyle),
}

/// How a boolean is written: `true`/`false` or `1`/`0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoolStyle {
    Word,
    Digit,
}

/// A value a form widget can show exactly.
#[derive(Debug, Clone, PartialEq)]
pub enum Literal {
    /// The decoded string.
    Text(String),
    Number(f64),
    Bool(bool, BoolStyle),
    /// The member as written (matched case-insensitively).
    Choice(String, ChoiceStyle),
    /// `(name, excluded)`: the name as written, without its `~`/`-`.
    TypeList(Vec<(String, bool)>),
    Glyph(char),
}

/// What a property holds, as far as a form field is concerned.
#[derive(Debug, Clone, PartialEq)]
pub enum FieldState {
    Unset,
    /// A bare flag: `admin`.
    Bare,
    Literal(Literal),
    /// The value's source text, exactly as written (empty for a broken `name=`).
    Expr(String),
    /// A block value (`args{…}`), read-only.
    Block(String),
}

/// The state of `spec`'s property on `entry`: the last match, as the evaluator reads it.
/// Anything the widget cannot represent exactly is `Expr`.
pub fn field_state(entry: &Entry, spec: &FieldSpec) -> FieldState {
    let Some(p) = entry.prop(spec.name) else {
        return FieldState::Unset;
    };
    match p.value() {
        PropValue::Bare if p.has_assign() => FieldState::Expr(String::new()),
        PropValue::Bare => FieldState::Bare,
        PropValue::Block(n) => FieldState::Block(n.text().to_string()),
        PropValue::Expr(n) => match recognise(&n, spec) {
            Some(lit) => FieldState::Literal(lit),
            None => FieldState::Expr(n.text().to_string()),
        },
    }
}

fn recognise(expr: &SyntaxNode, spec: &FieldSpec) -> Option<Literal> {
    let int = |expr: &SyntaxNode| match literal_value(expr)? {
        LiteralValue::Number(n) if n.is_finite() && n.fract() == 0.0 => Some(Literal::Number(n)),
        _ => None,
    };
    match spec.widget {
        Widget::Text => string_of(expr).map(|(s, _)| Literal::Text(s)),
        Widget::Number {
            min,
            max,
            int: whole,
        } => match literal_value(expr)? {
            LiteralValue::Number(n)
                if n.is_finite()
                    && min.is_none_or(|lo| n >= lo)
                    && max.is_none_or(|hi| n <= hi)
                    && (!whole || n.fract() == 0.0) =>
            {
                Some(Literal::Number(n))
            }
            _ => None,
        },
        Widget::Bool => bool_of(expr),
        Widget::Choice(members) => choice_of(expr, spec.name, members),
        Widget::ChoiceOrInt(members) => choice_of(expr, spec.name, members).or_else(|| int(expr)),
        Widget::TypeList => {
            let (s, _) = string_of(expr)?;
            let tokens = type_tokens(&s)?;
            Some(Literal::TypeList(
                tokens
                    .into_iter()
                    .map(|(name, prefix)| (name, prefix.is_some()))
                    .collect(),
            ))
        }
        Widget::Image => match literal_value(expr)? {
            LiteralValue::Glyph(c) => Some(Literal::Glyph(c)),
            _ => string_of(expr).map(|(s, _)| Literal::Text(s)),
        },
        // The theme widgets read their own literals (Plan 5); here they stay expressions.
        Widget::ExprOnly
        | Widget::Color
        | Widget::Sides
        | Widget::ColorList(_)
        | Widget::Gradient => None,
    }
}

/// A non-interpolated string literal that a rewrite would reproduce: its value and quote style.
fn string_of(expr: &SyntaxNode) -> Option<(String, QuoteStyle)> {
    if expr.kind() != SyntaxKind::LITERAL {
        return None;
    }
    let tok = expr.first_token()?;
    let quote = match tok.kind() {
        SyntaxKind::SQ_STRING => QuoteStyle::Single,
        SyntaxKind::BT_STRING => QuoteStyle::Backtick,
        SyntaxKind::DQ_STRING => QuoteStyle::Double,
        _ => return None,
    };
    let text = tok.text();
    // The evaluator expands `%NAME%` in `'…'` and backtick strings: that interpolates. They also
    // drop `/* … */`, which a rewrite of the value would lose; and a rewrite of an unterminated
    // string would close it.
    if (quote != QuoteStyle::Double && (text.contains('%') || text.contains("/*")))
        || is_unterminated(tok.kind(), text)
    {
        return None;
    }
    Some((string_value(text)?, quote))
}

/// The non-trivia tokens below `expr`.
fn tokens(expr: &SyntaxNode) -> Vec<(SyntaxKind, String)> {
    expr.descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| !t.kind().is_trivia())
        .map(|t| (t.kind(), t.text().to_string()))
        .collect()
}

/// A plain name reference: `label`.
fn ident_of(expr: &SyntaxNode) -> Option<String> {
    if expr.kind() != SyntaxKind::NAME_REF {
        return None;
    }
    match tokens(expr).as_slice() {
        [(SyntaxKind::IDENT, name)] => Some(name.clone()),
        _ => None,
    }
}

fn bool_of(expr: &SyntaxNode) -> Option<Literal> {
    if let Some(word) = ident_of(expr) {
        let is = |words: &[&str]| words.iter().any(|w| w.eq_ignore_ascii_case(&word));
        return if is(&["true", "yes", "ok"]) {
            Some(Literal::Bool(true, BoolStyle::Word))
        } else if is(&["false", "no"]) {
            Some(Literal::Bool(false, BoolStyle::Word))
        } else {
            None
        };
    }
    match literal_value(expr)? {
        LiteralValue::Number(n) if n == 0.0 || n == 1.0 => {
            Some(Literal::Bool(n == 1.0, BoolStyle::Digit))
        }
        _ => None,
    }
}

fn choice_of(expr: &SyntaxNode, canonical: &str, members: &[&str]) -> Option<Literal> {
    let member = |m: &str| members.iter().any(|x| x.eq_ignore_ascii_case(m));
    // A dotted name (`vis.label`) is one NAME_REF.
    if expr.kind() == SyntaxKind::NAME_REF {
        return match tokens(expr).as_slice() {
            [(SyntaxKind::IDENT, name)] if member(name) => {
                Some(Literal::Choice(name.clone(), ChoiceStyle::Ident))
            }
            [
                (SyntaxKind::IDENT, ns),
                (SyntaxKind::DOT, _),
                (SyntaxKind::IDENT, name),
            ] if ns.eq_ignore_ascii_case(canonical) && member(name) => {
                Some(Literal::Choice(name.clone(), ChoiceStyle::Namespaced))
            }
            _ => None,
        };
    }
    let (s, quote) = string_of(expr)?;
    member(&s).then_some(Literal::Choice(s, ChoiceStyle::Quoted(quote)))
}

/// `|`-separated type names, each with an optional `~`/`-` prefix, as `(name, prefix)`.
/// `None` when any token is empty or not a type name.
fn type_tokens(list: &str) -> Option<Vec<(String, Option<char>)>> {
    list.split('|')
        .map(|part| {
            let part = part.trim();
            let prefix = part.chars().next().filter(|c| matches!(c, '~' | '-'));
            let name = &part[prefix.map_or(0, char::len_utf8)..];
            (!name.contains(char::is_whitespace) && is_type_name(name))
                .then(|| (name.to_string(), prefix))
        })
        .collect()
}

/// The edits that make `spec`'s property on `entry` hold `new`. Empty when `new` equals the
/// current state, so looking never edits. `Block` is never written, and `Bare` only when the
/// property may be a flag; an empty type list unsets.
pub fn field_edits(
    root: &Root,
    entry: &Entry,
    spec: &FieldSpec,
    new: &FieldState,
) -> Vec<TextEdit> {
    if *new == field_state(entry, spec) {
        return Vec::new();
    }
    let value = match new {
        FieldState::Unset => None,
        FieldState::Literal(Literal::TypeList(t)) if t.is_empty() => None,
        FieldState::Bare if spec.bare => Some(NewValue::Bare),
        FieldState::Bare | FieldState::Block(_) => return Vec::new(),
        FieldState::Expr(t) => Some(NewValue::Raw(t.clone())),
        FieldState::Literal(lit) => {
            let current = entry.prop(spec.name).and_then(|p| match p.value() {
                PropValue::Expr(n) => string_of(&n),
                _ => None,
            });
            let quote = current.as_ref().map(|(_, q)| *q);
            Some(NewValue::Raw(match lit {
                Literal::TypeList(t) => {
                    // An excluded name keeps the `-` it is written with.
                    let minus: Vec<String> = current
                        .and_then(|(s, _)| type_tokens(&s))
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|(_, prefix)| *prefix == Some('-'))
                        .map(|(name, _)| name.to_ascii_lowercase())
                        .collect();
                    let q = quote.unwrap_or_else(|| preferred_quote(root, spec.name));
                    render_type_list(t, q, |name| minus.contains(&name.to_ascii_lowercase()))
                }
                _ => render_literal(root, spec, lit, quote),
            }))
        }
    };
    fn on<T: HasProps>(n: &T, name: &str, value: Option<NewValue>) -> Vec<TextEdit> {
        match value {
            Some(v) => set_property(n, name, v),
            None => remove_property(n, name),
        }
    }
    match entry {
        Entry::Item(n) => on(n, spec.name, value),
        Entry::Menu(n) => on(n, spec.name, value),
        Entry::Separator(n) => on(n, spec.name, value),
        Entry::Modify(n) => on(n, spec.name, value),
        Entry::Remove(n) => on(n, spec.name, value),
        _ => Vec::new(),
    }
}

/// Source text for a literal. Strings use `current_quote` (the quote of the existing string
/// value), else the file's preferred quote for the property; a quoted choice keeps its own
/// quote. Numbers have no trailing `.0`; excluded type names get `~`.
pub fn render_literal(
    root: &Root,
    spec: &FieldSpec,
    lit: &Literal,
    current_quote: Option<QuoteStyle>,
) -> String {
    let quote = || current_quote.unwrap_or_else(|| preferred_quote(root, spec.name));
    match lit {
        Literal::Text(s) => string_literal_styled(s, quote()),
        // `Display` for f64 writes `3`, not `3.0`.
        Literal::Number(n) => format!("{n}"),
        Literal::Bool(b, BoolStyle::Word) => b.to_string(),
        Literal::Bool(b, BoolStyle::Digit) => u8::from(*b).to_string(),
        Literal::Choice(v, ChoiceStyle::Ident) => v.clone(),
        Literal::Choice(v, ChoiceStyle::Namespaced) => format!("{}.{v}", spec.name),
        Literal::Choice(v, ChoiceStyle::Quoted(q)) => string_literal_styled(v, *q),
        Literal::TypeList(t) => render_type_list(t, quote(), |_| false),
        Literal::Glyph(c) => format!("\\u{:04X}", u32::from(*c)),
    }
}

fn render_type_list(
    tokens: &[(String, bool)],
    quote: QuoteStyle,
    minus: impl Fn(&str) -> bool,
) -> String {
    let joined = tokens
        .iter()
        .map(|(name, excluded)| match (excluded, minus(name)) {
            (false, _) => name.clone(),
            (true, true) => format!("-{name}"),
            (true, false) => format!("~{name}"),
        })
        .collect::<Vec<_>>()
        .join("|");
    string_literal_styled(&joined, quote)
}

/// The choice style most used for `canonical` in the file (aliases count). Ties and none give
/// `Ident`; a quoted style uses `preferred_quote`.
pub fn preferred_choice_style(root: &Root, canonical: &str) -> ChoiceStyle {
    let want = canonical_prop(canonical);
    let Some(spec) = CATALOG.iter().find(|f| f.name == want) else {
        return ChoiceStyle::Ident;
    };
    let (Widget::Choice(members) | Widget::ChoiceOrInt(members)) = spec.widget else {
        return ChoiceStyle::Ident;
    };
    let mut counts = [0usize; 3]; // ident, namespaced, quoted
    for p in root
        .syntax()
        .descendants()
        .filter_map(Property::cast)
        .filter(|p| p.canonical() == want)
    {
        let PropValue::Expr(n) = p.value() else {
            continue;
        };
        match choice_of(&n, spec.name, members) {
            Some(Literal::Choice(_, ChoiceStyle::Ident)) => counts[0] += 1,
            Some(Literal::Choice(_, ChoiceStyle::Namespaced)) => counts[1] += 1,
            Some(Literal::Choice(_, ChoiceStyle::Quoted(_))) => counts[2] += 1,
            _ => {}
        }
    }
    let [ident, ns, quoted] = counts;
    if ns > ident && ns > quoted {
        ChoiceStyle::Namespaced
    } else if quoted > ident && quoted > ns {
        ChoiceStyle::Quoted(preferred_quote(root, spec.name))
    } else {
        ChoiceStyle::Ident
    }
}
