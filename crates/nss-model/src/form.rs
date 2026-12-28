//! Catalog of inspector-form fields per entry kind. Pure data: which
//! properties a form shows, in which section, with which widget; plus reading
//! and writing a field's state without coercion.

use crate::aliases::canonical_prop;
use crate::ast::{AstNode, Entry, HasProps, PropValue, Property, Root, tokens};
use crate::diagnostics::is_type_name;
use crate::edit::{
    EditError, NewValue, QuoteStyle, TextEdit, preferred_quote, remove_property, set_property,
    string_literal_styled, whole,
};
use crate::keys::KeyField;
use crate::literal::{
    LiteralValue, color_of, glyph_literal, literal_value, parse_color, string_value,
};
use crate::schema::prop_spec;
use crate::section_edit::{KeySite, key_sites, remove_key, set_key, set_key_value};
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

/// What the form calls the property `name`; the name itself when it has no field.
pub fn label_of(name: &'static str) -> &'static str {
    let spec = CATALOG.iter().find(|spec| spec.name == name);
    spec.map_or(name, |spec| spec.label)
}

static CATALOG: &[FieldSpec] = &[
    f("title", "Title", Basic, Text, false),
    f("image", "Image", Basic, Image, true),
    f("image.sel", "Image (selected)", Basic, Image, false),
    f("tip", "Tip", Basic, Text, false),
    f("keys", "Keys", Basic, Text, false),
    f(
        "pos",
        "Place",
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
    f("type", "Shows on", Conditions, TypeList, false),
    f(
        "mode",
        "Selection mode",
        Conditions,
        Choice(&["none", "single", "multi_unique", "multi_single", "multiple"]),
        false,
    ),
    f("where", "Only when", Conditions, ExprOnly, false),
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
    /// A colour token as written (`#fff`); the editor writes lowercase `#rrggbb[aa]`.
    Color(String),
    /// 1, 2 or 4 numbers: `n`, `[x, y]` or `[l, r, t, b]`.
    Sides(Vec<f64>),
    /// Colour tokens as written.
    Colors(Vec<String>),
    /// Gradient stops, in written order.
    Stops(Vec<Stop>),
    /// The bare word `default` or `auto`, as written.
    Default(String),
}

/// One gradient stop: `[offset, color]` or `[offset, color, opacity]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Stop {
    pub offset: f64,
    /// The colour token as written.
    pub color: String,
    pub opacity: Option<f64>,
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
        PropValue::Expr(n) => match recognise(&n, &spec.widget, spec.name) {
            Some(lit) => FieldState::Literal(lit),
            None => FieldState::Expr(n.text().to_string()),
        },
    }
}

/// The state of a `theme` / `settings` key whose value is `value` (`None`: not set), read the
/// way `field_state` reads a property. Where `default_word` is set, the bare word `default` or
/// `auto` is `Literal::Default`, unless the widget's choices list it. A key written with no
/// value (`size =`) is `Expr("")`, which `key_edits` works out from its `KeySite`.
pub fn value_state(value: Option<&SyntaxNode>, widget: &Widget, default_word: bool) -> FieldState {
    let Some(v) = value else {
        return FieldState::Unset;
    };
    recognise(v, widget, &key_name(v))
        .or_else(|| {
            let word = ident_of(v)?;
            (default_word
                && (word.eq_ignore_ascii_case("default") || word.eq_ignore_ascii_case("auto")))
            .then_some(Literal::Default(word))
        })
        .map_or_else(
            || FieldState::Expr(v.text().to_string()),
            FieldState::Literal,
        )
}

/// The last piece of the key an assignment's value belongs to (`effect` for
/// `background.effect = …`): the namespace a choice may be written with.
fn key_name(value: &SyntaxNode) -> String {
    value
        .parent()
        .filter(|a| a.kind() == SyntaxKind::ASSIGN)
        .and_then(|a| a.children().find(|c| c.kind() == SyntaxKind::KEY_PATH))
        .and_then(|k| {
            k.children_with_tokens()
                .filter_map(|e| e.into_token())
                .filter(|t| t.kind() == SyntaxKind::IDENT)
                .last()
        })
        .map(|t| t.text().to_string())
        .unwrap_or_default()
}

