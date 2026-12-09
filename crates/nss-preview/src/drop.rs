//! What a drag-and-drop in the outline or the live preview means: a source move, a `menu=`/`pos=`
//! edit, an edit to an existing `modify` rule, a new `modify` rule, or a refusal. Planning only;
//! the editor turns a plan into text edits.

use crate::layout::NodePath;
use crate::tree::{MenuNode, MenuTree, NodeKind, SourceRef, is_entry, same_file};
use nss_model::edit_entries::{Container, allowed_in};
use nss_model::project::{Project, key_of};
use nss_model::{AstNode, Entry, Menu, Root, entry_at, string_value, walk_entries};
use nss_syntax::SyntaxKind;
use rowan::TextSize;
use std::path::{Path, PathBuf};

/// What is being dragged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dragged {
    /// An entry in the user's files.
    Entry(SourceRef),
    /// One of Windows' own items, as the preview shows it.
    System {
        title: String,
        sys_id: Option<String>,
        modified_by: Vec<SourceRef>,
    },
}

/// Where it is dropped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropTarget {
    /// A slot in the outline: entry `index` of the file root (`menu_start` `None`) or of the menu
    /// starting at `menu_start`, counted as `move_entry` counts it.
    Source {
        file: PathBuf,
        menu_start: Option<TextSize>,
        index: usize,
    },
    /// A slot in the preview: `index` among the children of the node at `parent` (empty = the
    /// root menu), separators included.
    Preview { parent: NodePath, index: usize },
}

/// What happens to a `menu=` or `pos=` property. `Set` holds plain text: a title path such as
/// `Develop/git` for `menu`, `top`, `bottom` or a decimal integer for `pos`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    Keep,
    Remove,
    Set(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropPlan {
    /// Move the entry at `from` to entry `index` of the root (`menu_start` `None`) or the menu
    /// starting at `menu_start` in `file`.
    Move {
        from: SourceRef,
        file: PathBuf,
        menu_start: Option<TextSize>,
        index: usize,
        /// Why the move won't show in the preview.
        note: Option<String>,
    },
    /// Edit the entry's own `menu=` and `pos=`.
    SetPlacement {
        entry: SourceRef,
        menu: Placement,
        pos: Placement,
    },
    /// Edit the `modify` rule that places a system item.
    EditRule {
        rule: SourceRef,
        menu: Placement,
        pos: Placement,
    },
    /// Add `modify(find=<find> menu=… pos=…)` to `file`. `find` is the pattern text without
    /// outer quotes: the item's cleaned title, lowercased, as a quoted phrase.
    NewModify {
        file: PathBuf,
        find: String,
        menu: Placement,
        pos: Placement,
    },
    /// The drop does nothing; the text says why and starts with "Can't drop here: ".
    Refused(String),
}

const PLACED_NOTE: &str = "its position comes from menu=/pos=, so the preview won't change";

fn refuse(why: impl std::fmt::Display) -> DropPlan {
    DropPlan::Refused(format!("Can't drop here: {why}"))
}

/// Plans dropping `dragged` on `target`. Pure: reads `project` and `tree`, edits nothing.
pub fn plan_drop(
    project: &Project,
    tree: &MenuTree,
    dragged: &Dragged,
    target: &DropTarget,
) -> DropPlan {
    match (dragged, target) {
        (
            Dragged::Entry(from),
            DropTarget::Source {
                file,
                menu_start,
                index,
            },
        ) => plan_outline(project, from, file, *menu_start, *index),
        (Dragged::Entry(from), DropTarget::Preview { parent, index }) => {
            plan_preview_entry(project, tree, from, parent, *index)
        }
        (Dragged::System { .. }, DropTarget::Source { .. }) => {
            refuse("Windows' own items aren't in your files; drop it in the preview")
        }
        (
            Dragged::System {
                title,
                sys_id,
                modified_by,
            },
            DropTarget::Preview { parent, index },
        ) => plan_preview_system(
            project,
            tree,
            title,
            sys_id.as_deref(),
            modified_by,
            parent,
            *index,
        ),
    }
}

/// A title as the user reads it: `&` mnemonic markers dropped (`&&` is a literal `&`), cut at
/// the accelerator column (the first tab), trimmed.
fn clean_title(title: &str) -> String {
    let title = title.split('\t').next().unwrap_or_default();
    let mut out = String::new();
    let mut chars = title.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '&' {
            out.push(c);
        } else if chars.peek() == Some(&'&') {
            chars.next();
            out.push('&');
        }
    }
    out.trim().to_string()
}

