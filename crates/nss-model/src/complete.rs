//! Completion: what can be written at a byte offset of a text.
//!
//! The text around the caret is unfinished more often than not, so what comes after the caret
//! says nothing about where it is: the text before it is parsed with a made-up name in place of
//! the word being typed, and the place of that name in the tree is the answer. The whole text
//! only tells which properties the entry has already.

use std::ops::Range;

use nss_syntax::lexer::{InterpSegment, interp_segments, lex};
use nss_syntax::{SyntaxKind, SyntaxNode, SyntaxToken};

use crate::aliases::canonical_prop;
use crate::ast::{AstNode, Entry, Property, Root};
use crate::form::{Literal, Widget, fields_for, preferred_choice_style, render_literal};
use crate::keys::{canonical_key, key_fields};
use crate::locate::entry_starting_at;
use crate::schema::{THEME_NAMES, TYPE_NAMES, ValueKind, prop_specs, section_keys};

/// The name parsed in place of the word at the caret.
const PLACE: &str = "zzcaretzz";
/// What an expression on its own is parsed after.
const DECL: &str = "$_=";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// What starts an entry: `item`, `theme`.
    Entry,
    Property,
    /// A fixed value of a property or key.
    Value,
    /// A `theme` or `settings` key.
    Key,
    Variable,
    Image,
    Builtin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub label: String,
    /// What replaces the completion's range.
    pub insert: String,
    pub kind: Kind,
    /// What it is, in a few words.
    pub detail: String,
    /// What the typed text is compared with.
    key: String,
}

impl Candidate {
    fn new(kind: Kind, name: &str, detail: impl Into<String>) -> Self {
        Candidate {
            label: name.to_string(),
            insert: name.to_string(),
            kind,
            detail: detail.into(),
            key: name.to_lowercase(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    /// The word (or dotted name) at the caret, which a candidate replaces.
    pub range: Range<usize>,
    /// Never empty: those that start with what is typed first, then those that contain it.
    pub candidates: Vec<Candidate>,
}

/// A name of the language itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Builtin {
    /// What it is a member of (`sel.file`); empty for a global.
    pub parent: &'static str,
    pub name: &'static str,
    /// Its arguments, `(text, start, length)`, or what it is, in a few words.
    pub detail: &'static str,
}

/// The names the text can use, besides the schema's.
#[derive(Debug, Clone, Copy, Default)]
pub struct Names<'a> {
    /// The project's variables, without `$`.
    pub variables: &'a [String],
    /// The names of the project's image declarations, without `@`.
    pub images: &'a [String],
    pub builtins: &'a [Builtin],
}

/// Whose value an expression edited on its own is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner<'a> {
    /// The property `name` of an entry of `kind` (`Entry::kind_name`).
    Property { kind: &'a str, name: &'a str },
    /// A `theme` or `settings` key.
    Key { section: &'a str, key: &'a str },
    /// A variable or an image.
    Declaration,
}

/// What can be written at `offset` in the file `text`; `None` when there is nothing to offer.
pub fn complete(text: &str, offset: usize, names: &Names) -> Option<Completion> {
    at(text, offset, 0, names)
}