/// The literal `widget` shows for `expr`, if it can show it exactly. `name` is the namespace a
/// choice may be written with (`vis` in `vis.label`).
fn recognise(expr: &SyntaxNode, widget: &Widget, name: &str) -> Option<Literal> {
    let int = |expr: &SyntaxNode| match literal_value(expr)? {
        LiteralValue::Number(n) if n.is_finite() && n.fract() == 0.0 => Some(Literal::Number(n)),
        _ => None,
    };
    let lit = match *widget {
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
        Widget::Choice(members) => choice_of(expr, name, members),
        Widget::ChoiceOrInt(members) => choice_of(expr, name, members).or_else(|| int(expr)),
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
        Widget::Color => color_of(expr).map(Literal::Color),
        Widget::Sides => match number_of(expr) {
            Some(n) => Some(Literal::Sides(vec![n])),
            None => elements(expr)?
                .iter()
                .map(number_of)
                .collect::<Option<Vec<_>>>()
                .filter(|v| matches!(v.len(), 2 | 4))
                .map(Literal::Sides),
        },
        Widget::ColorList(n) => elements(expr)?
            .iter()
            .map(color_of)
            .collect::<Option<Vec<_>>>()
            .filter(|v| v.len() == usize::from(n))
            .map(Literal::Colors),
        Widget::Gradient => {
            let els = elements(expr)?;
            if els.first()?.kind() == SyntaxKind::ARRAY_EXPR {
                els.iter()
                    .map(stop_of)
                    .collect::<Option<Vec<_>>>()
                    .map(Literal::Stops)
            } else {
                stop_of(expr).map(|s| Literal::Stops(vec![s]))
            }
        }
        Widget::ExprOnly => None,
    }?;
    // A number or an array a rewrite would write differently (`4.0`, spacing, line breaks,
    // comments, a trailing comma) is not shown exactly.
    let rewritten = match &lit {
        Literal::Sides(v) => Written::of(Some(expr)).sides(v),
        Literal::Colors(c) => Written::of(Some(expr)).colors(c),
        Literal::Stops(s) => Written::of(Some(expr)).stops(s),
        _ => return Some(lit),
    };
    (rewritten == expr.text().to_string()).then_some(lit)
}

/// The elements of an array literal.
fn elements(expr: &SyntaxNode) -> Option<Vec<SyntaxNode>> {
    (expr.kind() == SyntaxKind::ARRAY_EXPR).then(|| expr.children().collect())
}

fn number_of(expr: &SyntaxNode) -> Option<f64> {
    match literal_value(expr)? {
        LiteralValue::Number(n) if n.is_finite() => Some(n),
        _ => None,
    }
}

/// `[offset, color]` or `[offset, color, opacity]`.
fn stop_of(expr: &SyntaxNode) -> Option<Stop> {
    match elements(expr)?.as_slice() {
        [offset, color, rest @ ..] if rest.len() <= 1 => Some(Stop {
            offset: number_of(offset)?,
            color: color_of(color)?,
            opacity: match rest {
                [o] => Some(number_of(o)?),
                _ => None,
            },
        }),
        _ => None,
    }
}

/// How the value being replaced is written: what a rewritten colour or array keeps of it.
struct Written {
    /// A comma and what follows it: `", "` unless the current value writes otherwise.
    sep: String,
    /// The blanks inside the brackets.
    pad: String,
    /// The current colour tokens, in order.
    colors: Vec<String>,
}

