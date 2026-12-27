//! What a drag-and-drop in the outline or the live preview means: a source move, a `menu=`/`pos=`
//! edit, an edit to an existing `modify` rule, a new `modify` rule, or a refusal. Planning only;
//! [`crate::drop_edits`] turns a plan into text edits. The other changes to Windows' own entries
//! are planned in [`crate::rule_plan`], with the same rules.
//!
//! A preview drop is only offered when it was seen to work: each way to write it is tried on a
//! copy of the project ([`crate::drop_check`]), and the first one that puts the entry in the
//! promised slot and leaves everything else alone is the plan.

use crate::drop_check::{Outcome, Promise};
use crate::drop_edits::new_modify_text;
use crate::layout::NodePath;
use crate::matchers::{FindPattern, plain_title, title_id};
use crate::pipeline::PreviewEnv;
use crate::tree::{MenuNode, MenuTree, NodeKind, SourceRef, SysOrigin, is_entry, same_file};
use nss_eval::{MemoSystem, Target};
use nss_model::edit_entries::{Container, allowed_in};
use nss_model::project::{Project, key_of};
use nss_model::{
    AstNode, Entry, Root, container_holding, entry_starting_at, string_value, walk_entries,
};
use nss_syntax::SyntaxKind;
use rowan::TextSize;
use std::cell::RefCell;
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
        /// Its place in the tree.
        path: NodePath,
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
/// `Develop/git` for `menu` (`/` is the top level, for a rule), `top`, `bottom` or a decimal integer for `pos`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placement {
    Keep,
    Remove,
    Set(String),
}

/// Where a new rule goes. Every matching rule is run in file order: the last one decides the
/// position, and none reaches an item an earlier one moved to another menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleAt {
    /// The end of the file.
    End(PathBuf),
    Before(SourceRef),
    After(SourceRef),
}

impl RuleAt {
    pub fn file(&self) -> &Path {
        match self {
            RuleAt::End(file) => file,
            RuleAt::Before(rule) | RuleAt::After(rule) => &rule.file,
        }
    }
}

/// Which item a new rule is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleFilter {
    /// `type='taskbar'`: a rule without `type` skips the taskbar.
    pub taskbar: bool,
    /// `in=`, the path of the submenu Windows has it in.
    pub within: Option<String>,
    pub item: RuleItem,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleItem {
    /// `where=this.id==id.…`
    Id(String),
    /// `find='"…"'`, the whole title.
    Title(String),
}

/// What a rule does to the item it finds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleChange {
    /// `vis=hidden`
    Hide,
    /// Takes away what hides it: `vis=`, or the whole rule when that is all it does.
    Show,
    /// `title=`, here as the menu shows it: a `&` is one.
    Title(String),
    Place {
        menu: Placement,
        pos: Placement,
    },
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
        /// Its `menu=` and `pos=` there.
        menu: Placement,
        pos: Placement,
        /// Why the move won't show in the preview.
        note: Option<String>,
    },
    /// Edit the entry's own `menu=` and `pos=`.
    SetPlacement {
        entry: SourceRef,
        menu: Placement,
        pos: Placement,
    },
    /// Edit a rule that finds only this one system item.
    EditRule { rule: SourceRef, change: RuleChange },
    /// Add a `modify` rule.
    NewModify {
        at: RuleAt,
        filter: RuleFilter,
        change: RuleChange,
    },
    /// Nothing is done; the text says why and starts with "Can't drop here: ", or for
    /// [`crate::plan_rule`] with what can't be done.
    Refused(String),
}

const PLACED_NOTE: &str = "its position comes from menu=/pos=, so the preview won't change";

fn refuse(why: impl std::fmt::Display) -> DropPlan {
    DropPlan::Refused(format!("Can't drop here: {why}"))
}

/// Plans dropping `dragged` on `target`; `env` is what `tree` was built in. Edits nothing.
pub fn plan_drop(
    project: &Project,
    tree: &MenuTree,
    env: &PreviewEnv,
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
        (Dragged::System { .. }, DropTarget::Source { .. }) => {
            refuse("Windows' own items aren't in your files; drop it in the preview")
        }
        (_, DropTarget::Preview { parent, index }) => {
            // The menu is built once per attempt: ask Windows each question only once.
            let system = MemoSystem::new(env.system);
            let env = PreviewEnv {
                system: &system,
                ..*env
            };
            let slot = Slot::new(tree, parent, *index);
            let plan = slot.and_then(|slot| match dragged {
                Dragged::Entry(from) => plan_preview_entry(project, tree, &env, from, &slot),
                Dragged::System {
                    title,
                    sys_id,
                    modified_by,
                    path,
                } => {
                    let item = SystemItem {
                        title,
                        sys_id: sys_id.as_deref(),
                        modified_by,
                        path,
                    };
                    plan_preview_system(project, tree, &env, &item, &slot)
                }
            });
            plan.unwrap_or_else(refuse)
        }
    }
}