/// [`complete`] in the value `text` of `owner`, on its own.
pub fn complete_value(
    owner: Owner,
    text: &str,
    offset: usize,
    names: &Names,
) -> Option<Completion> {
    let before = match owner {
        Owner::Property { kind, name } => format!("{kind}({name}="),
        Owner::Key { section, key } => format!("{section}{{{key}="),
        Owner::Declaration => DECL.to_string(),
    };
    let start = before.len();
    let mut found = at(&(before + text), start + offset, start, names)?;
    found.range = found.range.start - start..found.range.end - start;
    Some(found)
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Where the caret is.
enum Place {
    /// Where an entry can start: at the top level, or in a menu.
    Entry { top: bool },
    /// The name of a property of `entry`; `name` is what is written of it, up to the caret.
    Name { entry: SyntaxNode, name: SyntaxNode },
    /// A key of `section` below `base` (dotted), with its path from byte `start`.
    Key {
        section: String,
        base: String,
        start: usize,
    },
    /// A name in an expression.
    Expr(Expr),
}

struct Expr {
    /// `$` or `@` right before the name.
    sigil: Option<SyntaxKind>,
    /// What it is a member of (`sel.file`), lowercase. `Some("")`: of a value.
    parent: Option<String>,
    /// The property (entry kind, canonical name) or key (section, canonical key) whose fixed
    /// values can stand here.
    value_of: Option<(String, String)>,
}

/// [`complete`]; from byte `own` on, the text is the user's.
fn at(text: &str, offset: usize, own: usize, names: &Names) -> Option<Completion> {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    let before = &text[..offset];
    let word = before.trim_end_matches(is_word).len();
    // A number, a colour or a glyph.
    if before[word..].starts_with(|c: char| c.is_ascii_digit())
        || before[..word].ends_with(['#', '\\'])
    {
        return None;
    }
    let place = place(&format!("{}{PLACE}", &before[..word]))?;
    let start = match &place {
        Place::Name { name, .. } => usize::from(name.text_range().start()),
        Place::Key { start, .. } => *start,
        Place::Entry { .. } | Place::Expr(_) => word,
    };
    if own > 0 && !matches!(place, Place::Expr(_)) {
        return None;
    }
    // The caret in a word: all of it is replaced. Before a word: nothing of it.
    let mut end = offset;
    if start < offset {
        let path = matches!(place, Place::Name { .. } | Place::Key { .. });
        let rest = |at: usize| text[at..].len() - text[at..].trim_start_matches(is_word).len();
        end += rest(end);
        while path && text[end..].starts_with(['.', '-']) && rest(end + 1) > 0 {
            end += 1 + rest(end + 1);
        }
    }
    let all = match place {
        Place::Entry { top } => entries(top),
        Place::Name { entry, .. } => properties(text, &entry, start..end),
        Place::Key { section, base, .. } => section_key_names(&section, &base),
        Place::Expr(e) => expression(text, &e, names),
    };
    let candidates = ranked(all, &before[start..]);
    (!candidates.is_empty()).then_some(Completion {
        range: start..end,
        candidates,
    })
}

/// The candidates that fit what is typed: the same, then those that start with it, then those
/// that contain it (from two letters on). Each keeps its order otherwise.
fn ranked(all: Vec<Candidate>, typed: &str) -> Vec<Candidate> {
    let typed = typed.to_lowercase();
    let rank = |c: &Candidate| {
        if c.key == typed {
            Some(0)
        } else if c.key.starts_with(&typed) {
            Some(1)
        } else {
            (typed.len() > 1 && c.key.contains(&typed)).then_some(2)
        }
    };
    let mut seen = std::collections::HashSet::new();
    let mut fitting: Vec<(i32, Candidate)> = all
        .into_iter()
        .filter_map(|c| Some((rank(&c)?, c)))
        .filter(|(_, c)| seen.insert(c.label.clone()))
        .collect();
    fitting.sort_by_key(|(rank, _)| *rank);
    fitting.into_iter().map(|(_, c)| c).collect()
}

/// Where the `PLACE` at the end of `probe` is; `None` in a comment, the text of a string or
/// where a new name is given.
fn place(probe: &str) -> Option<Place> {
    let last = lex(probe).pop()?;
    let start = probe.len() - usize::from(last.len);
    match last.kind {
        SyntaxKind::IDENT => {}
        SyntaxKind::SQ_STRING | SyntaxKind::BT_STRING => {
            // Inside `@name`, `@(…)` or `@{…}`: an expression on its own.
            let string = &probe[start..];
            let (range, open) = match interp_segments(string).pop()? {
                InterpSegment::Expr(r) if string[..r.start].ends_with('@') => (r, "@"),
                InterpSegment::Expr(r) => (r, ""),
                InterpSegment::Block(r) => (r, "{"),
                _ => return None,
            };
            if range.end != string.len() {
                return None;
            }
            return place(&format!("{DECL}{open}{}", &string[range]))
                .filter(|p| matches!(p, Place::Expr(_)));
        }
        _ => return None,
    }
    let (root, _) = Root::parse(probe);
    let token = root.syntax().last_token().filter(|t| t.text() == PLACE)?;
    let node = token.parent()?;
    match node.kind() {
        SyntaxKind::PROP_NAME => {
            let entry = node.ancestors().find(|n| kind_of(n).is_some())?;
            Some(Place::Name { entry, name: node })
        }
        SyntaxKind::KEY_PATH => key_place(&node),
        SyntaxKind::ERROR => error_place(&token),
        // The word after `item` or `import` with nothing between; both take no name.
        SyntaxKind::NAME_REF | SyntaxKind::MEMBER_EXPR => Some(Place::Expr(expr_place(&node))),
        _ => None,
    }
}

/// The kind name of an entry with properties.
fn kind_of(node: &SyntaxNode) -> Option<&'static str> {
    let kind = Entry::cast(node.clone())?.kind_name();
    matches!(kind, "item" | "menu" | "separator" | "modify" | "remove").then_some(kind)
}

