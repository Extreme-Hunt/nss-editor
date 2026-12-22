//! Where `theme` / `settings` keys are written in one file, and the edits that set, add or
//! remove them in place. Only the bytes of the change move: comments, indentation, spelling,
//! line breaks and the BOM stay as they are.

use crate::ast::{Assign, AstNode, Entry, Root, Section};
use crate::edit::{EditError, TextEdit, check_value, replace_value, whole};
use crate::edit_entries::{Container, delete_entry, indent_unit, insert_entry};
use crate::keys::{KeyField, canonical_key};
use nss_syntax::{SyntaxKind, SyntaxNode};

/// One assignment of a section key in a file.
#[derive(Debug, Clone)]
pub struct KeySite {
    /// The key as `canonical_key` names it.
    pub canonical: String,
    /// The key path as written, relative to the section: the enclosing blocks' keys and the
    /// assignment's own, joined with `.` (`item.text.normal-disabled`). Empty for a bare
    /// `theme = "modern"`.
    pub written: String,
    pub assign: Assign,
    pub value: Option<SyntaxNode>,
}

impl KeySite {
    /// The value's source text; empty when none is written (`size =`).
    pub fn value_text(&self) -> String {
        self.value
            .as_ref()
            .map(|v| v.text().to_string())
            .unwrap_or_default()
    }
}

