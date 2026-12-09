//! Whitespace-only formatter: the house style, as minimal edits.
//!
//! Only `WHITESPACE` tokens change, so comments, strings (multi-line SVG included) and every
//! other token keep their text byte for byte. The rules:
//!
//! 1. A line that starts with a token is indented by depth: one level per enclosing bracket,
//!    where brackets opened on one line count once (`foo([` indents its continuation lines by
//!    one level). A line starting with closers takes the depth outside them.
//! 2. Lines starting inside a multi-line string or block comment are part of that token and
//!    are never touched.
//! 3. Trailing whitespace goes; at most one blank line in a row (and before the first token);
//!    no blank line right after `{` (optionally followed by a comment on its line) or right
//!    before `}`.
//! 4. Inside a property list, each whitespace run within a line between the list's own
//!    elements (properties and comments, so a comment after a property too) becomes one space,
//!    or none after `(` (unless a comment follows) and before `)`. Spacing around `=` inside a
//!    property, and all spacing outside property lists (e.g. before a comment after an
//!    `import`), is kept.
//! 5. No line break is ever inserted, and none is removed except whole blank lines.
//! 6. Every kept line break keeps its bytes (`\n` or `\r\n`), so line endings and the presence
//!    of a final newline stay as they are. A leading BOM is kept.

use crate::edit::{TextEdit, diff_edit};
use nss_syntax::{SyntaxKind, SyntaxToken};
use rowan::TextSize;

/// The indent unit to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Indent {
    /// The file's own unit, from its indented token lines: a tab if any starts with one, else
    /// the smallest space run per level.
    #[default]
    Detect,
    Tabs,
    Spaces(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FormatOptions {
    pub indent: Indent,
}

/// Why a file was not formatted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// The file has syntax errors; formatting it could misplace text.
    ParseErrors { errors: usize },
    /// `Indent::Spaces(0)`.
    BadIndent,
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FormatError::ParseErrors { errors } => {
                let s = if *errors == 1 { "" } else { "s" };
                write!(f, "Fix {errors} error{s} before formatting")
            }
            FormatError::BadIndent => write!(f, "The indent must be at least one space"),
        }
    }
}

impl std::error::Error for FormatError {}

/// Edits (sorted, non-overlapping, one per whitespace run that changes) that bring `src` to
/// the house style. Empty when it already is; an error when `src` does not parse cleanly or
/// the indent is zero spaces.
pub fn format(src: &str, opts: &FormatOptions) -> Result<Vec<TextEdit>, FormatError> {
    let parse = nss_syntax::parse(src);
    let errors = parse.errors().len();
    if errors > 0 {
        return Err(FormatError::ParseErrors { errors });
    }
    let tokens: Vec<SyntaxToken> = parse
        .syntax()
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .collect();
    let levels = line_levels(&tokens);
    let unit = match opts.indent {
        Indent::Detect => detect_unit(&tokens, &levels),
        Indent::Tabs => "\t".to_string(),
        Indent::Spaces(0) => return Err(FormatError::BadIndent),
        Indent::Spaces(n) => " ".repeat(usize::from(n)),
    };
    let edits = (0..tokens.len())
        .filter(|&i| tokens[i].kind() == SyntaxKind::WHITESPACE)
        .filter_map(|i| whitespace_edit(&tokens, i, levels[i], &unit))
        .collect();
    Ok(edits)
}

/// For each whitespace token followed by a token, the indent level of the line that token would
/// start (0 for every other token).
fn line_levels(tokens: &[SyntaxToken]) -> Vec<usize> {
    let mut levels = vec![0; tokens.len()];
    let mut open: Vec<Open> = Vec::new();
    let mut line = 0usize;
    for (i, tok) in tokens.iter().enumerate() {
        let kind = tok.kind();
        if kind == SyntaxKind::WHITESPACE {
            if i + 1 < tokens.len() {
                levels[i] = line_level(tokens, i + 1, &open);
            }
        } else if let Some(close) = closer_of(kind) {
            let level = match open.last() {
                Some(top) if top.line == line => top.level,
                Some(top) => top.level + 1,
                None => 1,
            };
            open.push(Open { close, line, level });
        } else if open.last().is_some_and(|top| top.close == kind) {
            open.pop();
        }
        line += tok.text().bytes().filter(|b| *b == b'\n').count();
    }
    levels
}

/// The file's indent unit, judged only from lines that start with a token (not lines inside
/// strings or block comments) at level 1 or deeper: a tab if any starts with one, else the
/// smallest space run per level. A file with no such line gets four spaces, as
/// [`indent_unit`](crate::edit_entries::indent_unit) gives an unindented file.
fn detect_unit(tokens: &[SyntaxToken], levels: &[usize]) -> String {
    let mut per_level: Option<usize> = None;
    for (i, tok) in tokens.iter().enumerate() {
        let text = tok.text();
        if tok.kind() != SyntaxKind::WHITESPACE || levels[i] == 0 || i + 1 == tokens.len() {
            continue;
        }
        let Some(nl) = text.rfind('\n') else {
            continue;
        };
        let indent = &text[nl + 1..];
        if indent.starts_with('\t') {
            return "\t".to_string();
        }
        let spaces = indent.bytes().take_while(|b| *b == b' ').count();
        // An unindented line inside a block says nothing about the unit.
        if spaces > 0 {
            let unit = (spaces / levels[i]).max(1);
            per_level = Some(per_level.map_or(unit, |u| u.min(unit)));
        }
    }
    " ".repeat(per_level.unwrap_or(4))
}