fn names_in(path: &SyntaxNode) -> impl Iterator<Item = SyntaxToken> {
    path.children_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| t.kind() == SyntaxKind::IDENT)
}

fn key_place(path: &SyntaxNode) -> Option<Place> {
    let (mut base, mut start) = (Vec::new(), usize::from(path.text_range().start()));
    let sections: Vec<SyntaxNode> = path
        .ancestors()
        .filter(|n| n.kind() == SyntaxKind::SECTION)
        .filter_map(|s| s.children().find(|c| c.kind() == SyntaxKind::KEY_PATH))
        .filter(|p| p != path)
        .collect();
    for outer in sections.iter().rev() {
        base.extend(names_in(outer).map(|t| t.text().to_lowercase()));
    }
    if base.is_empty() {
        // At the top level the first name is the section's.
        let mut own = names_in(path);
        let section = own.next()?;
        let Some(key) = own.next() else {
            return Some(Place::Entry { top: true });
        };
        base.push(section.text().to_lowercase());
        start = usize::from(key.text_range().start());
    }
    let section = base.remove(0);
    Some(Place::Key {
        section,
        base: base.join("."),
        start,
    })
}

/// In what is no entry (yet): the start of one when nothing but the name is on its line.
fn error_place(token: &SyntaxToken) -> Option<Place> {
    let mut previous = std::iter::successors(token.prev_token(), SyntaxToken::prev_token);
    let starts = previous
        .find_map(|t| match t.kind() {
            SyntaxKind::WHITESPACE if !t.text().contains('\n') => None,
            SyntaxKind::BLOCK_COMMENT => None,
            SyntaxKind::WHITESPACE | SyntaxKind::LINE_COMMENT => Some(true),
            SyntaxKind::L_BRACE | SyntaxKind::R_BRACE | SyntaxKind::R_PAREN => Some(true),
            _ => Some(false),
        })
        .unwrap_or(true);
    let around = token.parent()?.parent()?;
    match around.kind() {
        _ if !starts => None,
        SyntaxKind::ROOT => Some(Place::Entry { top: true }),
        SyntaxKind::MENU_BODY => Some(Place::Entry { top: false }),
        _ => None,
    }
}

fn expr_place(name: &SyntaxNode) -> Expr {
    let sigil = name
        .first_token()
        .map(|t| t.kind())
        .filter(|k| matches!(k, SyntaxKind::DOLLAR | SyntaxKind::AT));
    let parent = match name.kind() {
        SyntaxKind::MEMBER_EXPR => Some(String::new()),
        _ => {
            let mut parts: Vec<String> = names_in(name).map(|t| t.text().to_lowercase()).collect();
            parts.pop();
            (!parts.is_empty()).then(|| parts.join("."))
        }
    };
    Expr {
        value_of: (sigil != Some(SyntaxKind::DOLLAR) && parent.is_none())
            .then(|| value_owner(name))
            .flatten(),
        sigil,
        parent,
    }
}

/// The property or key `name` is the value of: alone, or one of the outcomes of an `if` or
/// `? :`.
fn value_owner(name: &SyntaxNode) -> Option<(String, String)> {
    for node in name.ancestors().skip(1) {
        match node.kind() {
            SyntaxKind::PROPERTY => {
                let kind = node.ancestors().find_map(|n| kind_of(&n))?;
                let name = Property::cast(node)?.canonical().into_owned();
                return Some((kind.to_string(), name));
            }
            SyntaxKind::ASSIGN => {
                let mut path = Vec::new();
                for outer in node.ancestors() {
                    if let Some(p) = outer.children().find(|c| c.kind() == SyntaxKind::KEY_PATH) {
                        path.splice(0..0, names_in(&p).map(|t| t.text().to_lowercase()));
                    }
                }
                if path.is_empty() {
                    return None;
                }
                let section = path.remove(0);
                // `theme = "modern"` is its name.
                let key = if path.is_empty() {
                    "name".to_string()
                } else {
                    canonical_key(&path)
                };
                return Some((section, key));
            }
            SyntaxKind::CALL_EXPR => {
                let callee = node.first_child()?.text().to_string();
                if !callee.trim_start_matches('@').eq_ignore_ascii_case("if") {
                    return None;
                }
            }
            SyntaxKind::ARG_LIST
            | SyntaxKind::PAREN_EXPR
            | SyntaxKind::INTERP_EXPR
            | SyntaxKind::TERNARY_EXPR => {}
            _ => return None,
        }
    }
    None
}