/// The path `project` stores for `path`.
fn stored_path(project: &Project, path: &Path) -> Option<PathBuf> {
    let k = key_of(path);
    project.files.keys().find(|p| key_of(p) == k).cloned()
}

/// The entry starting where `src` starts, with its file's stored path.
fn entry_of(project: &Project, src: &SourceRef) -> Option<(PathBuf, Entry)> {
    let file = project.file(&src.file)?;
    let root = Root::parse(&file.text).0;
    let e = entry_at(&root, src.range.start())
        .filter(|e| e.syntax().text_range().start() == src.range.start())?;
    Some((file.path.clone(), e))
}

/// The root or menu body `e` is written in; `None` inside anything else (a section).
fn container_of(e: &Entry) -> Option<Container> {
    let parent = e.syntax().parent()?;
    match parent.kind() {
        SyntaxKind::ROOT => Root::cast(parent).map(Container::Root),
        SyntaxKind::MENU_BODY => Menu::cast(parent.parent()?).map(Container::Menu),
        _ => None,
    }
}

fn entries(c: &Container) -> Vec<Entry> {
    match c {
        Container::Root(r) => r.entries().collect(),
        Container::Menu(m) => m.body(),
    }
}

/// `None` for the root, else the menu's start, as [`DropTarget::Source`] names containers.
fn container_start(c: &Container) -> Option<TextSize> {
    match c {
        Container::Root(_) => None,
        Container::Menu(m) => Some(m.syntax().text_range().start()),
    }
}

fn index_in(c: &Container, e: &Entry) -> Option<usize> {
    let range = e.syntax().text_range();
    entries(c)
        .iter()
        .position(|x| x.syntax().text_range() == range)
}

/// True when a move of `e` (in `file`) to slot `index` of the container at `menu_start` in
/// `target` leaves it where it is: its own slot or the one right after it.
fn is_own_slot(
    e: &Entry,
    file: &Path,
    target: &Path,
    menu_start: Option<TextSize>,
    index: usize,
) -> bool {
    let Some(c) = container_of(e) else {
        return false;
    };
    if !same_file(file, target) || container_start(&c) != menu_start {
        return false;
    }
    let n = entries(&c).len();
    index_in(&c, e).is_some_and(|own| (own..=own + 1).contains(&index.min(n)))
}

/// `a menu entry`, `an image entry`.
fn kind_phrase(e: &Entry) -> String {
    let kind = e.kind_name();
    let a = if kind.starts_with(['a', 'e', 'i', 'o', 'u']) {
        "an"
    } else {
        "a"
    };
    format!("{a} {kind} entry")
}

fn has_placement(e: &Entry) -> bool {
    e.prop("menu").is_some() || e.prop("pos").is_some()
}

fn plan_outline(
    project: &Project,
    from: &SourceRef,
    file: &Path,
    menu_start: Option<TextSize>,
    index: usize,
) -> DropPlan {
    let Some((from_file, e)) = entry_of(project, from) else {
        return refuse("the dragged entry is no longer in its file");
    };
    let Some(target) = project.file(file) else {
        return refuse("that file isn't part of the project");
    };
    let root = Root::parse(&target.text).0;
    let container = match menu_start {
        None => Container::Root(root),
        Some(s) => match entry_at(&root, s) {
            Some(Entry::Menu(m)) if m.syntax().text_range().start() == s => Container::Menu(m),
            _ => return refuse("the target menu is no longer there"),
        },
    };
    if !allowed_in(e.kind_name(), &container) {
        return refuse(format!("{} can't go inside a menu", kind_phrase(&e)));
    }
    let range = e.syntax().text_range();
    if same_file(&from_file, &target.path) && menu_start.is_some_and(|s| range.contains(s)) {
        return refuse("a menu can't go inside itself");
    }
    if is_own_slot(&e, &from_file, &target.path, menu_start, index) {
        return refuse("that is where it already is");
    }
    DropPlan::Move {
        from: from.clone(),
        file: target.path.clone(),
        menu_start,
        index,
        note: has_placement(&e).then(|| PLACED_NOTE.to_string()),
    }
}

