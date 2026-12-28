//! Minimal text edits for properties, plus string-literal quoting.
//!
//! Every function returns [`TextEdit`]s against the original text; only the
//! bytes an edit touches change.

use crate::aliases::canonical_prop;
use crate::ast::{AstNode, Entry, HasProps, PropValue, Property, Root, child_of_kind, full_text};
use nss_syntax::{SyntaxError, SyntaxKind, SyntaxNode, SyntaxToken};
use rowan::{TextRange, TextSize};

/// Replace `range` with `insert` (pure insertion when the range is empty).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub range: TextRange,
    pub insert: String,
}

impl TextEdit {
    fn new(start: TextSize, end: TextSize, insert: impl Into<String>) -> Self {
        TextEdit {
            range: TextRange::new(start, end),
            insert: insert.into(),
        }
    }

    fn insert_at(at: TextSize, insert: impl Into<String>) -> Self {
        Self::new(at, at, insert)
    }
}

/// Why an edit could not be planned or applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditError {
    /// Two edits overlap.
    Overlap,
    /// A range is past the text or not on a char boundary.
    OutOfRange,
    /// The container cannot hold this kind of entry.
    NotAllowedHere {
        entry: &'static str,
        container: &'static str,
    },
    /// The text for a value is not exactly one complete value; why.
    InvalidValue(String),
    /// The file has a syntax error at the value, so where the value ends is a guess: replacing
    /// or removing it could take the text after it along.
    BrokenValue,
    /// The entry source is not exactly one entry.
    InvalidSource,
    /// `move_entry` across trees; use `move_entry_between`.
    DifferentFiles,
    /// `move_entry_between` within one tree; use `move_entry`.
    SameFile,
    /// The editor has no such document open.
    UnknownFile,
    /// More than two files in one step.
    TooManyFiles,
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            EditError::Overlap => write!(f, "edits overlap"),
            EditError::OutOfRange => write!(f, "edit range is outside the text"),
            EditError::NotAllowedHere { entry, container } => {
                write!(f, "a {entry} cannot go in a {container}")
            }
            EditError::InvalidValue(why) => write!(f, "{why}"),
            EditError::BrokenValue => write!(
                f,
                "the text has a syntax error here; fix it in the text first"
            ),
            EditError::InvalidSource => write!(f, "the source is not exactly one entry"),
            EditError::DifferentFiles => {
                write!(f, "the entry and the target are in different files")
            }
            EditError::SameFile => write!(f, "the entry and the target are in the same file"),
            EditError::UnknownFile => write!(f, "the file is not part of the project"),
            EditError::TooManyFiles => write!(f, "it would change more than two files at once"),
        }
    }
}

impl std::error::Error for EditError {}

/// Apply non-overlapping edits. Edits are validated first (in range, on char
/// boundaries, no overlap); pure inserts at one offset keep the given order.
pub fn apply_edits(text: &str, edits: &[TextEdit]) -> Result<String, EditError> {
    let mut sorted: Vec<&TextEdit> = edits.iter().collect();
    // Stable: equal keys (inserts at one offset) keep the caller's order.
    sorted.sort_by_key(|e| (e.range.start(), e.range.end()));
    let mut prev_end = 0;
    for e in &sorted {
        let (s, end) = (usize::from(e.range.start()), usize::from(e.range.end()));
        if end > text.len() || !text.is_char_boundary(s) || !text.is_char_boundary(end) {
            return Err(EditError::OutOfRange);
        }
        if s < prev_end {
            return Err(EditError::Overlap);
        }
        prev_end = end;
    }
    let mut out = String::with_capacity(text.len());
    let mut pos = 0;
    for e in sorted {
        out.push_str(&text[pos..usize::from(e.range.start())]);
        out.push_str(&e.insert);
        pos = usize::from(e.range.end());
    }
    out.push_str(&text[pos..]);
    Ok(out)
}

