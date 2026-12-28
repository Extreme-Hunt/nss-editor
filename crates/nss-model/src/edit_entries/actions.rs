//! What the user does to a whole entry: duplicate, copy, cut, paste, and move one place up or
//! down.
//!
//! Every action is tried out on the text first. Unless the new parse has exactly the entries it
//! should have, and no new errors, it is refused: next to unfinished text an entry could
//! otherwise be swallowed by, or swallow, its neighbour.

use super::*;
use crate::ast::{image_name, tokens};
use crate::edit::{EditError, apply_edits};
use crate::literal::string_value;
use crate::locate::container_holding;
use nss_syntax::SyntaxToken;

/// Why an action was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionError {
    /// The entry, or the text around it, has a syntax error that leaves the result in doubt.
    Broken,
    /// It is the first entry of its container already.
    First,
    /// It is the last entry of its container already.
    Last,
    /// The pasted text is not a list of whole entries; why.
    NotEntries(String),
    /// The container cannot hold this kind of entry.
    NotAllowedHere {
        entry: &'static str,
        container: &'static str,
    },
    /// No other name was found for a copy of the variable or image of this name.
    NoFreeName(String),
}

impl std::fmt::Display for ActionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ActionError::Broken => EditError::BrokenValue.fmt(f),
            ActionError::First => write!(f, "it is already the first entry here"),
            ActionError::Last => write!(f, "it is already the last entry here"),
            ActionError::NotEntries(why) => {
                write!(f, "the clipboard does not hold whole entries ({why})")
            }
            ActionError::NotAllowedHere { entry, container } => {
                let article = if entry.starts_with(['a', 'e', 'i', 'o', 'u']) {
                    "an"
                } else {
                    "a"
                };
                write!(f, "{article} {entry} cannot go in a {container}")
            }
            ActionError::NoFreeName(name) => write!(f, "there is no free name for {name}"),
        }
    }
}

impl std::error::Error for ActionError {}

/// One place up or down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

/// The edits of an action and the entry to select afterwards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub edits: Vec<TextEdit>,
    /// Where the new or moved entry (the last one pasted) starts in the new text.
    pub entry: TextSize,
    /// Declarations renamed because their name was taken: old and new, with `$` or `@`.
    pub renamed: Vec<(String, String)>,
}

