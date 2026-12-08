//! Insert, delete and move whole entries as minimal text edits.
//!
//! Edits are against the original text. A move returns a delete and an insert
//! that never overlap; when they would start at the same offset they are merged
//! into one replacement, so `apply_edits` ordering never matters.

use crate::ast::{AstNode, Entry, Menu, Root};
use crate::edit::TextEdit;
use nss_syntax::{SyntaxKind, SyntaxNode};
use rowan::{TextRange, TextSize};

/// Where entries live: the file root or a menu body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Container {
    Root(Root),
    Menu(Menu),
}

impl Container {
    fn node(&self) -> &SyntaxNode {
        match self {
            Container::Root(r) => r.syntax(),
            Container::Menu(m) => m.syntax(),
        }
    }

    fn entries(&self) -> Vec<Entry> {
        match self {
            Container::Root(r) => r.entries().collect(),
            Container::Menu(m) => m.body(),
        }
    }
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

/// Byte ranges of string tokens under `node`.
fn string_ranges(node: &SyntaxNode) -> Vec<(usize, usize)> {
    node.descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .filter(|t| is_string(t.kind()))
        .map(|t| range_of(t.text_range()))
        .collect()
}

/// True when a line starting at `offset` begins inside a string token.
fn starts_in_string(strings: &[(usize, usize)], offset: usize) -> bool {
    strings.iter().any(|&(s, e)| s < offset && offset < e)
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

fn full_text(node: &SyntaxNode) -> String {
    node.ancestors()
        .last()
        .unwrap_or_else(|| node.clone())
        .text()
        .to_string()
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

/// Start of the line where the comment block directly above the entry line
/// at `entry_start` begins (the entry's own line start when there is none).
/// Whole-line `//` lines and whole-line `/* */` blocks count; a blank line,
/// code, or a trailing comment on another entry's line ends the block.
fn attached_start(text: &str, entry_start: usize) -> usize {
    let mut cur = line_start(text, entry_start);
    let floor = if text.starts_with('\u{FEFF}') { 3 } else { 0 };
    while cur > floor {
        let prev = line_start(text, cur - 1);
        if prev >= cur {
            break;
        }
        let line = text[prev..cur - 1].trim();
        if line.starts_with("//") {
            cur = prev;
        } else if line.ends_with("*/") {
            let end = prev + text[prev..cur - 1].trim_end().len();
            match text[..end].rfind("/*") {
                Some(open) if is_line_leading(text, open) => cur = line_start(text, open),
                _ => break,
            }
        } else {
            break;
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
            let at = attached_start(text, s);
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
            let menu_start = range_of(m.syntax().text_range()).0;
            let parent_indent = line_indent(text, menu_start).to_string();
            let indent =
                last_indent.unwrap_or_else(|| format!("{parent_indent}{}", indent_unit(text)));
            let close = body
                .children_with_tokens()
                .filter_map(|e| e.into_token())
                .find(|t| t.kind() == SyntaxKind::R_BRACE);
            let Some(close) = close else {
                // Unterminated body: append at its end.
                let end = range_of(body.text_range()).1;
                return Some(InsertPlan {
                    range: (end, end),
                    lead: nl.to_string(),
                    trail: String::new(),
                    indent,
                    ..Default::default()
                });
            };
            let rs = range_of(close.text_range()).0;
            Some(if is_line_leading(text, rs) {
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
            })
        }
    }
}

/// Insert `entry_src` (no leading indentation) so it becomes entry `index` of
/// the container; pass the entry count to append. A comment block directly
/// above the entry at `index` stays glued to that entry. Lines of `entry_src`
/// that start inside a multi-line string literal are not indented.
pub fn insert_entry(c: &Container, index: usize, entry_src: &str) -> Vec<TextEdit> {
    let text = full_text(c.node());
    let Some(plan) = plan_insert(c, index, &text) else {
        return Vec::new();
    };
    let nl = newline_style(&text);
    // One trailing newline is a line terminator, not an extra blank line.
    let entry_src = entry_src
        .strip_suffix("\r\n")
        .or_else(|| entry_src.strip_suffix('\n'))
        .unwrap_or(entry_src);
    let strings = string_ranges(Root::parse(entry_src).0.syntax());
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
    vec![edit(
        plan.range,
        format!("{}{body}{}", plan.lead, plan.trail),
    )]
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
            attached_start(text, s)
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

/// Text from `from` to the end of the entry, re-indented for `indent`. Lines
/// starting inside a string literal are copied verbatim since changing them
/// changes the string value. When `from` is before the entry's first token it
/// is a line start and that first line is re-indented like the others.
fn reindented(e: &Entry, text: &str, from: usize, indent: &str) -> String {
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
        if starts_in_string(&strings, start) {
            out.push_str(line);
            continue;
        }
        let stripped = if i == 0 && from == s {
            line
        } else {
            line.strip_prefix(old_indent).unwrap_or(line)
        };
        if !stripped.trim().is_empty() {
            out.push_str(indent);
        }
        out.push_str(stripped);
    }
    out
}

fn overlaps(a: (usize, usize), b: (usize, usize)) -> bool {
    a.0 < b.1 && b.0 < a.1
}

/// Move `e` so it becomes entry `index` of `target` (counted in the original
/// text, so when `e` is in `target` its own slot counts). Returns no edits when
/// `target` is `e` or inside it, or when the slot is `e`'s own position or the
/// one right after it, or when `target` is in another file (a tree with different text).
/// The comment block attached above `e` and a trailing
/// `//` comment travel with it.
pub fn move_entry(e: &Entry, target: &Container, index: usize) -> Vec<TextEdit> {
    if target.node().ancestors().any(|a| a == *e.syntax()) {
        return Vec::new();
    }
    let siblings = target.entries();
    if let Some(own) = siblings
        .iter()
        .position(|x| x.syntax().text_range() == e.syntax().text_range())
        && (own..=own + 1).contains(&index.min(siblings.len()))
    {
        return Vec::new();
    }
    let text = full_text(e.syntax());
    // Cross-file moves would apply one file's offsets to another file's text; they need a
    // future two-file API (delete in one source, insert in the other), so plan nothing.
    // Trees count as one file when their text is identical.
    if full_text(target.node()) != text {
        return Vec::new();
    }
    let Some(plan) = plan_insert(target, index, &text) else {
        return Vec::new();
    };
    let s = range_of(e.syntax().text_range()).0;
    for del in delete_plans(e, &text, true) {
        let from = if del.whole_line { del.range.0 } else { s };
        let mut body = reindented(e, &text, from, &plan.indent);
        let mut trail = plan.trail.clone();
        if let Some(comment) = &del.comment {
            body.push(' ');
            body.push_str(comment);
        }
        if plan.inline && (del.comment.is_some() || from < line_start(&text, s)) {
            // A `//` comment must not swallow what follows on the line.
            trail = format!(
                "{}{}",
                newline_style(&text),
                line_indent(&text, plan.range.0)
            );
        }
        let insert = edit(plan.range, format!("{}{body}{trail}", plan.lead));
        if plan.range.0 == plan.range.1 && plan.range.0 == del.range.0 {
            // Same start: one replacement keeps the result order-independent.
            return vec![edit(del.range, insert.insert)];
        }
        if !overlaps(plan.range, del.range) {
            return vec![edit(del.range, String::new()), insert];
        }
    }
    Vec::new()
}