/// Where `range` ends up after `edits` (non-overlapping, any order) are applied. An insert at
/// the range's start counts as before it. `None` when an edit replaces text that overlaps the
/// start; an edit cutting into the end leaves the range ending after the new text.
pub fn map_range(range: TextRange, edits: &[TextEdit]) -> Option<TextRange> {
    let mut sorted: Vec<&TextEdit> = edits.iter().collect();
    sorted.sort_by_key(|e| (e.range.start(), e.range.end()));
    let (start, end) = (
        i64::from(u32::from(range.start())),
        i64::from(u32::from(range.end())),
    );
    let (mut new_start, mut new_end) = (start, end);
    let mut delta = 0i64;
    for e in sorted {
        let (es, ee) = (
            i64::from(u32::from(e.range.start())),
            i64::from(u32::from(e.range.end())),
        );
        let change = e.insert.len() as i64 - (ee - es);
        if ee <= start {
            new_start += change;
            new_end += change;
        } else if es <= start {
            return None;
        } else if es < end {
            if ee <= end {
                new_end += change;
            } else {
                new_end = es + delta + e.insert.len() as i64;
                break;
            }
        } else {
            break;
        }
        delta += change;
    }
    let to_size = |n: i64| u32::try_from(n).ok().map(TextSize::from);
    Some(TextRange::new(to_size(new_start)?, to_size(new_end)?))
}

/// One edit turning `old` into `new`: the span between their common prefix and suffix (never
/// splitting a character). `None` when they are equal.
pub fn diff_edit(old: &str, new: &str) -> Option<TextEdit> {
    if old == new {
        return None;
    }
    let mut prefix = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(prefix) || !new.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let room = old.len().min(new.len()) - prefix;
    let mut suffix = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(room)
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    let size = |n: usize| TextSize::new(u32::try_from(n).unwrap_or(u32::MAX));
    Some(TextEdit::new(
        size(prefix),
        size(old.len() - suffix),
        &new[prefix..new.len() - suffix],
    ))
}

/// The value to write for a property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewValue {
    /// A bare flag: `name`.
    Bare,
    /// Expression source text: `name=<text>`. Only one complete value is accepted (see
    /// [`check_value`]); blanks around it are dropped.
    Raw(String),
}

fn token_of(node: &SyntaxNode, kinds: &[SyntaxKind]) -> Option<SyntaxToken> {
    node.children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| kinds.contains(&t.kind()))
}

/// `raw` without the blanks around it, when it is exactly one complete value: one expression
/// with no syntax error, and nothing (a comment, a second value) beside it. Anything else is
/// [`EditError::InvalidValue`]: written into a file, it would join with the text after it.
/// Every edit that writes a value checks it with this.
pub fn check_value(raw: &str) -> Result<&str, EditError> {
    const PREFIX: &str = "$_= ";
    let invalid = |why: &str| Err(EditError::InvalidValue(why.to_string()));
    let text = raw.trim();
    if text.is_empty() {
        return invalid("there is no value");
    }
    let (root, errors) = Root::parse(&format!("{PREFIX}{text}"));
    let value = root.entries().next().and_then(|e| match e {
        Entry::VarDecl(d) => d.value(),
        _ => None,
    });
    let Some(value) = value else {
        return invalid(errors.first().map_or("this is not a value", |e| &e.message));
    };
    let end = value.text_range().end();
    // What follows the value: something the expression does not take.
    let rest = std::iter::successors(value.last_token(), SyntaxToken::next_token)
        .skip(1)
        .find(|t| t.kind() != SyntaxKind::WHITESPACE);
    let within = |e: &&SyntaxError| e.range.start() < end || rest.is_none();
    if let Some(e) = errors.iter().find(within) {
        return invalid(&e.message);
    }
    match rest {
        Some(t) if t.kind().is_trivia() => invalid("a comment can't be part of a value"),
        Some(t) => invalid(&format!("unexpected `{}` after the value", t.text())),
        // A property's `{…}` ends the value; as an expression more could follow it.
        None if text.starts_with('{') && value.kind() != SyntaxKind::BLOCK_EXPR => {
            invalid("nothing can follow a `{ }` block")
        }
        None => Ok(text),
    }
}

