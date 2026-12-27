//! Outline trees for the editor's left panel: one per file, and one for the
//! whole project with imports spliced in where they are written.

use crate::ast::{Entry, PropValue, Root};
use crate::flatten::{Resolver, Scope, project_resolver, walk_tree};
use crate::literal::{LiteralValue, literal_value};
use crate::project::Project;
use rowan::TextRange;
use std::cell::RefCell;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutlineKind {
    Item,
    Menu,
    Separator,
    Modify,
    Remove,
    Section,
    Assign,
    Variable,
    Image,
    Import,
    Error,
}

#[derive(Debug, Clone)]
pub struct OutlineNode {
    pub kind: OutlineKind,
    pub label: String,
    pub file: PathBuf,
    /// The entry's syntax range, without attached comments.
    pub range: TextRange,
    pub children: Vec<OutlineNode>,
    /// The labels of the menus around it, outermost first; only in the lists of a
    /// [`ProjectOutline`] that say so.
    pub within: Vec<String>,
}

/// The project outline, grouped by what the user is looking for.
#[derive(Debug, Clone, Default)]
pub struct ProjectOutline {
    /// Menus, items and separators, in import order.
    pub menus: Vec<OutlineNode>,
    /// `modify` and `remove` rules, in reading order: also those inside menus, with the names of
    /// these. The same goes for the variables and images.
    pub rules: Vec<OutlineNode>,
    pub variables: Vec<OutlineNode>,
    pub images: Vec<OutlineNode>,
    /// `theme` sections and assignments.
    pub theme: Vec<OutlineNode>,
    /// `settings` sections and assignments.
    pub settings: Vec<OutlineNode>,
}

const MAX_LABEL_CHARS: usize = 60;

/// Outline of one file. Imports are shown as nodes, not followed.
pub fn file_outline(path: &Path, root: &Root) -> Vec<OutlineNode> {
    build(path, root, &mut |_, _| None)
        .into_iter()
        .map(|(node, _)| node)
        .collect()
}

/// Outline of everything reachable from `shell.nss`, using the project's
/// in-memory text. An import splices the target's nodes in its place, as
/// children of the enclosing menu or section when it sits inside one.
/// Imports that are not followed (missing, unresolved, language files), stray
/// syntax errors and sections other than `theme` and `settings` are omitted;
/// `file_outline` shows them.
pub fn project_outline(project: &Project) -> ProjectOutline {
    let start = project.root.join("shell.nss");
    let Some(shell) = project.file(&start) else {
        return ProjectOutline::default();
    };
    let nodes = build(
        &shell.path,
        &Root::parse(&shell.text).0,
        &mut project_resolver(project),
    );
    let mut out = ProjectOutline::default();
    for (mut node, key) in nodes {
        collect_inner(&node, &mut Vec::new(), &mut out);
        let bucket = match (node.kind, key.as_deref()) {
            (OutlineKind::Item | OutlineKind::Menu | OutlineKind::Separator, _) => &mut out.menus,
            (OutlineKind::Modify | OutlineKind::Remove, _) => &mut out.rules,
            (OutlineKind::Variable, _) => &mut out.variables,
            (OutlineKind::Image, _) => &mut out.images,
            (OutlineKind::Section | OutlineKind::Assign, Some("theme")) => &mut out.theme,
            (OutlineKind::Section | OutlineKind::Assign, Some("settings")) => &mut out.settings,
            _ => continue,
        };
        prune_imports(&mut node);
        bucket.push(node);
    }
    out
}

/// Adds the rules, variables and images inside the menu `node` to their lists.
fn collect_inner(node: &OutlineNode, within: &mut Vec<String>, out: &mut ProjectOutline) {
    if node.kind != OutlineKind::Menu {
        return;
    }
    within.push(node.label.clone());
    for child in &node.children {
        let list = match child.kind {
            OutlineKind::Modify | OutlineKind::Remove => &mut out.rules,
            OutlineKind::Variable => &mut out.variables,
            OutlineKind::Image => &mut out.images,
            _ => {
                collect_inner(child, within, out);
                continue;
            }
        };
        list.push(OutlineNode {
            within: within.clone(),
            ..child.clone()
        });
    }
    within.pop();
}

/// Drops the imports that were not followed, at every depth.
fn prune_imports(node: &mut OutlineNode) {
    node.children.retain(|c| c.kind != OutlineKind::Import);
    node.children.iter_mut().for_each(prune_imports);
}