impl Written {
    fn of(current: Option<&SyntaxNode>) -> Self {
        let tokens: Vec<_> = current
            .into_iter()
            .flat_map(|n| n.descendants_with_tokens().filter_map(|e| e.into_token()))
            .collect();
        // The blanks after the first token of `kind`, when they stay on its line.
        let after = |kind: SyntaxKind| {
            let t = tokens.iter().find(|t| t.kind() == kind)?;
            match t.next_token() {
                Some(n) if n.kind() == SyntaxKind::WHITESPACE => {
                    let ws = n.text();
                    (!ws.contains(['\n', '\r'])).then(|| ws.to_string())
                }
                _ => Some(String::new()),
            }
        };
        Written {
            sep: format!(
                ",{}",
                after(SyntaxKind::COMMA).unwrap_or_else(|| " ".into())
            ),
            pad: after(SyntaxKind::L_BRACK).unwrap_or_default(),
            colors: tokens
                .iter()
                .filter(|t| t.kind() == SyntaxKind::COLOR)
                .map(|t| t.text().to_string())
                .collect(),
        }
    }

    fn array(&self, items: impl Iterator<Item = String>) -> String {
        let items: Vec<String> = items.collect();
        format!("[{0}{1}{0}]", self.pad, items.join(&self.sep))
    }

    /// The `i`-th colour: as written when it is the current token, else `#rrggbb`
    /// (`#rrggbbaa` below full alpha) in the letter case of the current token.
    fn color(&self, i: usize, new: &str) -> String {
        let current = self.colors.get(i).or(self.colors.first());
        if current.is_some_and(|c| c == new) {
            return new.to_string();
        }
        let Some([r, g, b, a]) = parse_color(new) else {
            return new.to_string();
        };
        let hex = if a == 255 {
            format!("#{r:02x}{g:02x}{b:02x}")
        } else {
            format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
        };
        let upper = current.is_some_and(|c| {
            c.contains(|ch: char| ch.is_ascii_uppercase())
                && !c.contains(|ch: char| ch.is_ascii_lowercase())
        });
        if upper { hex.to_ascii_uppercase() } else { hex }
    }

    fn sides(&self, v: &[f64]) -> String {
        match v {
            [n] => format!("{n}"),
            _ => self.array(v.iter().map(|n| format!("{n}"))),
        }
    }

    fn colors(&self, c: &[String]) -> String {
        self.array(c.iter().enumerate().map(|(i, c)| self.color(i, c)))
    }