/// The nodes from the root down to `path`; `None` when the path leaves the tree.
fn chain<'t>(tree: &'t MenuTree, path: &NodePath) -> Option<Vec<&'t MenuNode>> {
    let mut out: Vec<&MenuNode> = Vec::new();
    for &i in &path.0 {
        let level = out.last().map_or(&tree.root, |n| &n.children);
        out.push(level.get(i)?);
    }
    Some(out)
}

/// `menu=` for a slot under `chain`: removed at the root, else the cleaned titles joined by `/`.
fn menu_placement(chain: &[&MenuNode]) -> Placement {
    if chain.is_empty() {
        return Placement::Remove;
    }
    let titles: Vec<String> = chain.iter().map(|n| clean_title(&n.title)).collect();
    Placement::Set(titles.join("/"))
}

/// `pos=` for slot `index` among `count` children; `own` is where the dragged node sits there
/// now, which no longer counts once it moves.
fn pos_placement(count: usize, index: usize, own: Option<usize>) -> Placement {
    let at = index - usize::from(own.is_some_and(|p| p < index));
    Placement::Set(if at == 0 {
        "top".into()
    } else if index >= count {
        "bottom".into()
    } else {
        at.to_string()
    })
}

/// The parent's chain and children for a preview slot, or why it can't take a drop.
fn preview_parent<'t>(
    tree: &'t MenuTree,
    parent: &NodePath,
) -> Result<(Vec<&'t MenuNode>, &'t [MenuNode]), DropPlan> {
    let Some(chain) = chain(tree, parent) else {
        return Err(refuse("the target menu is no longer there"));
    };
    match chain.last().copied() {
        None => Ok((chain, &tree.root)),
        Some(n) if n.kind == NodeKind::Menu => Ok((chain, &n.children)),
        Some(_) => Err(refuse("only a menu can hold entries")),
    }
}

fn plan_preview_entry(
    project: &Project,
    tree: &MenuTree,
    from: &SourceRef,
    parent: &NodePath,
    index: usize,
) -> DropPlan {
    let Some((from_file, e)) = entry_of(project, from) else {
        return refuse("the dragged entry is no longer in its file");
    };
    if !matches!(e.kind_name(), "item" | "menu" | "separator") {
        return refuse(format!("{} doesn't show in the menu", kind_phrase(&e)));
    }
    let (chain, children) = match preview_parent(tree, parent) {
        Ok(p) => p,
        Err(refused) => return refused,
    };
    // A node on the path written inside the dragged entry is the entry or one of its
    // descendants, even when `menu=` shows it elsewhere.
    let range = e.syntax().text_range();
    let written_inside = |n: &MenuNode| {
        n.source
            .as_ref()
            .is_some_and(|s| same_file(&s.file, &from_file) && range.contains(s.range.start()))
    };
    if chain.iter().any(|n| written_inside(n)) {
        return refuse("a menu can't go inside itself");
    }
    let index = index.min(children.len());
    let is_dragged = |n: &MenuNode| n.source.as_ref().is_some_and(|s| is_entry(s, from));
    let own = children.iter().position(is_dragged);
    if own.is_some_and(|p| index == p || index == p + 1) {
        return refuse("that is where it already is");
    }
    if !has_placement(&e)
        && let Some(plan) = source_move(project, &chain, children, index, from, &from_file, &e)
    {
        return plan;
    }
    if chain.is_empty()
        && let Some(plan) = move_out_to_root(from, &from_file, &e)
    {
        return plan;
    }
    DropPlan::SetPlacement {
        entry: from.clone(),
        menu: menu_placement(&chain),
        pos: pos_placement(children.len(), index, own),
    }
}