/// `node`, unless the parse can't be trusted to say where that value ends: it has a syntax error,
/// or is followed by a `.` (an unfinished `sel.`) or by a `=` or `:` (it took the name of the
/// next property or key), or its property list is never closed.
pub(crate) fn whole(node: &SyntaxNode) -> Result<&SyntaxNode, EditError> {
    let next = std::iter::successors(node.last_token(), SyntaxToken::next_token)
        .skip(1)
        .find(|t| !t.kind().is_trivia());
    let cut = next.is_some_and(|t| {
        matches!(
            t.kind(),
            SyntaxKind::DOT | SyntaxKind::EQ | SyntaxKind::COLON
        )
    });
    // In a list that is never closed, a `f(` may have taken the `)` meant for the list.
    let unclosed = node
        .ancestors()
        .find(|a| a.kind() == SyntaxKind::PROP_LIST)
        .is_some_and(|l| token_of(&l, &[SyntaxKind::R_PAREN]).is_none());
    if cut || unclosed || check_value(&node.text().to_string()).is_err() {
        return Err(EditError::BrokenValue);
    }
    Ok(node)
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The edit replacing the value `node` with `raw`: nothing when that is what is written. A blank
/// is added when `raw` would otherwise run into a word right after the value (`'a'cmd=…`).
pub(crate) fn replace_value(node: &SyntaxNode, raw: &str) -> Result<Vec<TextEdit>, EditError> {
    let raw = check_value(raw)?;
    if node.text() == raw {
        return Ok(Vec::new());
    }
    let r = whole(node)?.text_range();
    let blank = if raw.ends_with(is_word) && word_follows(node) {
        " "
    } else {
        ""
    };
    Ok(vec![TextEdit::new(
        r.start(),
        r.end(),
        format!("{raw}{blank}"),
    )])
}

/// Whether a word directly follows `node`.
fn word_follows(node: &SyntaxNode) -> bool {
    node.last_token()
        .and_then(|t| t.next_token())
        .is_some_and(|t| t.text().starts_with(is_word))
}

/// Set (or add) a property. See the module rules: an existing property keeps
/// its written name and only its value span changes; a missing one is added
/// under the canonical name, after the last property (before it when that one is unfinished).
pub fn set_property(
    entry: &impl HasProps,
    canonical: &str,
    value: NewValue,
) -> Result<Vec<TextEdit>, EditError> {
    let value = match value {
        NewValue::Raw(raw) => NewValue::Raw(check_value(&raw)?.to_string()),
        NewValue::Bare => NewValue::Bare,
    };
    match entry.prop(canonical) {
        Some(p) => set_existing(&p, value),
        None => Ok(add_property(entry, &canonical_prop(canonical), value)),
    }
}

fn set_existing(p: &Property, value: NewValue) -> Result<Vec<TextEdit>, EditError> {
    let node = p.syntax();
    let Some(name) = child_of_kind(node, SyntaxKind::PROP_NAME) else {
        return Ok(Vec::new());
    };
    let name_end = name.text_range().end();
    let assign = token_of(node, &[SyntaxKind::EQ, SyntaxKind::COLON]);
    let value_node = node.children().find(|c| {
        !matches!(
            c.kind(),
            SyntaxKind::PROP_NAME | SyntaxKind::ERROR | SyntaxKind::KEY_PATH
        )
    });
    if let (NewValue::Raw(text), Some(_), Some(v)) = (&value, &assign, &value_node) {
        // name=old -> name=new
        return replace_value(v, text);
    }
    // name=old, name{ block } -> up to the end of the value.
    let to = match &value_node {
        Some(v) => Some((whole(v)?.text_range().end(), word_follows(v))),
        None => None,
    };
    Ok(match (value, assign, to) {
        // name{ block } -> name=new; the block has no `=` to reuse
        (NewValue::Raw(text), _, Some((end, _))) => {
            vec![TextEdit::new(name_end, end, format!("={text}"))]
        }
        // name= (broken) -> name=new; never a second `=`
        (NewValue::Raw(text), Some(a), None) => {
            vec![TextEdit::insert_at(a.text_range().end(), text)]
        }
        // name -> name=new
        (NewValue::Raw(text), None, None) => {
            vec![TextEdit::insert_at(name_end, format!("={text}"))]
        }
        // name=old, name{ block } -> name, which must not run into a word after the value
        (NewValue::Bare, _, Some((end, word))) => {
            vec![TextEdit::new(name_end, end, if word { " " } else { "" })]
        }
        // name= (broken) -> name
        (NewValue::Bare, Some(a), None) => vec![TextEdit::new(name_end, a.text_range().end(), "")],
        (NewValue::Bare, None, None) => Vec::new(),
    })
}

fn add_property(entry: &impl HasProps, name: &str, value: NewValue) -> Vec<TextEdit> {
    let text = match value {
        NewValue::Bare => name.to_string(),
        NewValue::Raw(v) => format!("{name}={v}"),
    };
    let node = entry.syntax();
    let Some(list) = child_of_kind(node, SyntaxKind::PROP_LIST) else {
        // `separator` -> `separator(name=value)`
        return match node.first_token() {
            Some(head) => vec![TextEdit::insert_at(
                head.text_range().end(),
                format!("({text})"),
            )],
            None => Vec::new(),
        };
    };
    let last = list
        .children()
        .filter(|c| c.kind() == SyntaxKind::PROPERTY)
        .last();
    let Some(last) = last else {
        let at = token_of(&list, &[SyntaxKind::L_PAREN])
            .map_or(list.text_range().start(), |t| t.text_range().end());
        return vec![TextEdit::insert_at(at, text)];
    };
    let src = full_text(node);
    let open_end = token_of(&list, &[SyntaxKind::L_PAREN])
        .map_or(list.text_range().start(), |t| t.text_range().end());
    let last_end = last.text_range().end();
    // A half-typed last property (`image=`, `where=a &&`) would take what follows as its value.
    let prop = Property::cast(last.clone());
    let unfinished = prop.is_some_and(|p| match p.value() {
        PropValue::Bare => p.has_assign(),
        PropValue::Expr(v) | PropValue::Block(v) => whole(&v).is_err(),
    });
    let multiline = src[usize::from(open_end)..usize::from(last_end)].contains('\n');
    if !multiline {
        if unfinished {
            return vec![TextEdit::insert_at(
                last.text_range().start(),
                format!("{text} "),
            )];
        }
        return vec![TextEdit::insert_at(last_end, format!(" {text}"))];
    }
    let before = &src[..usize::from(last.text_range().start())];
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let indent: String = src[line_start..]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    // Reuse the file's line ending (the break before the last property's line).
    let nl = if src[..line_start].ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    if unfinished {
        return vec![TextEdit::insert_at(
            last.text_range().start(),
            format!("{text}{nl}{indent}"),
        )];
    }
    // A trailing `//` comment belongs to the last property's line: go after it.
    let after = usize::from(last_end);
    let line_end = src[after..].find('\n').map_or(src.len(), |i| after + i);
    let rest = src[after..line_end].trim_end_matches('\r');
    let at = if rest.trim_start().starts_with("//") {
        after + rest.len()
    } else {
        after
    };
    vec![TextEdit::insert_at(
        TextSize::try_from(at).expect("offset fits u32"),
        format!("{nl}{indent}{text}"),
    )]
}

/// Replace the value expression of a variable (`$x = old`) or image declaration (`@x = old`)
/// with `raw`, touching only the value's range. Empty when `raw` is the current value, when
/// the declaration has no value, and for any other entry.
pub fn set_decl_value(entry: &Entry, raw: &str) -> Result<Vec<TextEdit>, EditError> {
    let value = match entry {
        Entry::VarDecl(d) => d.value(),
        Entry::ImageDecl(d) => d.value(),
        _ => None,
    };
    match value {
        Some(v) => replace_value(&v, raw),
        None => Ok(Vec::new()),
    }
}

/// Rename a variable (`$x`), or the names of an image declaration to those in `new`
/// (`a, b`), touching only the names. What uses the old name stays as it is.
pub fn set_decl_name(entry: &Entry, new: &str) -> Result<Vec<TextEdit>, EditError> {
    let is_name = |n: &str| {
        let mut chars = n.chars();
        let start = chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_');
        start && chars.all(is_word)
    };
    let new: Vec<&str> = new.split(',').map(str::trim).collect();
    let new: Vec<&str> = new
        .iter()
        .map(|n| n.trim_start_matches(['$', '@']))
        .collect();
    if !new.iter().all(|n| is_name(n)) {
        let why = "a name has letters, digits and _, and starts with a letter";
        return Err(EditError::InvalidValue(why.into()));
    }
    let (range, same) = match entry {
        Entry::VarDecl(d) if new.len() == 1 => {
            let name = token_of(d.syntax(), &[SyntaxKind::IDENT]);
            (name.map(|t| t.text_range()), d.name() == new[0])
        }
        Entry::VarDecl(_) => {
            let why = "a variable has one name";
            return Err(EditError::InvalidValue(why.into()));
        }
        Entry::ImageDecl(d) => {
            let mut parts = d.syntax().children();
            let names = parts.find(|n| n.kind() == SyntaxKind::IMAGE_NAMES);
            let same = d.names() == new;
            (names.map(|n| trimmed_range(&n)), same)
        }
        _ => (None, true),
    };
    Ok(match range {
        Some(r) if !same => vec![TextEdit::new(r.start(), r.end(), new.join(", "))],
        _ => Vec::new(),
    })
}

/// The range of `node` without the spaces and comments around it.
fn trimmed_range(node: &SyntaxNode) -> TextRange {
    let tokens = node.children_with_tokens().filter_map(|e| e.into_token());
    let mut own = tokens.filter(|t| !t.kind().is_trivia());
    let first = own.next().map_or(node.text_range(), |t| t.text_range());
    own.last().map_or(first, |t| first.cover(t.text_range()))
}

/// Whether the entry `node` is only an entry with its `( )`: at the top level `menu {` and
/// `item {` are settings sections.
pub(crate) fn needs_list(node: &SyntaxNode) -> bool {
    node.kind() == SyntaxKind::MENU || child_of_kind(node, SyntaxKind::ITEM_BODY).is_some()
}

/// Remove every property matching `canonical` (alias-aware). Returns no edits
/// when none match. The empty `( )` goes too, unless the entry needs it.
pub fn remove_property(entry: &impl HasProps, canonical: &str) -> Vec<TextEdit> {
    let want = canonical_prop(canonical);
    let all = entry.props();
    let matched: Vec<&Property> = all.iter().filter(|p| p.canonical() == want).collect();
    if matched.is_empty() {
        return Vec::new();
    }
    let node = entry.syntax();
    let src = full_text(node);

    if let Some(list) = child_of_kind(node, SyntaxKind::PROP_LIST)
        && matched.len() == all.len()
        && !needs_list(node)
        && list_holds_only(&list, &matched)
    {
        // Nothing else lives in `( ... )`: drop the list, and the gap before it.
        let mut start = list.text_range().start();
        let mut prev = list.prev_sibling_or_token();
        while let Some(p) = prev {
            if p.kind() != SyntaxKind::WHITESPACE {
                break;
            }
            start = p.text_range().start();
            prev = p.prev_sibling_or_token();
        }
        let end = list.text_range().end();
        // The word of this entry and that of the next one stay two.
        let joins = src[..usize::from(start)].ends_with(is_word)
            && src[usize::from(end)..].starts_with(is_word);
        return vec![TextEdit::new(start, end, if joins { " " } else { "" })];
    }

    let mut ranges: Vec<(usize, usize)> = matched
        .iter()
        .map(|p| removal_range(&src, p.syntax().text_range()))
        .collect();
    ranges.sort_unstable();
    let mut merged: Vec<(usize, usize, bool)> = Vec::new();
    for (s, e) in ranges {
        match merged.last_mut() {
            Some(last) if s <= last.1 => {
                last.1 = last.1.max(e);
                last.2 = true;
            }
            _ => merged.push((s, e, false)),
        }
    }
    merged
        .into_iter()
        .map(|(s, mut e, joined)| {
            // A merged run that starts the list/line must also drop the gap after it.
            if joined && matches!(src[..s].chars().next_back(), Some('\n' | '(')) {
                e += src[e..]
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .count();
            }
            // The words on both sides stay two words (`a=x b='y'c=1` without `b`).
            let joins = src[..s].ends_with(is_word) && src[e..].starts_with(is_word);
            TextEdit::new(
                TextSize::try_from(s).unwrap(),
                TextSize::try_from(e).unwrap(),
                if joins { " " } else { "" },
            )
        })
        .collect()
}

fn list_holds_only(list: &SyntaxNode, matched: &[&Property]) -> bool {
    list.children_with_tokens().all(|el| match el.kind() {
        SyntaxKind::L_PAREN | SyntaxKind::R_PAREN | SyntaxKind::WHITESPACE => true,
        SyntaxKind::PROPERTY => el
            .as_node()
            .is_some_and(|n| matched.iter().any(|p| p.syntax() == n)),
        _ => false,
    })
}

/// Byte range to delete for one property.
fn removal_range(src: &str, range: TextRange) -> (usize, usize) {
    let (start, end) = (usize::from(range.start()), usize::from(range.end()));
    let is_blank = |c: char| c == ' ' || c == '\t' || c == '\r';
    let line_start = src[..start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = src[end..].find('\n').map_or(src.len(), |i| end + i);
    if src[line_start..start].chars().all(is_blank) && src[end..line_end].chars().all(is_blank) {
        // Alone on its line: take the whole line, newline included.
        return (line_start, (line_end + 1).min(src.len()));
    }
    let gap = src[..start]
        .chars()
        .rev()
        .take_while(|c| *c == ' ' || *c == '\t')
        .count();
    let before = src[..start - gap].chars().next_back();
    if matches!(before, Some('\n' | '(')) {
        // First on its line or in the list: drop the gap after it instead.
        let trail = src[end..]
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .count();
        (start, end + trail)
    } else {
        (start - gap, end)
    }
}

/// Which quote character delimits a string literal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuoteStyle {
    Single,
    Backtick,
    Double,
}

/// Quote `s` as an `.nss` string literal: with `preferred` when it can represent the text, otherwise fall
/// back to the first style that can (`'`, backtick, `"`).
pub fn string_literal_styled(s: &str, preferred: QuoteStyle) -> String {
    // `'` and backtick strings strip `/* */` and expand `%ENV%`: any `%` counts, as it does for
    // the evaluator and the form (which would read the string back as an expression).
    let interpolates = s.contains("/*") || s.contains('%');
    let fits = |q: QuoteStyle| match q {
        QuoteStyle::Single => !interpolates && !s.contains('\''),
        QuoteStyle::Backtick => !interpolates && !s.contains('`'),
        QuoteStyle::Double => true,
    };
    let style = [
        preferred,
        QuoteStyle::Single,
        QuoteStyle::Backtick,
        QuoteStyle::Double,
    ]
    .into_iter()
    .find(|q| fits(*q))
    .unwrap_or(QuoteStyle::Double);
    match style {
        QuoteStyle::Single => format!("'{}'", s.replace('@', "@@")),
        QuoteStyle::Backtick => format!("`{}`", s.replace('@', "@@")),
        // Double-quoted strings do not interpolate, so `@` stays as is.
        QuoteStyle::Double => double_quoted(s),
    }
}

/// `s` as a `"…"` literal, with everything such a string can't hold as it is escaped.
pub(crate) fn double_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\x{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The quote style most used for string values of `canonical` in the file
/// (aliases count). `Single` when there are none; ties favour `'`, then backtick.
pub fn preferred_quote(root: &Root, canonical: &str) -> QuoteStyle {
    let want = canonical_prop(canonical);
    let mut counts = [0usize; 3];
    for p in root
        .syntax()
        .descendants()
        .filter_map(Property::cast)
        .filter(|p| p.canonical() == want)
    {
        let Some(lit) = p
            .syntax()
            .children()
            .find(|c| c.kind() == SyntaxKind::LITERAL)
        else {
            continue;
        };
        match lit.first_token().map(|t| t.kind()) {
            Some(SyntaxKind::SQ_STRING) => counts[0] += 1,
            Some(SyntaxKind::BT_STRING) => counts[1] += 1,
            Some(SyntaxKind::DQ_STRING) => counts[2] += 1,
            _ => {}
        }
    }
    let mut best = 0;
    for i in 1..3 {
        if counts[i] > counts[best] {
            best = i;
        }
    }
    [QuoteStyle::Single, QuoteStyle::Backtick, QuoteStyle::Double][best]
}