/// A title as the user reads it: `&` mnemonic markers dropped (`&&` is a literal `&`), cut at
/// the accelerator column (the first tab), trimmed.
pub(crate) fn clean_title(title: &str) -> String {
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
pub(crate) fn entry_of(project: &Project, src: &SourceRef) -> Option<(PathBuf, Entry)> {
    let file = project.file(&src.file)?;
    let root = Root::parse(&file.text).0;
    let e = entry_starting_at(&root, src.range.start())?;
    Some((file.path.clone(), e))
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
    let Some((c, own)) = container_holding(e) else {
        return false;
    };
    if !same_file(file, target) || c.menu_start() != menu_start {
        return false;
    }
    let n = c.entries().len();
    (own..=own + 1).contains(&index.min(n))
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
        Some(s) => match entry_starting_at(&root, s) {
            Some(Entry::Menu(m)) => Container::Menu(m),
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
        menu: Placement::Keep,
        pos: Placement::Keep,
        note: has_placement(&e).then(|| PLACED_NOTE.to_string()),
    }
}

/// The nodes from the root down to `path`; `None` when the path leaves the tree.
pub(crate) fn chain<'t>(tree: &'t MenuTree, path: &NodePath) -> Option<Vec<&'t MenuNode>> {
    let mut out: Vec<&MenuNode> = Vec::new();
    for &i in &path.0 {
        let level = out.last().map_or(&tree.root, |n| &n.children);
        out.push(level.get(i)?);
    }
    Some(out)
}

/// A slot in the preview.
pub(crate) struct Slot<'t> {
    parent: &'t NodePath,
    index: usize,
    /// The nodes down to the menu it is in, and that menu's children.
    chain: Vec<&'t MenuNode>,
    children: &'t [MenuNode],
}

impl<'t> Slot<'t> {
    pub(crate) fn new(
        tree: &'t MenuTree,
        parent: &'t NodePath,
        index: usize,
    ) -> Result<Slot<'t>, String> {
        let chain = chain(tree, parent).ok_or("the target menu is no longer there")?;
        let children = match chain.last() {
            None => &tree.root,
            Some(n) if n.kind == NodeKind::Menu => &n.children,
            Some(_) => return Err("only a menu can hold entries".into()),
        };
        Ok(Slot {
            parent,
            index: index.min(children.len()),
            chain,
            children,
        })
    }

    /// The submenus that are open there; an `expanded` menu's entries are in the one around it.
    fn popup(&self) -> &[&'t MenuNode] {
        popup(&self.chain)
    }
}

/// `chain` without the `expanded` menus at its end.
fn popup<'c, 't>(chain: &'c [&'t MenuNode]) -> &'c [&'t MenuNode] {
    let open = chain.iter().rposition(|n| !n.expanded);
    &chain[..open.map_or(0, |i| i + 1)]
}

/// Whether both lead to the same menu of one tree.
fn same_menu(a: &[&MenuNode], b: &[&MenuNode]) -> bool {
    match (a.last(), b.last()) {
        (None, None) => true,
        (Some(a), Some(b)) => std::ptr::eq(*a, *b),
        _ => false,
    }
}

/// `menu=` of a new entry for the menu at `popup`: the titles from the root, with `//` for a
/// slash in one.
fn entry_menu_path(popup: &[&MenuNode]) -> String {
    let part = |n: &&MenuNode| {
        let title = plain_title(&n.title);
        match &n.sys_id {
            // Shell compares ids, and this title's is another one.
            Some(id) if title_id(&title) != *id => id.clone(),
            _ => title.replace('/', "//"),
        }
    };
    popup
        .iter()
        .filter(|n| !n.expanded)
        .map(part)
        .collect::<Vec<_>>()
        .join("/")
}

fn origin_path(menus: &[String]) -> String {
    menus
        .iter()
        .map(|m| plain_title(m))
        .collect::<Vec<_>>()
        .join("/")
}