/// For a root drop of an entry written inside a menu body, where removing `menu=` would leave it
/// in that body: a move to the root of its own file, right after its top-level ancestor.
fn move_out_to_root(from: &SourceRef, from_file: &Path, e: &Entry) -> Option<DropPlan> {
    let Some(Container::Menu(_)) = container_of(e) else {
        return None;
    };
    let top = e
        .syntax()
        .ancestors()
        .find(|n| n.parent().is_some_and(|p| p.kind() == SyntaxKind::ROOT))
        .and_then(Entry::cast)?;
    let root = Root::cast(top.syntax().parent()?)?;
    let at = index_in(&Container::Root(root), &top)? + 1;
    Some(DropPlan::Move {
        from: from.clone(),
        file: from_file.to_path_buf(),
        menu_start: None,
        index: at,
        note: has_placement(e).then(|| PLACED_NOTE.to_string()),
    })
}

/// A source move next to the slot's neighbour (the child at `index`, else the one before it),
/// when the neighbour is the user's, has no `menu=`/`pos=`, is written in the menu the drop
/// targets, and the move changes the text.
fn source_move(
    project: &Project,
    chain: &[&MenuNode],
    children: &[MenuNode],
    index: usize,
    from: &SourceRef,
    from_file: &Path,
    e: &Entry,
) -> Option<DropPlan> {
    let (neighbour, after) = match children.get(index) {
        Some(n) => (n, false),
        None => (children.get(index.checked_sub(1)?)?, true),
    };
    let (file, ne) = entry_of(project, neighbour.source.as_ref()?)?;
    if has_placement(&ne) {
        return None;
    }
    let container = container_of(&ne)?;
    let menu_start = container_start(&container);
    let written_in_parent = match (chain.last(), menu_start) {
        (None, None) => true,
        (Some(p), Some(start)) => p
            .source
            .as_ref()
            .is_some_and(|s| same_file(&s.file, &file) && s.range.start() == start),
        _ => false,
    };
    if !written_in_parent {
        return None;
    }
    let at = index_in(&container, &ne)? + usize::from(after);
    if is_own_slot(e, from_file, &file, menu_start, at) {
        return None;
    }
    Some(DropPlan::Move {
        from: from.clone(),
        file,
        menu_start,
        index: at,
        note: None,
    })
}

fn plan_preview_system(
    project: &Project,
    tree: &MenuTree,
    title: &str,
    sys_id: Option<&str>,
    modified_by: &[SourceRef],
    parent: &NodePath,
    index: usize,
) -> DropPlan {
    let clean = clean_title(title);
    if clean.is_empty() {
        return refuse("the item has no title to find it by");
    }
    let (chain, children) = match preview_parent(tree, parent) {
        Ok(p) => p,
        Err(refused) => return refused,
    };
    let is_dragged = |n: &MenuNode| {
        n.source.is_none()
            && match sys_id {
                Some(id) => n.sys_id.as_deref() == Some(id),
                None => n.sys_id.is_none() && clean_title(&n.title) == clean,
            }
    };
    if chain.iter().any(|n| is_dragged(n)) {
        return refuse("a menu can't go inside itself");
    }
    let index = index.min(children.len());
    let own = children.iter().position(is_dragged);
    if own.is_some_and(|p| index == p || index == p + 1) {
        return refuse("that is where it already is");
    }
    let menu = menu_placement(&chain);
    let pos = pos_placement(children.len(), index, own);
    if let Some(rule) = modified_by.last()
        && rule_places(project, rule)
        && !rule_is_shared(tree, rule)
    {
        return DropPlan::EditRule {
            rule: rule.clone(),
            menu,
            pos,
        };
    }
    DropPlan::NewModify {
        file: modify_home(project),
        find: format!("\"{}\"", clean.to_lowercase()),
        menu,
        pos,
    }
}