    /// One stop is one array; several are an array of arrays.
    fn stops(&self, s: &[Stop]) -> String {
        let stop = |(i, s): (usize, &Stop)| {
            let mut parts = vec![format!("{}", s.offset), self.color(i, &s.color)];
            parts.extend(s.opacity.map(|o| format!("{o}")));
            self.array(parts.into_iter())
        };
        match s {
            [one] => stop((0, one)),
            _ => self.array(s.iter().enumerate().map(stop)),
        }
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
/// property may be a flag; an empty type list unsets. Fails when `new` is not one complete value
/// (see [`check_value`](crate::edit::check_value)), or when the value to replace or remove has a
/// syntax error ([`EditError::BrokenValue`]).
pub fn field_edits(
    root: &Root,
    entry: &Entry,
    spec: &FieldSpec,
    new: &FieldState,
) -> Result<Vec<TextEdit>, EditError> {
    if *new == field_state(entry, spec) {
        return Ok(Vec::new());
    }
    check_numbers(new)?;
    let value = match new {
        FieldState::Unset => None,
        FieldState::Literal(Literal::TypeList(t)) if t.is_empty() => None,
        FieldState::Bare if spec.bare => Some(NewValue::Bare),
        FieldState::Bare | FieldState::Block(_) => return Ok(Vec::new()),
        FieldState::Expr(t) => Some(NewValue::Raw(t.clone())),
        FieldState::Literal(lit) => {
            let value = entry.prop(spec.name).and_then(|p| match p.value() {
                PropValue::Expr(n) => Some(n),
                _ => None,
            });
            Some(NewValue::Raw(match lit {
                Literal::TypeList(t) => {
                    let current = value.as_ref().and_then(string_of);
                    // An excluded name keeps the `-` it is written with.
                    let minus: Vec<String> = current
                        .as_ref()
                        .and_then(|(s, _)| type_tokens(s))
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|(_, prefix)| *prefix == Some('-'))
                        .map(|(name, _)| name.to_ascii_lowercase())
                        .collect();
                    let q = current.map_or_else(|| preferred_quote(root, spec.name), |(_, q)| q);
                    render_type_list(t, q, |name| minus.contains(&name.to_ascii_lowercase()))
                }
                _ => render_literal(root, spec.name, lit, value.as_ref()),
            }))
        }
    };
    fn on<T: HasProps>(
        n: &T,
        name: &str,
        value: Option<NewValue>,
    ) -> Result<Vec<TextEdit>, EditError> {
        if let Some(v) = value {
            return set_property(n, name, v);
        }
        let want = canonical_prop(name);
        for p in n.props().iter().filter(|p| p.canonical() == want) {
            if let PropValue::Expr(v) | PropValue::Block(v) = p.value() {
                whole(&v)?;
            }
        }
        Ok(remove_property(n, name))
    }
    match entry {
        Entry::Item(n) => on(n, spec.name, value),
        Entry::Menu(n) => on(n, spec.name, value),
        Entry::Separator(n) => on(n, spec.name, value),
        Entry::Modify(n) => on(n, spec.name, value),
        Entry::Remove(n) => on(n, spec.name, value),
        _ => Ok(Vec::new()),
    }
}

/// Fails for a number that has no source text (`inf` would be written as a name).
fn check_numbers(new: &FieldState) -> Result<(), EditError> {
    let finite = match new {
        FieldState::Literal(Literal::Number(n)) => n.is_finite(),
        FieldState::Literal(Literal::Sides(v)) => v.iter().all(|n| n.is_finite()),
        FieldState::Literal(Literal::Stops(s)) => s
            .iter()
            .all(|s| s.offset.is_finite() && s.opacity.is_none_or(f64::is_finite)),
        _ => true,
    };
    if finite {
        Ok(())
    } else {
        Err(EditError::InvalidValue("this is not a number".into()))
    }
}

/// Source text for a literal of the property or key `name`, replacing `current` (the value
/// written now, if any). Strings use the quote of the current string, else the file's
/// preferred quote for `name`; a quoted choice keeps its own quote, and a namespaced one the
/// current namespace (else the last piece of `name`). Numbers have no trailing `.0`; excluded
/// type names get `~`. Colours are `#rrggbb` (`#rrggbbaa` below full alpha), in the letter case
/// of the colour they replace; an unchanged colour stays as written. Arrays keep the current
/// spacing; one gradient stop is one array, several are nested.
pub fn render_literal(
    root: &Root,
    name: &str,
    lit: &Literal,
    current: Option<&SyntaxNode>,
) -> String {
    render_with(name, lit, current, || preferred_quote(root, name))
}

/// `render_literal`, with `preferred` giving the quote of a string that replaces no string.
fn render_with(
    name: &str,
    lit: &Literal,
    current: Option<&SyntaxNode>,
    preferred: impl Fn() -> QuoteStyle,
) -> String {
    let quote = || {
        current
            .and_then(string_of)
            .map_or_else(&preferred, |(_, q)| q)
    };
    match lit {
        Literal::Text(s) => string_literal_styled(s, quote()),
        // `Display` for f64 writes `3`, not `3.0`.
        Literal::Number(n) => format!("{n}"),
        Literal::Bool(b, BoolStyle::Word) => b.to_string(),
        Literal::Bool(b, BoolStyle::Digit) => u8::from(*b).to_string(),
        Literal::Choice(v, ChoiceStyle::Ident) => v.clone(),
        Literal::Choice(v, ChoiceStyle::Namespaced) => {
            let own = name.rsplit('.').next().unwrap_or(name);
            // The current spelling of the field's own namespace (`Vis.`), never another name's
            // (`sys.` in `vis=sys.foo`).
            let ns = current
                .filter(|n| n.kind() == SyntaxKind::NAME_REF)
                .and_then(|n| match tokens(n).as_slice() {
                    [
                        (SyntaxKind::IDENT, ns),
                        (SyntaxKind::DOT, _),
                        (SyntaxKind::IDENT, _),
                    ] if ns.eq_ignore_ascii_case(own) => Some(ns.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| own.to_string());
            format!("{ns}.{v}")
        }
        Literal::Choice(v, ChoiceStyle::Quoted(q)) => string_literal_styled(v, *q),
        Literal::TypeList(t) => render_type_list(t, quote(), |_| false),
        Literal::Glyph(c) => glyph_literal(*c),
        Literal::Color(c) => Written::of(current).color(0, c),
        Literal::Sides(v) => Written::of(current).sides(v),
        Literal::Colors(c) => Written::of(current).colors(c),
        Literal::Stops(s) => Written::of(current).stops(s),
        Literal::Default(word) => word.clone(),
    }
}

/// The edits that make `field` of `section` hold `new` in this file. `site` is where the key
/// is written now (the winning assignment), `None` when the file does not set it. Empty when
/// `new` equals the current state, so looking never edits. With a site the value is rewritten
/// in place (`Unset` removes the assignment); without one the key is added with `set_key`.
/// `Bare` and `Block` never apply to keys. Fails like [`field_edits`].
pub fn key_edits(
    root: &Root,
    section: &str,
    field: &KeyField,
    site: Option<&KeySite>,
    new: &FieldState,
) -> Result<Vec<TextEdit>, EditError> {
    let value = site.and_then(|s| s.value.as_ref());
    let current = match site {
        Some(s) if s.value.is_none() => FieldState::Expr(String::new()),
        _ => value_state(value, &field.widget, field.default_word),
    };
    if *new == current {
        return Ok(Vec::new());
    }
    check_numbers(new)?;
    let raw = match new {
        FieldState::Unset => {
            if let Some(v) = value {
                whole(v)?;
            }
            return Ok(site.map(remove_key).unwrap_or_default());
        }
        FieldState::Bare | FieldState::Block(_) => return Ok(Vec::new()),
        FieldState::Expr(t) => t.clone(),
        FieldState::Literal(lit) => render_with(field.key, lit, value, || {
            key_quote(root, section, field.key)
        }),
    };
    match site {
        Some(s) => set_key_value(s, &raw),
        None => set_key(root, section, field, &raw),
    }
}

/// The quote a new string for `key` of `section` uses: that of the key's other strings in the
/// file (the last one), else the one most of the section's strings use, else `'`.
fn key_quote(root: &Root, section: &str, key: &str) -> QuoteStyle {
    let quoted: Vec<(String, QuoteStyle)> = key_sites(root, section)
        .into_iter()
        .filter_map(|s| {
            let v = s.value.filter(|v| v.kind() == SyntaxKind::LITERAL)?;
            let q = match v.first_token()?.kind() {
                SyntaxKind::SQ_STRING => QuoteStyle::Single,
                SyntaxKind::BT_STRING => QuoteStyle::Backtick,
                SyntaxKind::DQ_STRING => QuoteStyle::Double,
                _ => return None,
            };
            Some((s.canonical, q))
        })
        .collect();
    if let Some((_, q)) = quoted.iter().rfind(|(k, _)| k == key) {
        return *q;
    }
    let styles = [QuoteStyle::Single, QuoteStyle::Backtick, QuoteStyle::Double];
    let count = |q: QuoteStyle| quoted.iter().filter(|(_, x)| *x == q).count();
    // Ties go to the earlier style, as in `preferred_quote`.
    styles
        .into_iter()
        .rev()
        .max_by_key(|q| count(*q))
        .unwrap_or(QuoteStyle::Single)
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
