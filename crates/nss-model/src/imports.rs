//! Import lines and the edits that switch them on and off.
//!
//! An import is on when it is a real `import` entry and off when it is a `//` line comment alone
//! on its line whose text parses as exactly one clean `import` entry.

use crate::ast::{AstNode, Entry, Import, Root, full_text};
use crate::edit::TextEdit;
use crate::edit_entries::delete_entry;
use crate::locate::entry_at;
use crate::project::resolve_import;
use nss_syntax::SyntaxKind;
use rowan::{TextRange, TextSize};
use std::path::{Path, PathBuf};

/// One import of the file, enabled or commented out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportLine {
    /// The import entry when enabled, the `//` comment token when disabled.
    pub range: TextRange,
    /// The path without quotes (decoded when it is a plain string, else the expression as written).
    pub path: String,
    /// The path is a plain string, so it says which file is meant.
    pub literal: bool,
    pub enabled: bool,
    /// The import sits inside a menu body or block.
    pub partial: bool,
}

impl ImportLine {
    /// The file the import of `importing` means, on or off, as [`Project`](crate::project::Project)
    /// resolves it (it need not exist). `None` when the path is not a plain string.
    pub fn target(&self, importing: &Path) -> Option<PathBuf> {
        if !self.literal {
            return None;
        }
        resolve_import(importing.parent()?, &self.path)
    }
}

fn path_of(import: &Import) -> String {
    import.path_literal().unwrap_or_else(|| {
        import
            .syntax()
            .children()
            .find(|c| c.kind() != SyntaxKind::ERROR)
            .map(|c| c.text().to_string())
            .unwrap_or_default()
    })
}

fn is_blank(c: char) -> bool {
    c == ' ' || c == '\t'
}

fn offset(n: TextSize) -> usize {
    usize::from(n)
}

/// True when only blanks precede `pos` on its line.
fn alone_before(text: &str, pos: usize) -> bool {
    let ls = text[..pos].rfind('\n').map_or(0, |i| i + 1);
    text[ls..pos].chars().all(is_blank)
}

fn names_import(text: &str) -> bool {
    let mut words = text.as_bytes().windows("import".len());
    words.any(|word| word.eq_ignore_ascii_case(b"import"))
}

/// All imports in file order, including the ones commented out.
pub fn import_lines(root: &Root) -> Vec<ImportLine> {
    let text = full_text(root.syntax());
    let mut out = Vec::new();
    // Few files have any.
    if !names_import(&text) {
        return out;
    }
    for el in root.syntax().descendants_with_tokens() {
        if let Some(node) = el.as_node() {
            if let Some(Entry::Import(imp)) = Entry::cast(node.clone()) {
                out.push(ImportLine {
                    range: node.text_range(),
                    path: path_of(&imp),
                    literal: imp.path_literal().is_some(),
                    enabled: true,
                    partial: imp.is_partial(),
                });
            }
        } else if let Some(tok) = el.as_token()
            && tok.kind() == SyntaxKind::LINE_COMMENT
            && alone_before(&text, offset(tok.text_range().start()))
            && let Some(imp) = disabled_import(tok.text())
        {
            out.push(ImportLine {
                range: tok.text_range(),
                path: path_of(&imp),
                literal: imp.path_literal().is_some(),
                enabled: false,
                partial: tok
                    .parent()
                    .is_some_and(|p| matches!(p.kind(), SyntaxKind::BLOCK | SyntaxKind::MENU_BODY)),
            });
        }
    }
    out
}

/// The import a `//` comment hides, when its text is exactly one clean `import` entry.
fn disabled_import(comment: &str) -> Option<Import> {
    let body = comment.strip_prefix("//")?.trim();
    // Most comments are none, and parsing each one takes its time.
    if !names_import(body) {
        return None;
    }
    let (parsed, errors) = Root::parse(body);
    if !errors.is_empty() {
        return None;
    }
    let mut entries = parsed.entries();
    match (entries.next(), entries.next()) {
        (Some(Entry::Import(imp)), None) => Some(imp),
        _ => None,
    }
}

/// Edits that switch `line` on or off. Empty when it is already in that state or when the import
/// shares its line with other code.
pub fn set_import_enabled(root: &Root, line: &ImportLine, enabled: bool) -> Vec<TextEdit> {
    if line.enabled == enabled {
        return Vec::new();
    }
    let text = full_text(root.syntax());
    let start = offset(line.range.start());
    if !alone_before(&text, start) {
        return Vec::new();
    }
    if enabled {
        let Some(rest) = text.get(start..).and_then(|t| t.strip_prefix("//")) else {
            return Vec::new();
        };
        let len = 2 + usize::from(rest.starts_with(' '));
        return vec![TextEdit {
            range: TextRange::at(line.range.start(), TextSize::try_from(len).expect("small")),
            insert: String::new(),
        }];
    }
    let end = offset(line.range.end());
    let line_end = text[end..].find('\n').map_or(text.len(), |i| end + i);
    let rest = text[end..line_end].trim();
    if text[start..end].contains('\n') || !(rest.is_empty() || rest.starts_with("//")) {
        return Vec::new();
    }
    vec![TextEdit {
        range: TextRange::empty(line.range.start()),
        insert: "// ".to_string(),
    }]
}

/// Edits that take `line` out: the entry, or the comment with its line when it is off.
pub fn remove_import(root: &Root, line: &ImportLine) -> Vec<TextEdit> {
    if line.enabled {
        return entry_at(root, line.range.start())
            .filter(|e| matches!(e, Entry::Import(_)))
            .map_or_else(Vec::new, |e| delete_entry(&e));
    }
    // It is alone on its line, or it would be no import.
    let text = full_text(root.syntax());
    let start = text[..offset(line.range.start())]
        .rfind('\n')
        .map_or(0, |i| i + 1);
    let end = offset(line.range.end());
    let end = text[end..].find('\n').map_or(text.len(), |i| end + i + 1);
    let at = |i: usize| TextSize::try_from(i).expect("in the text");
    vec![TextEdit {
        range: TextRange::new(at(start), at(end)),
        insert: String::new(),
    }]
}