/// True when the rule at `rule` sets `menu` or `pos`.
fn rule_places(project: &Project, rule: &SourceRef) -> bool {
    entry_of(project, rule).is_some_and(|(_, e)| has_placement(&e))
}

/// True when the rule changed other entries too, so editing it would move them as well.
fn rule_is_shared(tree: &MenuTree, rule: &SourceRef) -> bool {
    tree.rules
        .iter()
        .find(|r| is_entry(&r.source, rule))
        .is_some_and(|r| r.applied.len() > 1)
}

/// The file with the most `modify` rules (the first on a tie), else `shell.nss`.
fn modify_home(project: &Project) -> PathBuf {
    let mut counts: Vec<(PathBuf, usize)> = Vec::new();
    walk_entries(project, &mut |file, entry, _| {
        if !matches!(entry, Entry::Modify(_)) {
            return;
        }
        match counts.iter_mut().find(|(f, _)| same_file(f, file)) {
            Some((_, n)) => *n += 1,
            None => counts.push((file.to_path_buf(), 1)),
        }
    });
    let mut best: Option<(PathBuf, usize)> = None;
    for (file, n) in counts {
        if best.as_ref().is_none_or(|(_, m)| n > *m) {
            best = Some((file, n));
        }
    }
    let shell = project.root.join("shell.nss");
    let file = best.map_or(shell, |(f, _)| f);
    stored_path(project, &file).unwrap_or(file)
}

// ---- describe ----

/// `path` relative to the project root, with `/` separators.
fn shown_path(project: &Project, path: &Path) -> String {
    match path.strip_prefix(&project.root) {
        Ok(rel) => rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => path.display().to_string(),
    }
}

/// A name for the entry at `src`: its title in the preview, else its literal title, else its
/// kind.
fn entry_name(project: &Project, tree: &MenuTree, src: &SourceRef) -> String {
    fn shown<'t>(nodes: &'t [MenuNode], src: &SourceRef) -> Option<&'t MenuNode> {
        nodes.iter().find_map(|n| {
            if n.source.as_ref().is_some_and(|s| is_entry(s, src)) {
                Some(n)
            } else {
                shown(&n.children, src)
            }
        })
    }
    let title = shown(&tree.root, src)
        .map(|n| n.title.clone())
        .or_else(|| {
            tree.hidden
                .iter()
                .find(|h| h.sys_id.is_none() && is_entry(&h.source, src))
                .map(|h| h.title.clone())
        })
        .map(|t| clean_title(&t))
        .filter(|t| !t.is_empty());
    if let Some(t) = title {
        return format!("'{t}'");
    }
    let Some((_, e)) = entry_of(project, src) else {
        return "the entry".into();
    };
    entry_label(&e)
}

/// `'title'` from a literal title, `$name` for a variable, else `the <kind>`.
fn entry_label(e: &Entry) -> String {
    if let Entry::VarDecl(v) = e {
        return format!("${}", v.name());
    }
    e.prop("title")
        .and_then(|p| p.value_text())
        .and_then(|t| string_value(t.trim()))
        .map(|t| clean_title(&t))
        .filter(|t| !t.is_empty())
        .map_or_else(|| format!("the {}", e.kind_name()), |t| format!("'{t}'"))
}

