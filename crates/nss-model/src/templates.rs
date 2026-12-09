//! Starter text for new entries and where in the file they go.

use crate::ast::{AstNode, Entry, Root, entry_at};
use crate::edit::{preferred_quote, string_literal_styled};
use crate::edit_entries::{Container, allowed_in};
use nss_syntax::SyntaxKind;
use rowan::TextSize;

/// The kinds of entry the editor can add.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewEntry {
    Item,
    Menu,
    Separator,
    Modify,
    Remove,
    Variable,
    Image,
}

impl NewEntry {
    /// The matching `Entry::kind_name`.
    pub fn kind_name(self) -> &'static str {
        match self {
            NewEntry::Item => "item",
            NewEntry::Menu => "menu",
            NewEntry::Separator => "separator",
            NewEntry::Modify => "modify",
            NewEntry::Remove => "remove",
            NewEntry::Variable => "variable",
            NewEntry::Image => "image",
        }
    }
}

/// `base`, `base2`, `base3`, ...: the first not in `taken` (compared case-insensitively).
fn unique(base: &str, taken: &[String]) -> String {
    let free = |n: &str| !taken.iter().any(|t| t.eq_ignore_ascii_case(n));
    if free(base) {
        return base.to_string();
    }
    (2..)
        .map(|i| format!("{base}{i}"))
        .find(|n| free(n))
        .expect("unbounded range")
}

/// Source text for a new entry of `kind`, with the file's preferred quote style for strings and
/// variable / image names not yet used in the file.
pub fn entry_template(kind: NewEntry, root: &Root) -> String {
    let quote = preferred_quote(root, "title");
    let s = |text: &str| string_literal_styled(text, quote);
    let entries = || {
        root.syntax()
            .descendants()
            .filter_map(|n| Entry::cast(n.clone()))
    };
    match kind {
        NewEntry::Item => format!("item(title={})", s("New item")),
        NewEntry::Menu => format!("menu(title={}) {{}}", s("New menu")),
        NewEntry::Separator => "separator".to_string(),
        NewEntry::Modify => format!("modify(find={} vis=normal)", s("")),
        NewEntry::Remove => format!("remove(find={})", s("")),
        NewEntry::Variable => {
            let taken: Vec<String> = entries()
                .filter_map(|e| match e {
                    Entry::VarDecl(v) => Some(v.name().trim_start_matches('$').to_string()),
                    _ => None,
                })
                .collect();
            format!("${} = {}", unique("new_var", &taken), s(""))
        }
        NewEntry::Image => {
            let taken: Vec<String> = entries()
                .flat_map(|e| match e {
                    Entry::ImageDecl(i) => i.names(),
                    _ => Vec::new(),
                })
                .collect();
            format!("@{} = \\uE115", unique("new_image", &taken))
        }
    }
}

/// Position of `entry` among `siblings`, by source range.
fn index_of(siblings: &[Entry], entry: &Entry) -> Option<usize> {
    siblings
        .iter()
        .position(|x| x.syntax().text_range() == entry.syntax().text_range())
}

/// The container `entry` sits directly in, when that is the root or a menu body, with its entries.
fn own_container(root: &Root, entry: &Entry) -> Option<(Container, Vec<Entry>)> {
    let parent = entry.syntax().parent()?;
    match parent.kind() {
        SyntaxKind::ROOT => Some((Container::Root(root.clone()), root.entries().collect())),
        SyntaxKind::MENU_BODY => match Entry::cast(parent.parent()?)? {
            Entry::Menu(m) => {
                let body = m.body();
                Some((Container::Menu(m), body))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Where a new entry of `kind` goes when `at` is the caret or selection: the container and the
/// index to pass to `insert_entry`.
///
/// A selected menu that can hold the kind takes it at the end of its body; otherwise it goes
/// right after the selected entry in its own container when that can hold it, otherwise right
/// after the entry's top-level ancestor. With no selection it goes at the end of the root.
pub fn insertion_point(root: &Root, at: Option<TextSize>, kind: NewEntry) -> (Container, usize) {
    let top: Vec<Entry> = root.entries().collect();
    let end_of_root = || (Container::Root(root.clone()), top.len());
    let Some(entry) = at.and_then(|o| entry_at(root, o)) else {
        return end_of_root();
    };
    let name = kind.kind_name();
    if let Entry::Menu(m) = &entry {
        let c = Container::Menu(m.clone());
        if allowed_in(name, &c) {
            let n = m.body().len();
            return (c, n);
        }
    }
    if let Some((c, siblings)) = own_container(root, &entry)
        && allowed_in(name, &c)
        && let Some(i) = index_of(&siblings, &entry)
    {
        return (c, i + 1);
    }
    let ancestor = entry
        .syntax()
        .ancestors()
        .filter_map(Entry::cast)
        .last()
        .and_then(|a| index_of(&top, &a));
    match ancestor {
        Some(i) => (Container::Root(root.clone()), i + 1),
        None => end_of_root(),
    }
}