/// The entry's kind and its tokens without blanks and comments: what an edit elsewhere, or
/// another indentation, never changes.
type Shape = (&'static str, Vec<(SyntaxKind, String)>);

fn shape(e: &Entry) -> Shape {
    (e.kind_name(), tokens(e.syntax()))
}

fn shapes(entries: &[Entry]) -> Vec<Shape> {
    entries.iter().map(shape).collect()
}

/// The container `e` sits directly in and its index there. Unlike [`container_holding`], section
/// blocks count. Stray text inside an entry has none.
fn slot_of(e: &Entry) -> Result<(Container, usize), ActionError> {
    let in_section = || {
        let section = Section::cast(e.syntax().parent()?.parent()?)?;
        let container = Container::Section(section);
        let index = container
            .entries()
            .iter()
            .position(|x| x.syntax() == e.syntax())?;
        Some((container, index))
    };
    let slot = container_holding(e).or_else(in_section);
    slot.ok_or(ActionError::Broken)
}

/// Checks that `e` is complete by itself: its own text is one entry without errors. An entry
/// that is not can't be duplicated, copied, cut or moved.
pub fn check_whole(e: &Entry) -> Result<(), ActionError> {
    slot_of(e)?;
    let mut text = e.syntax().text().to_string();
    let mut own = shape(e);
    if let Some(at) = missing_list(e) {
        text.insert_str(at - range_of(e.syntax().text_range()).0, "()");
        let list = [(SyntaxKind::L_PAREN, "("), (SyntaxKind::R_PAREN, ")")];
        own.1.splice(1..1, list.map(|(k, t)| (k, t.to_string())));
    }
    let (root, errors) = Root::parse(&text);
    let alone: Vec<Entry> = root.entries().collect();
    let whole = errors.is_empty() && shapes(&alone) == [own];
    whole.then_some(()).ok_or(ActionError::Broken)
}

/// The container in `root` that is where `container` is in its own tree, when all entries
/// outside of it are the same in both.
fn counterpart(container: &Container, root: Root) -> Option<Container> {
    let mut path = Vec::new();
    let mut c = container.clone();
    while !matches!(c, Container::Root(_)) {
        let (outer, index) = slot_of(&Entry::cast(c.node().clone())?).ok()?;
        path.push((outer.clone(), index));
        c = outer;
    }
    let mut now = Container::Root(root);
    for (old, index) in path.iter().rev() {
        let (mut before, mut after) = (old.entries(), now.entries());
        if before.len() != after.len() {
            return None;
        }
        before.remove(*index);
        let inner = after.remove(*index);
        if shapes(&before) != shapes(&after) {
            return None;
        }
        now = match inner {
            Entry::Menu(m) => Container::Menu(m),
            Entry::Section(s) => Container::Section(s),
            _ => return None,
        };
    }
    Some(now)
}

/// Tries `edits` out: afterwards `container` must hold exactly `expected`, with nothing else in
/// the file changed. Returns where its entries then start.
fn try_out(
    container: &Container,
    edits: &[TextEdit],
    expected: &[Shape],
) -> Result<Vec<TextSize>, ActionError> {
    let old = full_text(container.node());
    let new = apply_edits(&old, edits).map_err(|_| ActionError::Broken)?;
    let (root, errors) = Root::parse(&new);
    let now = counterpart(container, root)
        .map(|c| c.entries())
        .filter(|now| shapes(now) == expected && errors.len() <= Root::parse(&old).1.len())
        .ok_or(ActionError::Broken)?;
    Ok(now
        .iter()
        .map(|e| e.syntax().text_range().start())
        .collect())
}

/// The lines of `e` with the comments that belong to it, up to the last line's end, when it has
/// them to itself: what a move takes along.
fn own_lines(e: &Entry, text: &str) -> Option<(usize, usize)> {
    let plan = delete_plans(e, text, true).remove(0);
    let (start, end) = plan.range;
    let lines = &text[start..end];
    let lines = lines.strip_suffix('\n').unwrap_or(lines);
    let len = lines.strip_suffix('\r').unwrap_or(lines).len();
    plan.whole_line.then_some((start, start + len))
}

/// The end of the line `e` ends on (before its line break), when only comments follow there.
fn line_end_after(e: &Entry, text: &str) -> Option<usize> {
    let next = e.syntax().last_token()?.next_token();
    for t in std::iter::successors(next, SyntaxToken::next_token) {
        match (t.kind(), t.text().find('\n')) {
            (SyntaxKind::WHITESPACE, Some(i)) => {
                let end = range_of(t.text_range()).0 + i;
                return Some(end - usize::from(text[..end].ends_with('\r')));
            }
            (SyntaxKind::WHITESPACE | SyntaxKind::LINE_COMMENT, _)
            | (SyntaxKind::BLOCK_COMMENT, None) => {}
            _ => return None,
        }
    }
    let end = text.len();
    Some(end - usize::from(text.ends_with('\r')))
}

/// Right after `e`: on the next line, or on the same one when it shares it with other entries.
/// A blank line that follows `e` stays below what is inserted.
fn plan_after(e: &Entry, text: &str) -> InsertPlan {
    let (start, end) = range_of(e.syntax().text_range());
    let indent = line_indent(text, start).to_string();
    match line_end_after(e, text).filter(|_| is_line_leading(text, start)) {
        Some(at) => InsertPlan {
            range: (at, at),
            lead: newline_style(text).to_string(),
            indent,
            ..Default::default()
        },
        None => InsertPlan {
            inline: true,
            range: (end, end),
            lead: " ".to_string(),
            indent,
            ..Default::default()
        },
    }
}

/// `e` as text of its own, for the clipboard: with the comments that belong to it, without the
/// indentation of its first line, in the file's newline style. A submenu gets its `( )`: without
/// them the text would be a settings section.
pub fn entry_text(e: &Entry) -> Result<String, ActionError> {
    check_whole(e)?;
    let text = full_text(e.syntax());
    let (start, end) = range_of(e.syntax().text_range());
    let (from, to) = own_lines(e, &text).unwrap_or((start, end));
    let body = reindented(e, &text, from, "", newline_style(&text), true);
    Ok(format!("{body}{}", text[end..to].trim_end()))
}

/// The edits that take `e` out, together with the comments that belong to it (those that
/// [`entry_text`] has).
pub fn cut_entry(e: &Entry) -> Result<Vec<TextEdit>, ActionError> {
    check_whole(e)?;
    let (container, index) = slot_of(e)?;
    let mut expected = shapes(&container.entries());
    expected.remove(index);
    let text = full_text(e.syntax());
    delete_plans(e, &text, true)
        .into_iter()
        .map(|plan| vec![edit(plan.range, String::new())])
        .find(|edits| try_out(&container, edits, &expected).is_ok())
        .ok_or(ActionError::Broken)
}

/// Whether `e` can move one place: not when it is broken or at that end of its container.
/// ([`shift_entry`] also refuses a move that would run into broken text.)
pub fn check_shift(e: &Entry, direction: Direction) -> Result<(), ActionError> {
    check_whole(e)?;
    let (container, index) = slot_of(e)?;
    match direction {
        Direction::Up if index == 0 => Err(ActionError::First),
        Direction::Down if index + 1 == container.entries().len() => Err(ActionError::Last),
        _ => Ok(()),
    }
}

/// Moves `e` one place within its container: it changes places with its neighbour. Each takes
/// its comments along; blank lines and other comments stay where they are, so moving back
/// restores the text.
pub fn shift_entry(e: &Entry, direction: Direction) -> Result<Action, ActionError> {
    check_shift(e, direction)?;
    let (container, index) = slot_of(e)?;
    let siblings = container.entries();
    let (other, slot) = match direction {
        Direction::Up => (index - 1, index - 1),
        Direction::Down => (index + 1, index + 2),
    };
    let mut expected = shapes(&siblings);
    expected.swap(index, other);
    let text = full_text(e.syntax());
    let neighbour = &siblings[other];
    let swap = |a: (usize, usize), b: (usize, usize)| {
        vec![
            edit(a, text[b.0..b.1].to_string()),
            edit(b, text[a.0..a.1].to_string()),
        ]
    };
    let swapped = match (own_lines(e, &text), own_lines(neighbour, &text)) {
        (Some(a), Some(b)) => Some(swap(a, b)),
        (None, None) => Some(swap(
            range_of(e.syntax().text_range()),
            range_of(neighbour.syntax().text_range()),
        )),
        // One has lines of its own, the other shares one: it needs new indentation.
        _ => None,
    };
    let moved = || move_entry(e, &container, slot).ok();
    swapped
        .into_iter()
        .chain(std::iter::once_with(moved).flatten())
        .find_map(|edits| {
            let starts = try_out(&container, &edits, &expected).ok()?;
            Some(Action {
                edits,
                entry: starts[other],
                renamed: Vec::new(),
            })
        })
        .ok_or(ActionError::Broken)
}

/// The name tokens of a variable or image declaration, each with the sigil and the name as it is
/// looked up; none for other entries.
fn declared_by(e: &Entry) -> Vec<(SyntaxToken, String)> {
    let name_tokens = |n: &SyntaxNode| -> Vec<SyntaxToken> {
        n.children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| t.kind() == SyntaxKind::IDENT || is_string(t.kind()))
            .collect()
    };
    let with_name = |t: SyntaxToken| {
        let name = name_of(e, t.kind(), t.text())?;
        Some((t, name))
    };
    match e {
        Entry::VarDecl(v) => name_tokens(v.syntax())
            .into_iter()
            .take(1)
            .filter_map(with_name)
            .collect(),
        Entry::ImageDecl(i) => i
            .syntax()
            .children()
            .filter(|c| c.kind() == SyntaxKind::IMAGE_NAMES)
            .flat_map(|c| name_tokens(&c))
            .filter_map(with_name)
            .collect(),
        _ => Vec::new(),
    }
}