/// Rebuilds the tree from the shared walk's events. `frames` holds the node
/// lists being filled, innermost last; each node carries the first key piece
/// of a section or assignment, for bucketing.
fn build(file: &Path, root: &Root, resolve: &mut Resolver) -> Vec<(OutlineNode, Option<String>)> {
    type Frame = Vec<(OutlineNode, Option<String>)>;
    let frames: RefCell<Vec<Frame>> = RefCell::new(vec![Vec::new()]);
    walk_tree(
        file,
        root,
        resolve,
        &mut |file, entry, _| {
            let key = match entry {
                Entry::Section(s) => s.key().into_iter().next(),
                Entry::Assign(a) => a.key().into_iter().next(),
                _ => None,
            };
            frames
                .borrow_mut()
                .last_mut()
                .unwrap()
                .push((node_of(file, entry), key));
        },
        &mut |scope| {
            let mut frames = frames.borrow_mut();
            match scope {
                Scope::Enter(Entry::Import(_)) => {
                    // The import node was just pushed; its contents replace it.
                    frames.last_mut().unwrap().pop();
                    frames.push(Vec::new());
                }
                Scope::Enter(_) => frames.push(Vec::new()),
                Scope::Leave(entry) => {
                    let children = frames.pop().unwrap();
                    let parent = frames.last_mut().unwrap();
                    match entry {
                        Entry::Import(_) => parent.extend(children),
                        _ => {
                            parent.last_mut().unwrap().0.children =
                                children.into_iter().map(|(n, _)| n).collect();
                        }
                    }
                }
            }
        },
    );
    frames.into_inner().pop().unwrap_or_default()
}

fn node_of(file: &Path, entry: &Entry) -> OutlineNode {
    let kind = match entry {
        Entry::Item(_) => OutlineKind::Item,
        Entry::Menu(_) => OutlineKind::Menu,
        Entry::Separator(_) => OutlineKind::Separator,
        Entry::Modify(_) => OutlineKind::Modify,
        Entry::Remove(_) => OutlineKind::Remove,
        Entry::Section(_) => OutlineKind::Section,
        Entry::Assign(_) => OutlineKind::Assign,
        Entry::VarDecl(_) => OutlineKind::Variable,
        Entry::ImageDecl(_) => OutlineKind::Image,
        Entry::Import(_) => OutlineKind::Import,
        Entry::Error(_) => OutlineKind::Error,
    };
    OutlineNode {
        kind,
        label: entry_label(entry),
        file: file.to_path_buf(),
        range: entry.syntax().text_range(),
        children: Vec::new(),
        within: Vec::new(),
    }
}

/// The label the outline shows for `entry` (title, rule target, key, name…),
/// shortened to 60 characters.
pub fn entry_label(entry: &Entry) -> String {
    let label = match entry {
        Entry::Item(_) => first_text(entry, &["title", "image"]).unwrap_or_else(|| "item".into()),
        Entry::Menu(_) => first_text(entry, &["title", "image"]).unwrap_or_else(|| "menu".into()),
        Entry::Separator(_) => "separator".into(),
        Entry::Modify(_) => tagged("modify", first_text(entry, &["find", "where"])),
        Entry::Remove(_) => tagged("remove", first_text(entry, &["where", "find"])),
        Entry::Section(s) => s.key().join("."),
        Entry::Assign(a) => a.key().join("."),
        Entry::VarDecl(v) => format!("${}", v.name()),
        Entry::ImageDecl(i) => format!("@{}", i.names().join(", ")),
        Entry::Import(i) => i
            .path_literal()
            .map_or_else(|| "import".into(), |p| format!("import {p}")),
        Entry::Error(n) => collapse(&n.text().to_string()),
    };
    truncate(label)
}

fn tagged(tag: &str, text: Option<String>) -> String {
    match text {
        Some(t) => format!("{tag}: {t}"),
        None => tag.to_string(),
    }
}

/// The first of `props` (canonical names) that is present with a value: a
/// string literal's content, else the value as written with whitespace collapsed.
fn first_text(entry: &Entry, props: &[&str]) -> Option<String> {
    props.iter().find_map(|name| {
        let prop = entry.prop(name)?;
        let text = prop.value_text()?;
        let text = match prop.value() {
            PropValue::Expr(n) => match literal_value(&n) {
                Some(LiteralValue::Str(s)) => s,
                _ => text,
            },
            _ => text,
        };
        Some(collapse(&text)).filter(|t| !t.is_empty())
    })
}

pub(crate) fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `text` as a label: on one line and shortened as the outline's own labels are.
pub fn as_label(text: &str) -> String {
    truncate(collapse(text))
}

fn truncate(label: String) -> String {
    if label.chars().count() <= MAX_LABEL_CHARS {
        return label;
    }
    let mut out: String = label.chars().take(MAX_LABEL_CHARS - 1).collect();
    out.push('…');
    out
}