/// `menu=` of a rule for the menu at `popup`: a Windows menu goes by Windows' own path, and the
/// path of a menu in an `expanded` one starts with that one's title.
fn rule_menu_path(popup: &[&MenuNode]) -> String {
    popup.iter().fold(String::new(), |path, n| {
        let title = plain_title(&n.title);
        match &n.origin {
            Some(o) => origin_path(&[o.menus.as_slice(), std::slice::from_ref(&o.title)].concat()),
            None if n.expanded || path.is_empty() => title,
            None => format!("{path}/{title}"),
        }
    })
}

/// One way to write a drop.
enum Attempt<'a> {
    Whole(DropPlan),
    /// A plan for each `pos=`.
    At(Box<dyn Fn(Placement) -> DropPlan + 'a>),
}

/// The first of `attempts` that keeps `promise`, or why there is none.
fn first_right(promise: &Promise, attempts: Vec<Attempt>) -> Result<DropPlan, String> {
    let why = RefCell::new(no_place());
    let right = |plan: DropPlan| match promise.outcome(&plan) {
        Outcome::Right => Ok(plan),
        Outcome::Off(early) => Err(Some(early)),
        Outcome::Fenced => {
            why.replace(FENCED.into());
            Err(Some(0))
        }
        Outcome::Unwritable(reason) => {
            why.replace(reason);
            Err(None)
        }
        Outcome::Wrong => Err(None),
    };
    let (row, below) = promise.row();
    let named = [(row, "top"), (below, "bottom")];
    let found = attempts.into_iter().find_map(|attempt| {
        let plan_at = match attempt {
            Attempt::Whole(plan) => return right(plan).ok(),
            Attempt::At(plan_at) => plan_at,
        };
        for (_, name) in named.iter().filter(|(rows, _)| *rows == 0) {
            if let Ok(plan) = right(plan_at(Placement::Set((*name).into()))) {
                return Some(plan);
            }
        }
        // Rows the preview doesn't show count too, so a miss says where to aim next.
        let mut rows = vec![i64::try_from(row).ok()?];
        let mut next = 0;
        while let Some(&row) = rows.get(next).filter(|_| next < 5) {
            next += 1;
            let aim = match right(plan_at(Placement::Set(row.to_string()))) {
                Ok(plan) => return Some(plan),
                Err(Some(0)) => vec![row + 1, row - 1],
                Err(early) => early.map(|n| row + n).into_iter().collect(),
            };
            for row in aim {
                if row >= 0 && !rows.contains(&row) {
                    rows.push(row);
                }
            }
        }
        None
    });
    found.ok_or_else(|| why.take())
}

/// The refusal when nothing that was tried is right.
pub(crate) fn no_way(does_it: &str) -> String {
    format!("no {does_it} and leaves the rest as it is")
}

fn no_place() -> String {
    no_way("menu= or pos= puts it exactly there")
}

pub(crate) const FENCED: &str =
    "the separator here belongs to the entry next to it (sep=); drop on its other side";

pub(crate) fn path_to(tree: &MenuTree, hit: &dyn Fn(&MenuNode) -> bool) -> Option<NodePath> {
    fn walk(nodes: &[MenuNode], hit: &dyn Fn(&MenuNode) -> bool, at: &mut Vec<usize>) -> bool {
        nodes.iter().enumerate().any(|(i, n)| {
            at.push(i);
            let found = hit(n) || walk(&n.children, hit, at);
            if !found {
                at.pop();
            }
            found
        })
    }
    let mut at = Vec::new();
    walk(&tree.root, hit, &mut at).then_some(NodePath(at))
}