/// The name, with its sigil, that the declaration `e` gives with the name token `text`.
fn name_of(e: &Entry, kind: SyntaxKind, text: &str) -> Option<String> {
    match e {
        Entry::ImageDecl(_) => image_name(kind, text).map(|name| format!("@{name}")),
        _ => Some(format!("${}", text.to_lowercase())),
    }
}

/// The names of the variables (`$name`) and images (`@name`) declared at the top level of a file.
pub fn declared_names(root: &Root) -> Vec<String> {
    names_of(root.entries())
}

fn names_of(entries: impl IntoIterator<Item = Entry>) -> Vec<String> {
    let names = entries.into_iter().flat_map(|e| declared_by(&e));
    names.map(|(_, name)| name).collect()
}

/// What declarations put into `container` must not be called: a name declared there already
/// would be defined twice. The file's top level shares its names with the `other_files`.
struct Taken {
    /// Declared in the same scope.
    here: Vec<String>,
    /// Declared anywhere: not used for a new name either.
    anywhere: Vec<String>,
}

impl Taken {
    fn new(container: &Container, other_files: &[String]) -> Taken {
        let mut here = names_of(container.entries());
        if matches!(container, Container::Root(_)) {
            here.extend_from_slice(other_files);
        }
        let file = container.node().ancestors().last();
        let nodes = file.into_iter().flat_map(|r| r.descendants());
        let mut anywhere = names_of(nodes.filter_map(Entry::cast));
        anywhere.extend_from_slice(other_files);
        Taken { here, anywhere }
    }

