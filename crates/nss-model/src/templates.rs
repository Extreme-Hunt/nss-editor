//! Starter text for new entries and where in the file they go.

use crate::ast::{AstNode, Entry, Root};
use crate::edit::{preferred_quote, string_literal_styled};
use crate::edit_entries::{Container, allowed_in};
use crate::locate::{container_holding, entry_at};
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
        NewEntry::Item => format!("item(title={})", s("New entry")),
        NewEntry::Menu => format!("menu(title={}) {{}}", s("New menu")),
        NewEntry::Separator => "separator".to_string(),
        NewEntry::Modify | NewEntry::Remove => rule_template(kind, "", root),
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

/// Source text for a new rule that finds `find`: a `remove`, or a `modify` that changes nothing yet.
pub fn rule_template(kind: NewEntry, find: &str, root: &Root) -> String {
    let find = string_literal_styled(find, preferred_quote(root, "title"));
    match kind {
        NewEntry::Remove => format!("remove(find={find})"),
        _ => format!("modify(find={find} vis=normal)"),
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
    if let Some((c, i)) = container_holding(&entry)
        && allowed_in(name, &c)
    {
        return (c, i + 1);
    }
    let ancestor = entry
        .syntax()
        .ancestors()
        .filter_map(Entry::cast)
        .last()
        .and_then(|a| container_holding(&a));
    match ancestor {
        Some((_, i)) => (Container::Root(root.clone()), i + 1),
        None => end_of_root(),
    }
}