/// The `KEY_PATH` of `node` as written, without trivia.
fn key_text(node: &SyntaxNode) -> String {
    node.children()
        .find(|c| c.kind() == SyntaxKind::KEY_PATH)
        .map(|k| {
            k.children_with_tokens()
                .filter_map(|e| e.into_token())
                .filter(|t| !t.kind().is_trivia())
                .map(|t| t.text().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// The full key path of a section or assignment, as written, from the file's top level: its
/// enclosing sections' keys, then its own. `None` when it does not sit in sections only (an
/// assignment in a menu body, say).
fn written_path(node: &SyntaxNode) -> Option<Vec<String>> {
    let mut keys = vec![key_text(node)];
    for anc in node.ancestors().skip(1) {
        match anc.kind() {
            SyntaxKind::BLOCK => {}
            SyntaxKind::SECTION => keys.push(key_text(&anc)),
            SyntaxKind::ROOT => break,
            _ => return None,
        }
    }
    keys.reverse();
    Some(
        keys.iter()
            .flat_map(|k| k.split('.'))
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// The written path below `section`, or `None` when `node` is not under it.
fn under_section(node: &SyntaxNode, section: &str) -> Option<Vec<String>> {
    let mut path = written_path(node)?;
    if !path.first()?.eq_ignore_ascii_case(section) {
        return None;
    }
    path.remove(0);
    Some(path)
}

fn lowercase(path: &[String]) -> Vec<String> {
    path.iter().map(|p| p.to_lowercase()).collect()
}

/// Every assignment of a `section` key in this file, in source order, whatever its form:
/// `section{ a{ b = 1 } }`, `section.a.b = 1`, `section{ a.b = 1 }`, and the bare
/// `theme = "modern"` (as `name`). Imports are not followed.
pub fn key_sites(root: &Root, section: &str) -> Vec<KeySite> {
    root.syntax()
        .descendants()
        .filter_map(Assign::cast)
        .filter_map(|assign| {
            let path = under_section(assign.syntax(), section)?;
            Some(KeySite {
                canonical: canonical_key(&lowercase(&path)),
                written: path.join("."),
                value: assign.value(),
                assign,
            })
        })
        .collect()
}

/// True when the assignment writes a blank before its `=`.
fn spaced(a: &Assign) -> Option<bool> {
    let eq = a
        .syntax()
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == SyntaxKind::EQ)?;
    Some(eq.prev_token().is_some_and(|t| t.kind().is_trivia()))
}

/// The `=` most of `assigns` use: `" = "` or `"="`; `None` when they have none.
fn majority_eq(assigns: impl Iterator<Item = Assign>) -> Option<&'static str> {
    let (mut tight, mut loose) = (0, 0);
    for s in assigns.filter_map(|a| spaced(&a)) {
        if s {
            loose += 1;
        } else {
            tight += 1;
        }
    }
    match (tight, loose) {
        (0, 0) => None,
        (t, l) if t > l => Some("="),
        _ => Some(" = "),
    }
}

/// The deepest block of `section` (top-level or dotted, `section.a{ }`) whose path is a proper
/// prefix of `key`; the last one in source order when several are as deep. Returns the block
/// and how many pieces of `key` it covers.
fn deepest_block(root: &Root, section: &str, key: &[String]) -> Option<(Section, usize)> {
    let mut best: Option<(Section, usize)> = None;
    for s in root.syntax().descendants().filter_map(Section::cast) {
        // A section the parser gave no block (mid-edit, or past its depth limit) holds nothing.
        if !s.syntax().children().any(|c| c.kind() == SyntaxKind::BLOCK) {
            continue;
        }
        let Some(path) = under_section(s.syntax(), section) else {
            continue;
        };
        let covered = path.len();
        if covered < key.len()
            && lowercase(&path) == key[..covered]
            && best.as_ref().is_none_or(|(_, n)| covered >= *n)
        {
            best = Some((s, covered));
        }
    }
    best
}

/// The index a new entry goes to at the end of `c`: before a last assignment or declaration that
/// is unfinished (`size =`), which would take the new entry's name as its value.
fn end_of(c: &Container) -> usize {
    let entries = c.entries();
    let value = match entries.last() {
        Some(Entry::Assign(a)) => a.value(),
        Some(Entry::VarDecl(d)) => d.value(),
        Some(Entry::ImageDecl(d)) => d.value(),
        _ => return entries.len(),
    };
    if value.is_some_and(|v| whole(&v).is_ok()) {
        entries.len()
    } else {
        entries.len() - 1
    }
}

/// Add `field` to `section` with the value `raw`; call it only when the key is not yet in this
/// file. The key goes, as the last entry, into the deepest block already on its path, spelled
/// as `write_as` minus what the block gives, and indented like that block's entries. With no
/// block of the section in the file, a `section{ … }` block is appended. `key = value` or
/// `key=value` follows the block's assignments, then the file's, else `key = value`. Fails when
/// `raw` is not a single value (see [`check_value`]).
pub fn set_key(
    root: &Root,
    section: &str,
    field: &KeyField,
    raw: &str,
) -> Result<Vec<TextEdit>, EditError> {
    let raw = check_value(raw)?;
    let key: Vec<String> = field.write_as.split('.').map(str::to_string).collect();
    let file_eq = majority_eq(root.syntax().descendants().filter_map(Assign::cast));
    let line = |rest: &[String], eq: Option<&str>| {
        format!("{}{}{raw}", rest.join("."), eq.or(file_eq).unwrap_or(" = "))
    };
    match deepest_block(root, section, &lowercase(&key)) {
        Some((block, covered)) => {
            let siblings = block.children().into_iter().filter_map(|e| match e {
                Entry::Assign(a) => Some(a),
                _ => None,
            });
            let src = line(&key[covered..], majority_eq(siblings));
            let c = Container::Section(block);
            insert_entry(&c, end_of(&c), &src)
        }
        None => {
            // Multi-line; `insert_entry` writes the file's line breaks.
            let text = root.syntax().text().to_string();
            let src = format!(
                "{section}{{\n{}{}\n}}",
                indent_unit(&text),
                line(&key, None)
            );
            let c = Container::Root(root.clone());
            insert_entry(&c, end_of(&c), &src)
        }
    }
}

/// Replace the value of an existing key with `raw`: only the value's bytes change. With no
/// value written (`size =`), `raw` goes after the `=`. Fails when `raw` is not a single value.
pub fn set_key_value(site: &KeySite, raw: &str) -> Result<Vec<TextEdit>, EditError> {
    if let Some(v) = &site.value {
        return replace_value(v, raw);
    }
    let raw = check_value(raw)?;
    let eq = site
        .assign
        .syntax()
        .children_with_tokens()
        .filter_map(|e| e.into_token())
        .find(|t| t.kind() == SyntaxKind::EQ);
    Ok(eq
        .map(|t| TextEdit {
            range: rowan::TextRange::empty(t.text_range().end()),
            insert: format!(" {raw}"),
        })
        .into_iter()
        .collect())
}

/// Remove the key's assignment: its whole line (with a trailing `//` comment) when it has the
/// line to itself, otherwise just the assignment.
pub fn remove_key(site: &KeySite) -> Vec<TextEdit> {
    delete_entry(&Entry::Assign(site.assign.clone()))
}
