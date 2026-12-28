//! Insert, delete and move whole entries as minimal text edits.
//!
//! Edits are against the original text. A move returns a delete and an insert
//! that never overlap; when they would start at the same offset they are merged
//! into one replacement, so `apply_edits` ordering never matters.

use crate::ast::{AstNode, Entry, Menu, Root, Section, child_of_kind, full_text};
use crate::edit::{EditError, TextEdit, needs_list};
use nss_syntax::{SyntaxKind, SyntaxNode};
use rowan::{TextRange, TextSize};

pub mod actions;

/// Where entries live: the file root, a menu body or a section block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Container {
    Root(Root),
    Menu(Menu),
    Section(Section),
}

impl Container {
    fn node(&self) -> &SyntaxNode {
        match self {
            Container::Root(r) => r.syntax(),
            Container::Menu(m) => m.syntax(),
            Container::Section(s) => s.syntax(),
        }
    }

    fn kind_name(&self) -> &'static str {
        match self {
            Container::Root(_) => "root",
            Container::Menu(_) => "menu",
            Container::Section(_) => "section",
        }
    }

    /// `None` for the root, else where the menu (or section) starts: how a drop target names
    /// its container.
    pub fn menu_start(&self) -> Option<TextSize> {
        match self {
            Container::Root(_) => None,
            Container::Menu(_) | Container::Section(_) => Some(self.node().text_range().start()),
        }
    }

    pub fn entries(&self) -> Vec<Entry> {
        match self {
            Container::Root(r) => r.entries().collect(),
            Container::Menu(m) => m.body(),
            Container::Section(s) => s.children(),
        }
    }
}

/// Whether `container` may hold an entry of `entry_kind` (an
/// `Entry::kind_name`). A menu body takes no sections, assignments or images;
/// a section block takes assignments and nested sections only.
pub fn allowed_in(entry_kind: &'static str, container: &Container) -> bool {
    match container {
        Container::Root(_) => true,
        Container::Menu(_) => !matches!(entry_kind, "section" | "assign" | "image" | "error"),
        Container::Section(_) => matches!(entry_kind, "section" | "assign"),
    }
}

/// True when both nodes belong to one tree (rowan nodes compare by identity).
fn same_tree(a: &SyntaxNode, b: &SyntaxNode) -> bool {
    a.ancestors().last() == b.ancestors().last()
}

/// `"\r\n"` if the first newline in the file is CRLF, otherwise `"\n"`.
pub fn newline_style(text: &str) -> &'static str {
    match text.find('\n') {
        Some(i) if text[..i].ends_with('\r') => "\r\n",
        _ => "\n",
    }
}

fn is_string(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::SQ_STRING | SyntaxKind::BT_STRING | SyntaxKind::DQ_STRING
    )
}

/// Byte ranges of string tokens under `node`, in order.
fn string_ranges(node: &SyntaxNode) -> Vec<(usize, usize)> {
    node.descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| is_string(t.kind()))
        .map(|t| range_of(t.text_range()))
        .collect()
}

/// True when a line starting at `offset` begins inside a string token.
fn starts_in_string(strings: &[(usize, usize)], offset: usize) -> bool {
    // The first string that ends after `offset`.
    let i = strings.partition_point(|&(_, e)| e <= offset);
    strings.get(i).is_some_and(|&(s, _)| s < offset)
}

/// `"\t"` if any line starts with a tab, else the smallest non-zero run of
/// leading spaces, else 4 spaces. Lines starting inside a multi-line string
/// literal and blank lines are ignored.
pub fn indent_unit(text: &str) -> String {
    let (root, _) = Root::parse(text);
    let strings = string_ranges(root.syntax());
    let mut min_spaces: Option<usize> = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        if line.trim().is_empty() || starts_in_string(&strings, start) {
            continue;
        }
        if line.starts_with('\t') {
            return "\t".to_string();
        }
        let spaces = line.chars().take_while(|c| *c == ' ').count();
        if spaces > 0 {
            min_spaces = Some(min_spaces.map_or(spaces, |m| m.min(spaces)));
        }
    }
    " ".repeat(min_spaces.unwrap_or(4))
}

fn range_of(r: TextRange) -> (usize, usize) {
    (usize::from(r.start()), usize::from(r.end()))
}

fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

/// Start of the line holding `pos`; a leading BOM is not part of the line.
fn line_start(text: &str, pos: usize) -> usize {
    let ls = text[..pos].rfind('\n').map_or(0, |i| i + 1);
    if ls == 0 && pos >= '\u{FEFF}'.len_utf8() && text.starts_with('\u{FEFF}') {
        '\u{FEFF}'.len_utf8()
    } else {
        ls
    }
}