fn plan_preview_entry(
    project: &Project,
    tree: &MenuTree,
    env: &PreviewEnv,
    from: &SourceRef,
    slot: &Slot,
) -> Result<DropPlan, String> {
    let (from_file, e) =
        entry_of(project, from).ok_or("the dragged entry is no longer in its file")?;
    if !matches!(e.kind_name(), "item" | "menu" | "separator") {
        return Err(format!("{} doesn't show in the menu", kind_phrase(&e)));
    }
    // A node on the path written inside the dragged entry is the entry or one of its
    // descendants, even when `menu=` shows it elsewhere.
    let range = e.syntax().text_range();
    let written_inside = |n: &&MenuNode| {
        n.source
            .as_ref()
            .is_some_and(|s| same_file(&s.file, &from_file) && range.contains(s.range.start()))
    };
    if slot.chain.iter().any(written_inside) {
        return Err("a menu can't go inside itself".into());
    }
    let is_dragged = |n: &MenuNode| n.source.as_ref().is_some_and(|s| is_entry(s, from));
    let path = path_to(tree, &is_dragged).ok_or("the entry isn't shown in this situation")?;
    let to = (slot.parent, slot.index);
    let promise = Promise::new(project, env, tree, &path, to, e.prop("sep").is_some())?;

    let mut attempts = Vec::new();
    if !has_placement(&e) {
        for beside in [slot.index.checked_sub(1), Some(slot.index)] {
            let plan = beside
                .and_then(|i| source_move(project, slot, i, from, &from_file, &e))
                .map(Attempt::Whole);
            attempts.extend(plan);
        }
        // Before the entry it lands above, when there is one.
        attempts.reverse();
    }
    let own_menu = |menu: Option<String>| match menu {
        Some(path) => Placement::Set(path),
        None if e.prop("menu").is_some() => Placement::Remove,
        None => Placement::Keep,
    };
    let here = popup(&slot.chain);
    let written = container_holding(&e).and_then(|(c, _)| c.menu_start());
    let written_here = match slot.popup().last() {
        None => written.is_none(),
        Some(menu) => menu
            .source
            .as_ref()
            .is_some_and(|s| same_file(&s.file, &from_file) && written == Some(s.range.start())),
    };
    let set = |menu: Placement| {
        Attempt::At(Box::new(move |pos| DropPlan::SetPlacement {
            entry: from.clone(),
            menu: menu.clone(),
            pos,
        }))
    };
    let shown_in = chain(tree, &path).unwrap_or_default();
    let shown_here = same_menu(popup(&shown_in[..shown_in.len() - 1]), here);
    if written_here {
        attempts.push(set(own_menu(None)));
    } else if written.is_none() {
        attempts.push(set(if shown_here {
            Placement::Keep
        } else {
            own_menu(Some(entry_menu_path(here)))
        }));
    } else {
        // Shell only knows of an entry in a menu's body once that menu was opened, so `menu=`
        // there comes too late: move the entry itself.
        let (file, menu_start, index, menu) = match here.last().and_then(|m| m.source.as_ref()) {
            Some(menu) => {
                let (file, found) = entry_of(project, menu).ok_or_else(no_place)?;
                let Entry::Menu(m) = &found else {
                    return Err(no_place());
                };
                let end = Container::Menu(m.clone()).entries().len();
                (file, Some(menu.range.start()), end, own_menu(None))
            }
            None => {
                let after = after_top_ancestor(&e).ok_or_else(no_place)?;
                let menu = (!here.is_empty()).then(|| entry_menu_path(here));
                (from_file.clone(), None, after, own_menu(menu))
            }
        };
        attempts.push(Attempt::At(Box::new(move |pos| DropPlan::Move {
            from: from.clone(),
            file: file.clone(),
            menu_start,
            index,
            menu: menu.clone(),
            pos,
            note: None,
        })));
    }
    first_right(&promise, attempts)
}

/// The slot right after the top-level entry `e` is written in.
fn after_top_ancestor(e: &Entry) -> Option<usize> {
    let top = e
        .syntax()
        .ancestors()
        .find(|n| n.parent().is_some_and(|p| p.kind() == SyntaxKind::ROOT))
        .and_then(Entry::cast)?;
    Some(container_holding(&top)?.1 + 1)
}

/// A source move next to the child at `beside`, on the side of the slot: when that one is the
/// user's, has no `menu=`/`pos=`, is written in the menu the drop targets, and the move changes
/// the text.
fn source_move(
    project: &Project,
    slot: &Slot,
    beside: usize,
    from: &SourceRef,
    from_file: &Path,
    e: &Entry,
) -> Option<DropPlan> {
    let (file, ne) = entry_of(project, slot.children.get(beside)?.source.as_ref()?)?;
    if has_placement(&ne) {
        return None;
    }
    let (container, own) = container_holding(&ne)?;
    let menu_start = container.menu_start();
    let written_in_parent = match (slot.chain.last(), menu_start) {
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
    let at = own + usize::from(beside < slot.index);
    if is_own_slot(e, from_file, &file, menu_start, at) {
        return None;
    }
    Some(DropPlan::Move {
        from: from.clone(),
        file,
        menu_start,
        index: at,
        menu: Placement::Keep,
        pos: Placement::Keep,
        note: None,
    })
}

pub(crate) struct SystemItem<'a> {
    pub(crate) title: &'a str,
    pub(crate) sys_id: Option<&'a str>,
    pub(crate) modified_by: &'a [SourceRef],
    pub(crate) path: &'a NodePath,
}