    /// The edits (against the entries' own text) giving each declaration among `entries` a free
    /// name where its own is taken: `x_2`, or `x_3` for `x_2`.
    fn rename(
        &mut self,
        entries: &[Entry],
        renamed: &mut Vec<(String, String)>,
    ) -> Result<Vec<TextEdit>, ActionError> {
        let mut edits = Vec::new();
        let declared = |e| {
            declared_by(e)
                .into_iter()
                .map(move |(t, name)| (e, t, name))
        };
        for (e, token, name) in entries.iter().flat_map(declared) {
            if !self.here.contains(&name) {
                self.here.push(name);
                continue;
            }
            let text = token.text();
            // A quoted image name keeps its quotes.
            let quote = if is_string(token.kind()) {
                &text[..1]
            } else {
                ""
            };
            let inner = &text[quote.len()..text.len() - quote.len()];
            let numbered = |(stem, n): &(&str, &str)| {
                let digits = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
                digits && !stem.is_empty()
            };
            let (inner, rest) = match quote {
                "" => (inner, ""),
                _ => inner.split_at(end_of_id(text)),
            };
            let stem = inner.rsplit_once('_').filter(numbered);
            let stem = stem.map_or(inner, |(stem, _)| stem);
            let used = |n: &String| self.here.contains(n) || self.anywhere.contains(n);
            // Quoted, what is written is not the name it makes.
            // Each number makes another name, so one of these is free.
            let most = self.here.len() + self.anywhere.len() + 2;
            let (text, free) = (2..=most)
                .map(|n| format!("{quote}{stem}_{n}{rest}{quote}"))
                .filter_map(|text| name_of(e, token.kind(), &text).map(|name| (text, name)))
                .find(|(_, free)| !used(free))
                .ok_or_else(|| ActionError::NoFreeName(name.clone()))?;
            edits.push(edit(range_of(token.text_range()), text));
            renamed.push((name, free.clone()));
            self.here.push(free);
        }
        Ok(edits)
    }
}

/// Where in the content of the string literal `text` its id ends: before the tab with the keys it
/// is chosen by, and before a comment there.
fn end_of_id(text: &str) -> usize {
    let (quote, inner) = (&text[..1], &text[1..text.len() - 1]);
    let value = |part: &str| string_value(&format!("{quote}{part}{quote}"));
    let whole = value(inner);
    let starts = inner.match_indices(['\t', '\u{8}', '\\', '/']);
    let mut starts = starts.map(|(at, _)| at);
    let is_end = |at: &usize| {
        let (head, tail) = inner.split_at(*at);
        let (Some(head), Some(tail)) = (value(head), value(tail)) else {
            return false;
        };
        // Not in the middle of an escape.
        (tail.is_empty() || tail.starts_with(['\t', '\u{8}']))
            && whole.as_deref() == Some(&*(head + &tail))
    };
    starts.find(is_end).unwrap_or(inner.len())
}