/// The blank prefix of the line holding `pos`.
fn line_indent(text: &str, pos: usize) -> &str {
    let ls = line_start(text, pos);
    let n = text[ls..].chars().take_while(|c| is_blank(*c)).count();
    &text[ls..ls + n]
}

/// True when only blanks precede `pos` on its line.
fn is_line_leading(text: &str, pos: usize) -> bool {
    text[line_start(text, pos)..pos].chars().all(is_blank)
}

fn edit(range: (usize, usize), insert: String) -> TextEdit {
    let size = |n: usize| TextSize::try_from(n).expect("offset fits u32");
    TextEdit {
        range: TextRange::new(size(range.0), size(range.1)),
        insert,
    }
}

/// Start of the line where the comment block directly above `entry` (which leads its line)
/// begins; the entry's own line start when there is none. Whole-line `//` and `/* */` comments
/// count; a blank line, code, or a trailing comment on another entry's line ends the block.
fn attached_start(text: &str, entry: &SyntaxNode) -> usize {
    let mut cur = line_start(text, range_of(entry.text_range()).0);
    let before = entry.first_token().and_then(|t| t.prev_token());
    // Tokens, not text lines: a comment may hold `/*`, and a string's last line may start with
    // `//`.
    for t in std::iter::successors(before, |t| t.prev_token()) {
        match t.kind() {
            SyntaxKind::WHITESPACE if t.text().matches('\n').count() < 2 => {}
            SyntaxKind::LINE_COMMENT | SyntaxKind::BLOCK_COMMENT => {
                let start = range_of(t.text_range()).0;
                if is_line_leading(text, start) {
                    cur = line_start(text, start);
                }
            }
            _ => break,
        }
    }
    cur
}

/// Where and how a new entry goes: replace `range` with `lead + body + trail`,
/// where the body's lines are prefixed with `indent`.
#[derive(Default)]
struct InsertPlan {
    inline: bool,
    range: (usize, usize),
    lead: String,
    trail: String,
    indent: String,
}

fn plan_insert(c: &Container, index: usize, text: &str) -> Option<InsertPlan> {
    let nl = newline_style(text);
    let entries = c.entries();
    if let Some(next) = entries.get(index) {
        let s = range_of(next.syntax().text_range()).0;
        return Some(if is_line_leading(text, s) {
            // Keep a comment block directly above the entry glued to it.
            let at = attached_start(text, next.syntax());
            InsertPlan {
                range: (at, at),
                trail: nl.to_string(),
                indent: line_indent(text, s).to_string(),
                ..Default::default()
            }
        } else {
            // Shares its line with other tokens: insert inline.
            InsertPlan {
                inline: true,
                range: (s, s),
                trail: " ".to_string(),
                ..Default::default()
            }
        });
    }
    let last_indent = entries.last().and_then(|l| {
        let s = range_of(l.syntax().text_range()).0;
        is_line_leading(text, s).then(|| line_indent(text, s).to_string())
    });
    match c {
        Container::Root(_) => Some(InsertPlan {
            range: (text.len(), text.len()),
            lead: if text.is_empty() || text.ends_with('\n') {
                String::new()
            } else {
                nl.to_string()
            },
            trail: nl.to_string(),
            indent: last_indent.unwrap_or_default(),
            ..Default::default()
        }),
        Container::Menu(m) => {
            let body = m
                .syntax()
                .children()
                .find(|n| n.kind() == SyntaxKind::MENU_BODY)?;
            Some(close_plan(m.syntax(), &body, last_indent, text))
        }
        Container::Section(s) => {
            let block = s
                .syntax()
                .children()
                .find(|n| n.kind() == SyntaxKind::BLOCK)?;
            if let Some(last) = entries.last() {
                let (ls, le) = range_of(last.syntax().text_range());
                let line_end = text[le..].find('\n').map(|i| le + i);
                let rest = text[le..line_end.unwrap_or(text.len())].trim();
                if rest.is_empty() || rest.starts_with("//") {
                    // The last child ends its line: the new entry takes the next line, ahead
                    // of any comment lines that follow it.
                    let indent = last_indent.unwrap_or_else(|| {
                        let owner = range_of(s.syntax().text_range()).0;
                        format!("{}{}", line_indent(text, owner), indent_unit(text))
                    });
                    return Some(match line_end {
                        Some(e) => InsertPlan {
                            range: (e + 1, e + 1),
                            trail: nl.to_string(),
                            indent,
                            ..Default::default()
                        },
                        None => InsertPlan {
                            range: (text.len(), text.len()),
                            lead: nl.to_string(),
                            indent,
                            ..Default::default()
                        },
                    });
                }
                if !is_line_leading(text, ls) && rest.starts_with('}') {
                    // A one-line block (`theme{ a = 1 }`) stays on one line.
                    return Some(InsertPlan {
                        inline: true,
                        range: (le, le),
                        lead: " ".to_string(),
                        ..Default::default()
                    });
                }
            }
            Some(close_plan(s.syntax(), &block, last_indent, text))
        }
    }
}