/// Where slot `index` of the container at `menu_start` in `file` is, e.g. `before 'Open'`.
fn slot_name(
    project: &Project,
    tree: &MenuTree,
    file: &Path,
    menu_start: Option<TextSize>,
    index: usize,
) -> String {
    let container = project.file(file).and_then(|f| {
        let root = Root::parse(&f.text).0;
        match menu_start {
            None => Some(Container::Root(root)),
            Some(s) => match entry_at(&root, s)? {
                Entry::Menu(m) => Some(Container::Menu(m)),
                _ => None,
            },
        }
    });
    let Some(container) = container else {
        return "to a menu that is no longer there".into();
    };
    let name = |e: &Entry| {
        let src = SourceRef {
            file: file.to_path_buf(),
            range: e.syntax().text_range(),
        };
        entry_name(project, tree, &src)
    };
    let list = entries(&container);
    let whole = match &container {
        Container::Root(_) => "the file".to_string(),
        Container::Menu(m) => entry_name(
            project,
            tree,
            &SourceRef {
                file: file.to_path_buf(),
                range: m.syntax().text_range(),
            },
        ),
    };
    match (
        list.get(index),
        index.checked_sub(1).and_then(|i| list.get(i)),
    ) {
        (Some(next), _) => format!("before {}", name(next)),
        (None, Some(prev)) => format!("after {}", name(prev)),
        (None, None) => format!("into {whole}"),
    }
}

/// `Set menu='x' and pos=2`, `Remove menu= and set pos=top`.
fn placement_text(menu: &Placement, pos: &Placement) -> String {
    let part = |name: &str, p: &Placement| match p {
        Placement::Keep => None,
        Placement::Remove => Some(("remove", format!("{name}="))),
        Placement::Set(v) if name == "menu" => Some(("set", format!("{name}='{v}'"))),
        Placement::Set(v) => Some(("set", format!("{name}={v}"))),
    };
    let text = match (part("menu", menu), part("pos", pos)) {
        (Some((a, m)), Some((b, p))) if a == b => format!("{a} {m} and {p}"),
        (Some((a, m)), Some((b, p))) => format!("{a} {m} and {b} {p}"),
        (Some((a, x)), None) | (None, Some((a, x))) => format!("{a} {x}"),
        (None, None) => "keep menu= and pos=".to_string(),
    };
    capitalised(&text)
}

fn capitalised(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map_or_else(String::new, |c| {
        c.to_uppercase().chain(chars).collect::<String>()
    })
}

/// 1-based line of `src`'s start in its file.
fn line_of(project: &Project, src: &SourceRef) -> Option<usize> {
    let text = &project.file(&src.file)?.text;
    let at = usize::from(src.range.start());
    Some(text.get(..at)?.matches('\n').count() + 1)
}

/// One plain sentence for the drop tooltip, naming the file and what changes. `project` and
/// `tree` are the ones the plan was made from; they supply titles and the project root.
pub fn describe(project: &Project, tree: &MenuTree, plan: &DropPlan) -> String {
    match plan {
        DropPlan::Move {
            from,
            file,
            menu_start,
            index,
            note,
        } => {
            let what = entry_name(project, tree, from);
            let slot = slot_name(project, tree, file, *menu_start, *index);
            let to = shown_path(project, file);
            let mut text = if same_file(&from.file, file) {
                format!("Move {what} {slot} in {to}")
            } else {
                let src = shown_path(project, &from.file);
                format!("Move {what} from {src} to {slot} in {to}")
            };
            if let Some(note) = note {
                text.push_str(&format!(" ({note})"));
            }
            text
        }
        DropPlan::SetPlacement { entry, menu, pos } => {
            format!(
                "{} on {} in {} (its position will come from menu=/pos=)",
                placement_text(menu, pos),
                entry_name(project, tree, entry),
                shown_path(project, &entry.file)
            )
        }
        DropPlan::EditRule { rule, menu, pos } => {
            let at = line_of(project, rule).map_or_else(String::new, |l| format!(" at line {l}"));
            format!(
                "{} on the modify rule{at} in {}",
                placement_text(menu, pos),
                shown_path(project, &rule.file)
            )
        }
        DropPlan::NewModify {
            file,
            find,
            menu,
            pos,
        } => {
            let mut rule = format!("find='{find}'");
            if let Placement::Set(m) = menu {
                rule.push_str(&format!(" menu='{m}'"));
            }
            if let Placement::Set(p) = pos {
                rule.push_str(&format!(" pos={p}"));
            }
            format!("Add modify({rule}) to {}", shown_path(project, file))
        }
        DropPlan::Refused(why) => why.clone(),
    }
}