/// Puts a copy of `e` and its comments right after it. A variable or image gets a free name;
/// `other_files` are the names other files declare (see [`declared_names`]).
pub fn duplicate_entry(e: &Entry, other_files: &[String]) -> Result<Action, ActionError> {
    check_whole(e)?;
    let (container, index) = slot_of(e)?;
    let text = full_text(e.syntax());
    let plan = plan_after(e, &text);
    let lines = own_lines(e, &text);
    let (from, to) = lines.unwrap_or_else(|| range_of(e.syntax().text_range()));
    let mut renamed = Vec::new();
    let mut body = text[from..to].to_string();
    let renames =
        Taken::new(&container, other_files).rename(std::slice::from_ref(e), &mut renamed)?;
    // From the back: the names' offsets stay right.
    for r in renames.iter().rev() {
        let (start, end) = range_of(r.range);
        body.replace_range(start - from..end - from, &r.insert);
    }
    if lines.is_none() && !plan.inline {
        body.insert_str(0, &plan.indent);
    }
    let copy = if renames.is_empty() {
        vec![shape(e)]
    } else {
        shapes(&Root::parse(&body).0.entries().collect::<Vec<_>>())
    };
    let mut expected = shapes(&container.entries());
    expected.splice(index + 1..index + 1, copy);
    let edits = vec![edit(
        plan.range,
        format!("{}{body}{}", plan.lead, plan.trail),
    )];
    let starts = try_out(&container, &edits, &expected)?;
    Ok(Action {
        edits,
        entry: *starts.get(index + 1).ok_or(ActionError::Broken)?,
        renamed,
    })
}

/// `src` without the blank lines around it and with the line breaks `nl`, when it is a list of
/// whole entries.
fn whole_entries(src: &str, nl: &str) -> Result<(String, Root), ActionError> {
    let not = |why: &str| ActionError::NotEntries(why.to_string());
    let src = src.trim_start_matches('\u{FEFF}').trim_end();
    let first = src.len() - src.trim_start().len();
    let src = &src[line_start(src, first)..];
    let src = src.replace("\r\n", "\n").replace('\n', nl);
    let (root, errors) = Root::parse(&src);
    if let Some(e) = errors.first() {
        return Err(not(&e.message));
    }
    if root.entries().next().is_none() {
        return Err(not("there is no entry in it"));
    }
    Ok((src, root))
}

/// The indentation to take off `src`: that of its outermost entries. The first line may have lost
/// it when the text was selected by hand, so the line of a closing bracket counts too.
fn outer_indent<'s>(src: &'s str, root: &Root) -> &'s str {
    let strings = string_ranges(root.syntax());
    let mut lines = Vec::new();
    for e in root.entries() {
        let (start, end) = range_of(e.syntax().text_range());
        if is_line_leading(src, start) {
            lines.push(start);
        }
        // Where the last line of the entry starts with its closing bracket.
        let last = line_start(src, end);
        let closing = last + line_indent(src, end).len();
        if last > start
            && src[closing..].starts_with(['}', ')'])
            && !starts_in_string(&strings, last)
        {
            lines.push(closing);
        }
    }
    let of_line = |at: &usize| line_indent(src, *at);
    let cut_off = lines.first() == Some(&0) && lines.len() > 1;
    lines
        .iter()
        .skip(usize::from(cut_off))
        .map(of_line)
        .min_by_key(|i| i.len())
        .unwrap_or("")
}