/// Appending to `body` (the braced `MENU_BODY` or `BLOCK` of `owner`): on a line of its own
/// before the closing `}`, indented like the last entry (`last_indent`) or one unit deeper than
/// the owner's line.
fn close_plan(
    owner: &SyntaxNode,
    body: &SyntaxNode,
    last_indent: Option<String>,
    text: &str,
) -> InsertPlan {
    let nl = newline_style(text);
    let parent_indent = line_indent(text, range_of(owner.text_range()).0).to_string();
    let indent = last_indent.unwrap_or_else(|| format!("{parent_indent}{}", indent_unit(text)));
    let close = body
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == SyntaxKind::R_BRACE);
    let Some(close) = close else {
        // Unterminated body: append at its end.
        let end = range_of(body.text_range()).1;
        return InsertPlan {
            range: (end, end),
            lead: nl.to_string(),
            trail: String::new(),
            indent,
            ..Default::default()
        };
    };
    let rs = range_of(close.text_range()).0;
    if is_line_leading(text, rs) {
        InsertPlan {
            range: (line_start(text, rs), line_start(text, rs)),
            lead: String::new(),
            trail: nl.to_string(),
            indent,
            ..Default::default()
        }
    } else {
        // `}` shares a line with content: put it on its own line.
        let blanks = text[..rs]
            .chars()
            .rev()
            .take_while(|c| is_blank(*c))
            .count();
        InsertPlan {
            range: (rs - blanks, rs),
            lead: nl.to_string(),
            trail: format!("{nl}{parent_indent}"),
            indent,
            ..Default::default()
        }
    }
}

/// Insert `entry_src` (no leading indentation) so it becomes entry `index` of
/// the container; pass the entry count to append. A comment block directly
/// above the entry at `index` stays glued to that entry. Lines of `entry_src`
/// that start inside a multi-line string literal are not indented. A `//` comment may follow the
/// entry in `entry_src`; what comes after it then starts a new line.
///
/// Fails with `InvalidSource` unless `entry_src` is exactly one entry without syntax errors, and with
/// `NotAllowedHere` when the container cannot hold that kind of entry.
pub fn insert_entry(
    c: &Container,
    index: usize,
    entry_src: &str,
) -> Result<Vec<TextEdit>, EditError> {
    // One trailing newline is a line terminator, not an extra blank line.
    let entry_src = entry_src
        .strip_suffix("\r\n")
        .or_else(|| entry_src.strip_suffix('\n'))
        .unwrap_or(entry_src);
    let (parsed, errors) = Root::parse(entry_src);
    if !errors.is_empty() {
        return Err(EditError::InvalidSource);
    }
    let mut parsed_entries = parsed.entries();
    let (Some(parsed_entry), None) = (parsed_entries.next(), parsed_entries.next()) else {
        return Err(EditError::InvalidSource);
    };
    let kind = parsed_entry.kind_name();
    if kind == "error" {
        return Err(EditError::InvalidSource);
    }
    if !allowed_in(kind, c) {
        return Err(EditError::NotAllowedHere {
            entry: kind,
            container: c.kind_name(),
        });
    }
    let text = full_text(c.node());
    let Some(mut plan) = plan_insert(c, index, &text) else {
        return Ok(Vec::new());
    };
    let nl = newline_style(&text);
    let ends_in_comment = std::iter::successors(parsed.syntax().last_token(), |t| t.prev_token())
        .find(|t| t.kind() != SyntaxKind::WHITESPACE)
        .is_some_and(|t| t.kind() == SyntaxKind::LINE_COMMENT);
    if plan.inline && ends_in_comment {
        // The comment must not swallow what follows on the line.
        plan.trail = format!("{nl}{}", line_indent(&text, plan.range.0));
    }
    let strings = string_ranges(parsed.syntax());
    let mut offset = 0;
    let body = entry_src
        .split('\n')
        .map(|raw| {
            let start = offset;
            offset += raw.len() + 1;
            let l = raw.strip_suffix('\r').unwrap_or(raw);
            if l.is_empty() || starts_in_string(&strings, start) {
                l.to_string()
            } else {
                format!("{}{l}", plan.indent)
            }
        })
        .collect::<Vec<_>>()
        .join(nl);
    Ok(vec![edit(
        plan.range,
        format!("{}{body}{}", plan.lead, plan.trail),
    )])
}