/// A bracket still open: the kind that closes it, the line it is on, and the indent level of
/// lines inside it.
struct Open {
    close: SyntaxKind,
    line: usize,
    level: usize,
}

fn closer_of(kind: SyntaxKind) -> Option<SyntaxKind> {
    match kind {
        SyntaxKind::L_PAREN => Some(SyntaxKind::R_PAREN),
        SyntaxKind::L_BRACK => Some(SyntaxKind::R_BRACK),
        SyntaxKind::L_BRACE => Some(SyntaxKind::R_BRACE),
        _ => None,
    }
}

fn is_closer(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::R_PAREN | SyntaxKind::R_BRACK | SyntaxKind::R_BRACE
    )
}

fn is_comment(kind: SyntaxKind) -> bool {
    matches!(kind, SyntaxKind::LINE_COMMENT | SyntaxKind::BLOCK_COMMENT)
}

/// The line breaks (`\n` or `\r\n`, as written) of a whitespace run of spaces, tabs and breaks;
/// `None` for a run holding anything else (a lone `\r`, a BOM past the start), which is left as is.
fn line_breaks(text: &str) -> Option<Vec<&str>> {
    let mut breaks = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("\r\n") {
            breaks.push("\r\n");
            rest = after;
        } else if let Some(after) = rest.strip_prefix('\n') {
            breaks.push("\n");
            rest = after;
        } else {
            rest = rest.strip_prefix([' ', '\t'])?;
        }
    }
    Some(breaks)
}

/// The edit for whitespace token `tokens[i]`, if it changes.
fn whitespace_edit(tokens: &[SyntaxToken], i: usize, level: usize, unit: &str) -> Option<TextEdit> {
    let tok = &tokens[i];
    let mut start = tok.text_range().start();
    let mut old = tok.text();
    if start == TextSize::new(0)
        && let Some(rest) = old.strip_prefix('\u{FEFF}')
    {
        start += TextSize::of('\u{FEFF}');
        old = rest;
    }
    let breaks = line_breaks(old)?;
    let prev = i.checked_sub(1).map(|j| &tokens[j]);
    let next = tokens.get(i + 1);

    // At most one blank line: two breaks between tokens, one before the first token, one
    // right after `{` or before `}`.
    let max_breaks = match next {
        _ if prev.is_none() => 1,
        Some(next) if next.kind() == SyntaxKind::R_BRACE || after_open_brace(tokens, i) => 1,
        _ => 2,
    };
    let kept = breaks[..breaks.len().min(max_breaks)].concat();
    let new = match next {
        // End of file: trailing whitespace goes, line breaks stay.
        None => kept,
        Some(_) if !breaks.is_empty() || prev.is_none() => kept + &unit.repeat(level),
        // Within a line: only property lists are respaced.
        Some(next) => {
            let list = tok.parent().filter(|p| p.kind() == SyntaxKind::PROP_LIST)?;
            let in_list = |t: &SyntaxToken| t.parent().as_ref() == Some(&list);
            // `item( // note` keeps its space before the comment.
            let hugs_paren = prev.is_some_and(|p| {
                p.kind() == SyntaxKind::L_PAREN && in_list(p) && !is_comment(next.kind())
            }) || (next.kind() == SyntaxKind::R_PAREN && in_list(next));
            if hugs_paren { "" } else { " " }.to_string()
        }
    };
    let edit = diff_edit(old, &new)?;
    Some(TextEdit {
        range: edit.range + start,
        insert: edit.insert,
    })
}

/// True when the line before whitespace `tokens[i]` ends with `{`, maybe followed by a comment.
fn after_open_brace(tokens: &[SyntaxToken], i: usize) -> bool {
    let mut before = tokens[..i].iter().rev();
    let mut prev = before.next();
    if prev.is_some_and(|t| is_comment(t.kind())) {
        prev = before.next();
        if prev.is_some_and(|t| t.kind() == SyntaxKind::WHITESPACE && !t.text().contains('\n')) {
            prev = before.next();
        }
    }
    prev.is_some_and(|t| t.kind() == SyntaxKind::L_BRACE)
}

/// Indent level of the line starting at `tokens[first]`: the level inside the innermost bracket
/// still open once the closers leading the line are taken off.
fn line_level(tokens: &[SyntaxToken], first: usize, open: &[Open]) -> usize {
    let mut depth = open.len();
    for tok in &tokens[first..] {
        let kind = tok.kind();
        if kind == SyntaxKind::WHITESPACE && !tok.text().contains('\n') {
            continue;
        }
        if !is_closer(kind) || depth == 0 || open[depth - 1].close != kind {
            break;
        }
        depth -= 1;
    }
    depth.checked_sub(1).map_or(0, |d| open[d].level)
}