/// `src` (whole entries) without its own indentation, its lines indented with `indent` and ended
/// as in `target`. Lines inside a string keep their blanks. Tabs become the target's spaces and
/// the other way round.
fn indented_for(src: &str, root: &Root, plan: &InsertPlan, target: &str) -> String {
    let strings = string_ranges(root.syntax());
    let outer = outer_indent(src, root);
    let mut offset = 0;
    let lines: Vec<(bool, &str)> = src
        .split('\n')
        .map(|raw| {
            let start = offset;
            offset += raw.len() + 1;
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            if starts_in_string(&strings, start) {
                return (false, line);
            }
            let same = line.bytes().zip(outer.bytes());
            (true, &line[same.take_while(|(a, b)| a == b).count()..])
        })
        .collect();
    let bare: Vec<&str> = lines.iter().map(|(_, l)| *l).collect();
    let (from, to) = (indent_unit(&bare.join("\n")), indent_unit(target));
    // Without any indentation in the target there is nothing to follow.
    let has_indent = !plan.indent.is_empty()
        || target
            .lines()
            .any(|l| l.starts_with(is_blank) && !l.trim().is_empty());
    let convert = has_indent && (from == "\t") != (to == "\t");
    let mut out = Vec::new();
    for (i, (code, line)) in lines.into_iter().enumerate() {
        if !code {
            out.push(line.to_string());
        } else if line.trim().is_empty() {
            out.push(String::new());
        } else {
            let mut rest = line;
            let mut blanks = String::new();
            if i > 0 || !plan.inline {
                blanks.push_str(&plan.indent);
            }
            while let Some(r) = rest.strip_prefix(from.as_str()).filter(|_| convert) {
                blanks.push_str(&to);
                rest = r;
            }
            out.push(format!("{blanks}{rest}"));
        }
    }
    out.join(newline_style(target))
}

/// Whether `container` takes an entry of `kind`: [`allowed_in`], and imports in a section, where
/// the syntax has them too (one cut there can be pasted back).
fn takes(container: &Container, kind: &'static str) -> bool {
    allowed_in(kind, container) || (kind == "import" && matches!(container, Container::Section(_)))
}

/// Pastes the entries in `src` right after `at`, into it when it is an empty menu, or at the end
/// of the file without one. They take the file's indentation and newlines; declarations whose
/// name is taken get a free one (see [`duplicate_entry`]).
pub fn paste_entries(
    root: &Root,
    at: Option<&Entry>,
    src: &str,
    other_files: &[String],
) -> Result<Action, ActionError> {
    let text = full_text(root.syntax());
    let (mut src, mut pasted) = whole_entries(src, newline_style(&text))?;
    let (container, index, plan) = match at {
        Some(Entry::Menu(m)) if m.body().is_empty() => {
            let c = Container::Menu(m.clone());
            let plan = plan_insert(&c, 0, &text).ok_or(ActionError::Broken)?;
            (c, 0, plan)
        }
        Some(e) => {
            let (c, i) = slot_of(e)?;
            (c, i + 1, plan_after(e, &text))
        }
        None => {
            let c = Container::Root(root.clone());
            let end = c.entries().len();
            let plan = plan_insert(&c, end, &text).ok_or(ActionError::Broken)?;
            (c, end, plan)
        }
    };
    let entries: Vec<Entry> = pasted.entries().collect();
    if let Some(e) = entries.iter().find(|e| !takes(&container, e.kind_name())) {
        return Err(ActionError::NotAllowedHere {
            entry: e.kind_name(),
            container: container.kind_name(),
        });
    }
    let mut renamed = Vec::new();
    let renames = Taken::new(&container, other_files).rename(&entries, &mut renamed)?;
    if !renames.is_empty() {
        src = apply_edits(&src, &renames).map_err(|_| ActionError::Broken)?;
        pasted = Root::parse(&src).0;
    }
    let entries: Vec<Entry> = pasted.entries().collect();
    let mut trail = plan.trail.clone();
    let last = src.rfind('\n').map_or(0, |i| i + 1);
    if plan.inline
        && pasted
            .syntax()
            .descendants_with_tokens()
            .any(|t| t.kind() == SyntaxKind::LINE_COMMENT && range_of(t.text_range()).0 >= last)
    {
        // The comment must not swallow what follows on the line.
        trail = format!("{}{}", newline_style(&text), plan.indent);
    }
    let body = indented_for(&src, &pasted, &plan, &text);
    let mut expected = shapes(&container.entries());
    expected.splice(index..index, shapes(&entries));
    let edits = vec![edit(plan.range, format!("{}{body}{trail}", plan.lead))];
    let starts = try_out(&container, &edits, &expected)?;
    Ok(Action {
        edits,
        entry: starts[index + entries.len() - 1],
        renamed,
    })
}
