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
//! 3. Trailing whitespace goes; at most one blank line in a row; no blank line right after `{`
//!    (optionally followed by a comment on its line) or right before `}`.
//! 4. Inside a property list, whitespace within a line becomes one space, or none after `(` and
//!    before `)`. Spacing elsewhere (around `=`, before a trailing comment) is kept.
//! 5. No line break is ever inserted, and none is removed except whole blank lines.
//! 6. Every kept line break keeps its bytes (`\n` or `\r\n`), so line endings and the presence
//!    of a final newline stay as they are. A leading BOM is kept.

use crate::edit::{TextEdit, diff_edit};
use crate::edit_entries::indent_unit;
use nss_syntax::{SyntaxKind, SyntaxToken};
use rowan::TextSize;

/// The indent unit to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Indent {
    /// The file's own unit: a tab if any line starts with one, else its smallest space run.
    #[default]
    Detect,
    Tabs,
    Spaces(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FormatOptions {
    pub indent: Indent,
}

/// The file has syntax errors; formatting it could misplace text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormatError {
    pub errors: usize,
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = if self.errors == 1 { "" } else { "s" };
        write!(f, "Fix {} error{s} before formatting", self.errors)
    }
}

impl std::error::Error for FormatError {}

/// Edits (sorted, non-overlapping, one per whitespace run that changes) that bring `src` to
/// the house style. Empty when it already is; an error when `src` does not parse cleanly.
pub fn format(src: &str, opts: &FormatOptions) -> Result<Vec<TextEdit>, FormatError> {
    let parse = nss_syntax::parse(src);
    let errors = parse.errors().len();
    if errors > 0 {
        return Err(FormatError { errors });
    }
    let unit = match opts.indent {
        Indent::Detect => indent_unit(src),
        Indent::Tabs => "\t".to_string(),
        Indent::Spaces(n) => " ".repeat(usize::from(n)),
    };
    let tokens: Vec<SyntaxToken> = parse
        .syntax()
        .descendants_with_tokens()
        .filter_map(|e| e.into_token())
        .collect();

    let mut edits = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    let mut line = 0usize;
    for (i, tok) in tokens.iter().enumerate() {
        let kind = tok.kind();
        if kind == SyntaxKind::WHITESPACE {
            if let Some(edit) = whitespace_edit(&tokens, i, &open, &unit) {
                edits.push(edit);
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
    Ok(edits)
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
fn whitespace_edit(
    tokens: &[SyntaxToken],
    i: usize,
    open: &[Open],
    unit: &str,
) -> Option<TextEdit> {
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

    let new = match next {
        // End of file: trailing whitespace goes, line breaks stay (at most one blank line).
        None => breaks[..breaks.len().min(2)].concat(),
        Some(next) if !breaks.is_empty() || prev.is_none() => {
            let max = if next.kind() == SyntaxKind::R_BRACE || after_open_brace(tokens, i) {
                1
            } else {
                2
            };
            let mut new = breaks[..breaks.len().min(max)].concat();
            for _ in 0..line_level(tokens, i + 1, open) {
                new.push_str(unit);
            }
            new
        }
        // Within a line: only property lists are respaced.
        Some(next) => {
            let list = tok.parent().filter(|p| p.kind() == SyntaxKind::PROP_LIST)?;
            let in_list = |t: &SyntaxToken| t.parent().as_ref() == Some(&list);
            let hugs_paren = prev.is_some_and(|p| p.kind() == SyntaxKind::L_PAREN && in_list(p))
                || (next.kind() == SyntaxKind::R_PAREN && in_list(next));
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