pub(crate) fn plan_preview_system(
    project: &Project,
    tree: &MenuTree,
    env: &PreviewEnv,
    item: &SystemItem,
    slot: &Slot,
) -> Result<DropPlan, String> {
    if clean_title(item.title).is_empty() {
        return Err("the item has no title to find it by".into());
    }
    let shown_in = chain(tree, item.path).ok_or("the dragged item is no longer in the menu")?;
    let Some((node, shown_in)) = shown_in.split_last() else {
        return Err("the dragged item is no longer in the menu".into());
    };
    let Some(origin) = &node.origin else {
        return Err("only Windows' own items are moved by a rule".into());
    };
    if slot.chain.iter().any(|n| std::ptr::eq(*n, *node)) {
        return Err("a menu can't go inside itself".into());
    }
    let last = item
        .modified_by
        .last()
        .and_then(|rule| Some((rule, entry_of(project, rule)?.1)));
    let own_sep = last.as_ref().is_some_and(|(_, r)| r.prop("sep").is_some());
    let to = (slot.parent, slot.index);
    let promise = Promise::new(project, env, tree, item.path, to, own_sep)?;

    // Rules see the item in the menu Windows has it in.
    let home = origin_path(&origin.menus);
    let there = rule_menu_path(slot.popup());
    let menu = (there != home).then(|| match there.as_str() {
        "" => "/".to_string(),
        _ => there.clone(),
    });
    let mut attempts = Vec::new();
    if let Some((rule, entry)) = &last
        && is_only_for(tree, rule, entry, item.sys_id, &origin.title)
    {
        let menu = match &menu {
            _ if same_menu(popup(shown_in), slot.popup()) => Placement::Keep,
            Some(path) => Placement::Set(path.clone()),
            None if entry.prop("menu").is_some() => Placement::Remove,
            None => Placement::Keep,
        };
        attempts.push(Attempt::At(Box::new(move |pos| DropPlan::EditRule {
            rule: (*rule).clone(),
            change: RuleChange::Place {
                menu: menu.clone(),
                pos,
            },
        })));
    }
    if let Some(filter) = filter_for(env, item.sys_id, origin) {
        let last = last.as_ref().map(|(rule, _)| *rule);
        for at in rule_places(project, last, is_moved_out(origin, shown_in)) {
            let (filter, menu) = (filter.clone(), menu.clone());
            attempts.push(Attempt::At(Box::new(move |pos| DropPlan::NewModify {
                at: at.clone(),
                filter: filter.clone(),
                change: RuleChange::Place {
                    menu: menu.clone().map_or(Placement::Keep, Placement::Set),
                    pos,
                },
            })));
        }
    }
    first_right(&promise, attempts).map_err(|why| match &last {
        // It moves the item again, or goes on inserting its other items around this one.
        Some((rule, entry))
            if entry.prop("menu").is_some()
                && (there == home || same_menu(popup(shown_in), slot.popup())) =>
        {
            let at = line_of(project, rule).map_or_else(String::new, |l| format!(" at line {l}"));
            format!(
                "the modify rule{at} in {} moves it, and not only this item",
                shown_path(project, &rule.file)
            )
        }
        _ => why,
    })
}

/// What finds the item Windows has at `origin`: its id at the top level, else its title and path.
/// `None` when a `find` can't hold its title.
pub(crate) fn filter_for(
    env: &PreviewEnv,
    sys_id: Option<&str>,
    origin: &SysOrigin,
) -> Option<RuleFilter> {
    let home = origin_path(&origin.menus);
    let title = plain_title(&origin.title).to_lowercase();
    let by_id = sys_id.filter(|_| home.is_empty());
    (by_id.is_some() || !title.contains(['|', '"'])).then(|| RuleFilter {
        taskbar: env.scenario.target == Target::Taskbar,
        within: (!home.is_empty()).then(|| home.to_lowercase()),
        item: by_id.map_or(RuleItem::Title(title), |id| RuleItem::Id(id.into())),
    })
}

/// Whether the item, shown in the menu at `shown_in`, is not in the one Windows has it in.
pub(crate) fn is_moved_out(origin: &SysOrigin, shown_in: &[&MenuNode]) -> bool {
    rule_menu_path(popup(shown_in)) != origin_path(&origin.menus)
}