/// A way to delete an entry: the range, whether it covers whole lines, and a
/// trailing comment it takes along.
struct DeletePlan {
    range: (usize, usize),
    whole_line: bool,
    comment: Option<String>,
}

/// Candidate deletions, preferred first. With `block`, a whole-line deletion
/// also covers the comment block attached above the entry.
fn delete_plans(e: &Entry, text: &str, block: bool) -> Vec<DeletePlan> {
    let (s, end) = range_of(e.syntax().text_range());
    let line_end = text[end..].find('\n').map_or(text.len(), |i| end + i);
    let rest = text[end..line_end].trim();
    if is_line_leading(text, s) && (rest.is_empty() || rest.starts_with("//")) {
        let start = if block {
            attached_start(text, e.syntax())
        } else {
            line_start(text, s)
        };
        return vec![DeletePlan {
            range: (start, (line_end + 1).min(text.len())),
            whole_line: true,
            comment: (!rest.is_empty()).then(|| rest.to_string()),
        }];
    }
    let mut plans = Vec::new();
    if text[end..].starts_with(is_blank) {
        plans.push((s, end + 1));
    }
    if text[..s].ends_with(is_blank) {
        plans.push((s - 1, end));
    }
    plans.push((s, end));
    plans
        .into_iter()
        .map(|range| DeletePlan {
            range,
            whole_line: false,
            comment: None,
        })
        .collect()
}

/// Remove an entry: its whole lines (with a trailing `//` comment) when it has
/// them to itself, otherwise the node and one adjacent space. Comments on the
/// lines above are untouched.
pub fn delete_entry(e: &Entry) -> Vec<TextEdit> {
    let text = full_text(e.syntax());
    let plan = delete_plans(e, &text, false).remove(0);
    vec![edit(plan.range, String::new())]
}

/// Where `e` lacks the `( )` it must have at the top level of a file (see [`needs_list`]).
fn missing_list(e: &Entry) -> Option<usize> {
    let node = e.syntax();
    let lacks = needs_list(node) && child_of_kind(node, SyntaxKind::PROP_LIST).is_none();
    let keyword = node.first_token().filter(|_| lacks)?;
    Some(range_of(keyword.text_range()).1)
}

/// Text from `from` to the end of the entry, re-indented for `indent`. Lines
/// starting inside a string literal are copied verbatim since changing them
/// changes the string value. Line breaks are rewritten to `nl`, except those
/// inside a string literal, which are part of its value. When `from` is before
/// the entry's first token it is a line start and that first line is
/// re-indented like the others. For the `top_level` of a file the entry gets the `( )` it may
/// do without in a menu.
fn reindented(
    e: &Entry,
    text: &str,
    from: usize,
    indent: &str,
    nl: &str,
    top_level: bool,
) -> String {
    let list_at = missing_list(e).filter(|_| top_level);
    let (s, end) = range_of(e.syntax().text_range());
    let strings = string_ranges(e.syntax());
    let old_indent = if is_line_leading(text, s) {
        line_indent(text, s)
    } else {
        ""
    };
    let mut out = String::new();
    let mut offset = from;
    for (i, line) in text[from..end].split_inclusive('\n').enumerate() {
        let start = offset;
        offset += line.len();
        // Split off the break; it is rewritten unless the next line starts in a string.
        let content = line
            .strip_suffix('\n')
            .map_or(line, |c| c.strip_suffix('\r').unwrap_or(c));
        let brk = &line[content.len()..];
        if starts_in_string(&strings, start) {
            out.push_str(content);
        } else {
            let stripped = if i == 0 && from == s {
                content
            } else {
                content.strip_prefix(old_indent).unwrap_or(content)
            };
            if !stripped.trim().is_empty() {
                out.push_str(indent);
            }
            out.push_str(stripped);
        }
        let content_end = start + content.len();
        if let Some(at) = list_at.filter(|at| (start..=content_end).contains(at)) {
            out.insert_str(out.len() - (content_end - at), "()");
        }
        out.push_str(if brk.is_empty() || starts_in_string(&strings, offset) {
            brk
        } else {
            nl
        });
    }
    out
}

fn overlaps(a: (usize, usize), b: (usize, usize)) -> bool {
    a.0 < b.1 && b.0 < a.1
}