fn entries(top: bool) -> Vec<Candidate> {
    let everywhere = [
        ("item", "a menu item"),
        ("menu", "a submenu"),
        ("separator", "a line"),
        ("modify", "changes existing items"),
        ("remove", "removes existing items"),
        ("import", "another file"),
    ];
    let at_top = [
        ("theme", "colors and sizes"),
        ("settings", "how Shell behaves"),
    ];
    everywhere
        .iter()
        .chain(at_top.iter().filter(|_| top))
        .map(|(name, detail)| Candidate::new(Kind::Entry, name, *detail))
        .collect()
}

/// The properties `entry` (of the text up to the caret) can have and does not have yet; the
/// one at `own` is the one being written.
fn properties(text: &str, entry: &SyntaxNode, own: Range<usize>) -> Vec<Candidate> {
    let Some(kind) = kind_of(entry) else {
        return Vec::new();
    };
    // The name's parent is the property, and its parent the list or the body.
    let in_body = entry
        .last_token()
        .and_then(|t| t.parent()?.parent()?.parent())
        .is_some_and(|n| n.kind() == SyntaxKind::ITEM_BODY);
    // An item's body has the same properties once per command.
    let mut set = Vec::new();
    if !in_body {
        let written = |entry: &SyntaxNode| -> Vec<Property> {
            entry
                .children()
                .filter(|c| c.kind() == SyntaxKind::PROP_LIST)
                .flat_map(|l| l.children())
                .filter_map(Property::cast)
                .collect()
        };
        let (root, _) = Root::parse(text);
        let whole = entry_starting_at(&root, entry.text_range().start())
            .filter(|e| e.kind_name() == kind)
            .map(|e| written(e.syntax()))
            .unwrap_or_default();
        let outside = |p: &Property| {
            let start = usize::from(p.syntax().text_range().start());
            start < own.start || start > own.end
        };
        set.extend(
            written(entry)
                .into_iter()
                .chain(whole)
                .filter(outside)
                .map(|p| p.canonical().into_owned()),
        );
    }
    let fields = fields_for(kind);
    let label = |name: &str| {
        fields
            .iter()
            .find(|f| f.name == name)
            .map_or("", |f| f.label)
    };
    // In the form's order; what the form does not show comes last.
    let order = fields.iter().map(|f| f.name);
    let rest = prop_specs()
        .iter()
        .filter(|s| s.on.contains(kind) && fields.iter().all(|f| f.name != s.name))
        .map(|s| s.name);
    order
        .chain(rest)
        .filter(|name| !set.iter().any(|s| s == name))
        .map(|name| Candidate::new(Kind::Property, name, label(name)))
        .collect()
}

/// The keys of `section` below `base`, relative to it.
fn section_key_names(section: &str, base: &str) -> Vec<Candidate> {
    section_keys(section)
        .iter()
        .filter_map(|k| {
            let path = match base {
                "" => Some(k.path),
                _ => k.path.strip_prefix(base)?.strip_prefix('.'),
            }?;
            // `normal-disabled` is another spelling of `normal.disabled`.
            (!path.contains('-')).then(|| Candidate::new(Kind::Key, path, value_text(&k.value)))
        })
        .collect()
}

fn value_text(value: &ValueKind) -> String {
    match value {
        ValueKind::Bool => "true or false".into(),
        ValueKind::Number { min, max } => match (min, max) {
            (Some(a), Some(b)) => format!("{a} to {b}"),
            (Some(a), None) => format!("from {a}"),
            (None, Some(b)) => format!("up to {b}"),
            (None, None) => "number".into(),
        },
        ValueKind::Color => "color".into(),
        ValueKind::Str => "text".into(),
        ValueKind::Enum(_) => "one of a few names".into(),
        ValueKind::TypeList => "types".into(),
        ValueKind::Image => "image".into(),
        ValueKind::BoxSides => "1, 2 or 4 numbers".into(),
        ValueKind::Array => "list".into(),
        ValueKind::Expr | ValueKind::Any => "value".into(),
    }
}

