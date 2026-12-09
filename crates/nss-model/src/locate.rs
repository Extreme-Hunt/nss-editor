//! Finding entries and the containers they sit in: the one answer to "which entry is here" and
//! "where is it in its container", for the model, the preview and the editor alike.

use crate::ast::{AstNode, Entry, Menu, Root};
use crate::edit_entries::Container;
use nss_syntax::{SyntaxKind, SyntaxNode};
use rowan::TextSize;

/// The deepest entry with `start <= offset <= end` (end inclusive), so a caret just after an
/// entry still selects it. Where one sibling ends at `offset` and the next starts there, the
/// one starting at `offset` wins.
pub fn entry_at(root: &Root, offset: TextSize) -> Option<Entry> {
    let mut found = None;
    let mut node = root.syntax().clone();
    loop {
        let mut candidates = Vec::new();
        collect_entries(&node, &mut candidates);
        let hit = candidates
            .into_iter()
            .filter(|e| e.syntax().text_range().contains_inclusive(offset))
            .max_by_key(|e| e.syntax().text_range().start() == offset);
        let Some(hit) = hit else { return found };
        node = hit.syntax().clone();
        found = Some(hit);
    }
}

/// The entries directly below `node`, looking through non-entry nodes (bodies, blocks, values).
fn collect_entries(node: &SyntaxNode, out: &mut Vec<Entry>) {
    for child in node.children() {
        match Entry::cast(child.clone()) {
            Some(e) => out.push(e),
            None => collect_entries(&child, out),
        }
    }
}

/// The entry that starts exactly at `start`; unlike [`entry_at`], an offset inside an entry (or
/// at its end) finds nothing.
pub fn entry_starting_at(root: &Root, start: TextSize) -> Option<Entry> {
    entry_at(root, start).filter(|e| e.syntax().text_range().start() == start)
}

/// The container the entry starting at `entry_start` sits directly in, and its index there, as
/// `insert_entry` counts: inserting at that index puts a new entry right before it. `None` when
/// there is no such entry or it sits in neither the root nor a menu body (a section).
pub fn container_of(root: &Root, entry_start: TextSize) -> Option<(Container, usize)> {
    container_holding(&entry_starting_at(root, entry_start)?)
}

/// [`container_of`] for an entry already in hand.
pub fn container_holding(entry: &Entry) -> Option<(Container, usize)> {
    let parent = entry.syntax().parent()?;
    let container = match parent.kind() {
        SyntaxKind::ROOT => Container::Root(Root::cast(parent)?),
        SyntaxKind::MENU_BODY => Container::Menu(Menu::cast(parent.parent()?)?),
        _ => return None,
    };
    let range = entry.syntax().text_range();
    let index = container
        .entries()
        .iter()
        .position(|x| x.syntax().text_range() == range)?;
    Some((container, index))
}