/// The text to insert at `plan` for `e` (read from `src`, the text of `e`'s
/// tree) when the deletion `del` removes `e`. `target_text` is the file `target` is
/// in, where the plan was made for; its line ending is used for a split-off comment.
fn moved_text(
    e: &Entry,
    src: &str,
    del: &DeletePlan,
    plan: &InsertPlan,
    target: &Container,
    target_text: &str,
) -> String {
    let s = range_of(e.syntax().text_range()).0;
    let from = if del.whole_line { del.range.0 } else { s };
    let nl = newline_style(target_text);
    let top_level = matches!(target, Container::Root(_));
    let mut body = reindented(e, src, from, &plan.indent, nl, top_level);
    let mut trail = plan.trail.clone();
    if let Some(comment) = &del.comment {
        body.push(' ');
        body.push_str(comment);
    }
    if plan.inline && (del.comment.is_some() || from < line_start(src, s)) {
        // A `//` comment must not swallow what follows on the line.
        trail = format!("{nl}{}", line_indent(target_text, plan.range.0));
    }
    format!("{}{body}{trail}", plan.lead)
}

fn not_allowed(e: &Entry, target: &Container) -> EditError {
    EditError::NotAllowedHere {
        entry: e.kind_name(),
        container: target.kind_name(),
    }
}

/// Move `e` so it becomes entry `index` of `target` (counted in the original
/// text, so when `e` is in `target` its own slot counts). Returns no edits when
/// `target` is `e` or inside it, or when the slot is `e`'s own position or the
/// one right after it. Fails with `DifferentFiles` when `target` is in another
/// tree (use [`move_entry_between`]) and `NotAllowedHere` when the target
/// cannot hold `e`. The comment block attached above `e` and a trailing `//`
/// comment travel with it.
pub fn move_entry(e: &Entry, target: &Container, index: usize) -> Result<Vec<TextEdit>, EditError> {
    if !same_tree(e.syntax(), target.node()) {
        return Err(EditError::DifferentFiles);
    }
    if !allowed_in(e.kind_name(), target) {
        return Err(not_allowed(e, target));
    }
    if target.node().ancestors().any(|a| a == *e.syntax()) {
        return Ok(Vec::new());
    }
    let siblings = target.entries();
    if let Some(own) = siblings
        .iter()
        .position(|x| x.syntax().text_range() == e.syntax().text_range())
        && (own..=own + 1).contains(&index.min(siblings.len()))
    {
        return Ok(Vec::new());
    }
    let text = full_text(e.syntax());
    let Some(plan) = plan_insert(target, index, &text) else {
        return Ok(Vec::new());
    };
    for del in delete_plans(e, &text, true) {
        let insert = moved_text(e, &text, &del, &plan, target, &text);
        if plan.range.0 == plan.range.1 && plan.range.0 == del.range.0 {
            // Same start: one replacement keeps the result order-independent.
            return Ok(vec![edit(del.range, insert)]);
        }
        if !overlaps(plan.range, del.range) {
            return Ok(vec![
                edit(del.range, String::new()),
                edit(plan.range, insert),
            ]);
        }
    }
    Ok(Vec::new())
}

/// The edits for a move between two files: apply `source` to the entry's file
/// and `target` to the target's file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMove {
    pub source: Vec<TextEdit>,
    pub target: Vec<TextEdit>,
}

/// Move `e` into `target` in another file. Like [`move_entry`], the attached
/// comment block and a trailing `//` comment travel with the entry, and line
/// breaks outside string literals take the target file's style. Fails with
/// `SameFile` when both are in one tree. Returns an empty `FileMove` (no source
/// delete either) when the target slot cannot be planned.
pub fn move_entry_between(
    e: &Entry,
    target: &Container,
    index: usize,
) -> Result<FileMove, EditError> {
    if same_tree(e.syntax(), target.node()) {
        return Err(EditError::SameFile);
    }
    if !allowed_in(e.kind_name(), target) {
        return Err(not_allowed(e, target));
    }
    let src = full_text(e.syntax());
    let target_text = full_text(target.node());
    let Some(plan) = plan_insert(target, index, &target_text) else {
        return Ok(FileMove {
            source: Vec::new(),
            target: Vec::new(),
        });
    };
    let del = delete_plans(e, &src, true).remove(0);
    let insert = moved_text(e, &src, &del, &plan, target, &target_text);
    Ok(FileMove {
        source: vec![edit(del.range, String::new())],
        target: vec![edit(plan.range, insert)],
    })
}