/// Where a new rule for an item goes, the best place first. `last` is the last rule that changed
/// it; `moved_out`: that one moved it to another menu, where no later rule reaches it.
pub(crate) fn rule_places(
    project: &Project,
    last: Option<&SourceRef>,
    moved_out: bool,
) -> Vec<RuleAt> {
    match last {
        Some(rule) if moved_out => vec![RuleAt::Before(rule.clone())],
        Some(rule) => vec![
            RuleAt::End(modify_home(project)),
            RuleAt::After(rule.clone()),
        ],
        None => vec![RuleAt::End(modify_home(project))],
    }
}

/// Whether the rule `entry` at `rule` finds this item and can't find another, so that changing it
/// changes nothing else.
pub(crate) fn is_only_for(
    tree: &MenuTree,
    rule: &SourceRef,
    entry: &Entry,
    sys_id: Option<&str>,
    title: &str,
) -> bool {
    // `in='*'` finds a title in every menu.
    let within = entry.prop("in").and_then(|p| p.value_text());
    let anywhere = within.is_some_and(|t| t.contains('*'));
    !anywhere && !rule_is_shared(tree, rule) && names_only(entry, sys_id, title)
}

/// Whether the filters of `rule` can only ever name this one item: `where=this.id==id.x`, or a
/// `find` of its whole title.
fn names_only(rule: &Entry, sys_id: Option<&str>, title: &str) -> bool {
    let text = |name: &str| rule.prop(name).and_then(|p| p.value_text());
    match (text("where"), text("find")) {
        (Some(filter), None) => sys_id.is_some_and(|id| {
            let filter: String = filter.split_whitespace().collect();
            let filter = filter.to_lowercase();
            filter == format!("this.id==id.{id}") || filter == format!("this.id(id.{id})")
        }),
        (None, Some(find)) => string_value(find.trim()).is_some_and(|find| {
            FindPattern::parse(&find).exact() == Some(plain_title(title).to_lowercase().as_str())
        }),
        _ => false,
    }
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
pub(crate) fn shown_path(project: &Project, path: &Path) -> String {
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
                .find(|h| !h.system && is_entry(&h.source, src))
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
            Some(s) => match entry_starting_at(&root, s)? {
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
    let list = container.entries();
    let owner = match &container {
        Container::Root(_) => None,
        Container::Menu(m) => Some(m.syntax().text_range()),
        Container::Section(s) => Some(s.syntax().text_range()),
    };
    let whole = match owner {
        None => "the file".to_string(),
        Some(range) => entry_name(
            project,
            tree,
            &SourceRef {
                file: file.to_path_buf(),
                range,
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

/// What `change` does to a rule: `Set vis=hidden`.
fn change_text(change: &RuleChange) -> String {
    match change {
        RuleChange::Hide => "Set vis=hidden".to_string(),
        RuleChange::Show => "Remove vis=".to_string(),
        RuleChange::Title(title) => format!("Set title='{title}'"),
        RuleChange::Place { menu, pos } => placement_text(menu, pos),
    }
}

/// `s` with a capital letter.
pub fn capitalised(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map_or_else(String::new, |c| {
        c.to_uppercase().chain(chars).collect::<String>()
    })
}

/// 1-based line of `src`'s start in its file.
pub fn line_of(project: &Project, src: &SourceRef) -> Option<usize> {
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
            menu,
            pos,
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
            if (menu, pos) != (&Placement::Keep, &Placement::Keep) {
                let placed = placement_text(menu, pos);
                let mut chars = placed.chars();
                let first = chars.next().map(|c| c.to_ascii_lowercase());
                text.extend(", then ".chars().chain(first).chain(chars));
            }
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
        DropPlan::EditRule { rule, change } => {
            let at = line_of(project, rule).map_or_else(String::new, |l| format!(" at line {l}"));
            format!(
                "{} on the modify rule{at} in {}",
                change_text(change),
                shown_path(project, &rule.file)
            )
        }
        DropPlan::NewModify { at, filter, change } => {
            let text = project.file(at.file()).map_or("", |f| f.text.as_str());
            let rule = new_modify_text(&Root::parse(text).0, filter, change);
            let file = shown_path(project, at.file());
            let line = |r| line_of(project, r).unwrap_or_default();
            match at {
                RuleAt::End(_) => format!("Add {rule} to {file}"),
                RuleAt::Before(r) => {
                    format!("Add {rule} before the rule at line {} in {file}", line(r))
                }
                RuleAt::After(r) => {
                    format!("Add {rule} after the rule at line {} in {file}", line(r))
                }
            }
        }
        DropPlan::Refused(why) => why.clone(),
    }
}