/// The fixed values of a property or key (see [`Expr::value_of`]).
fn fixed_values(text: &str, owner: &str, name: &str) -> Vec<Candidate> {
    let field = fields_for(owner)
        .into_iter()
        .find(|f| f.name == name)
        .map(|f| (f.label, f.widget));
    let key = || {
        let field = key_fields(owner).iter().find(|f| f.key == name)?;
        Some((field.label, field.widget))
    };
    let Some((label, widget)) = field.or_else(key) else {
        return match (owner, name) {
            ("theme", "name") => THEME_NAMES
                .iter()
                .map(|n| Candidate::new(Kind::Value, n, "Theme"))
                .collect(),
            _ => Vec::new(),
        };
    };
    let value = |name: &str| Candidate::new(Kind::Value, name, label);
    match widget {
        Widget::Choice(members) | Widget::ChoiceOrInt(members) => {
            // Written the way the file writes it: `single`, `mode.single` or `"single"`.
            let root = Root::parse(text).0;
            let style = preferred_choice_style(&root, name);
            let written = |m: &&str| Candidate {
                insert: render_literal(&root, name, &Literal::Choice(m.to_string(), style), None),
                ..value(m)
            };
            members.iter().map(written).collect()
        }
        Widget::Bool => vec![value("true"), value("false")],
        // The list is a string, never an expression.
        Widget::TypeList => TYPE_NAMES
            .iter()
            .map(|t| Candidate {
                insert: format!("'{t}'"),
                ..value(t)
            })
            .collect(),
        Widget::Image => ["inherit", "cmd", "none"].map(value).to_vec(),
        _ => Vec::new(),
    }
}

fn expression(text: &str, e: &Expr, names: &Names) -> Vec<Candidate> {
    let builtins = |parent: &str| -> Vec<Candidate> {
        names
            .builtins
            .iter()
            .filter(|b| b.parent == parent)
            .map(|b| Candidate::new(Kind::Builtin, b.name, b.detail))
            .collect()
    };
    let variables = |sigil: &str, insert: &str| -> Vec<Candidate> {
        let all = names.variables.iter();
        all.map(|v| Candidate {
            label: format!("{sigil}{v}"),
            insert: format!("{insert}{v}"),
            ..Candidate::new(Kind::Variable, v, "variable")
        })
        .collect()
    };
    let images = |ns: &str| -> Vec<Candidate> {
        let all = names.images.iter();
        all.map(|i| Candidate {
            label: format!("{ns}{i}"),
            insert: format!("{ns}{i}"),
            ..Candidate::new(Kind::Image, i, "image of this project")
        })
        .collect()
    };
    match (&e.parent, e.sigil) {
        (None, Some(SyntaxKind::DOLLAR)) => variables("$", ""),
        (None, sigil) => {
            let mut all = match &e.value_of {
                Some((owner, name)) if sigil.is_none() => fixed_values(text, owner, name),
                _ => Vec::new(),
            };
            let image_wanted = e.value_of.as_ref().is_some_and(|(_, name)| {
                matches!(
                    &*canonical_prop(name),
                    "image" | "image.sel" | "background.image"
                )
            });
            let vars = match sigil {
                Some(_) => variables("@", ""),
                None => variables("$", "$"),
            };
            if image_wanted {
                all.extend(images("icon."));
                all.extend(vars);
            } else {
                all.extend(vars);
                if sigil.is_some() {
                    all.extend(images("icon."));
                }
            }
            all.extend(builtins(""));
            all
        }
        (Some(parent), sigil) => {
            let mut all = match parent.as_str() {
                "var" => variables("", ""),
                "icon" => images(""),
                _ => Vec::new(),
            };
            if sigil != Some(SyntaxKind::DOLLAR) {
                all.extend(builtins(parent));
            }
            if all.is_empty() && parent != "loc" {
                // Members of a text or a colour.
                all.extend(
                    [
                        ("len", "length of a text"),
                        ("light", "(percent), of a color"),
                        ("dark", "(percent), of a color"),
                        ("opacity", "(percent), of a color"),
                        ("invert", "of a color"),
                    ]
                    .map(|(name, detail)| Candidate::new(Kind::Builtin, name, detail)),
                );
            }
            all
        }
    }
}
