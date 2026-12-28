//! Whether a planned preview drop does what the slot promises: the plan's edits are applied to a
//! copy of the project, the menu is built again, and the result is compared with the menu on
//! screen with only the dragged entry moved. The other changes a rule makes to one of Windows'
//! entries are checked the same way ([`check_rule`]).

use crate::columns::RowKey;
use crate::drop::DropPlan;
use crate::drop_edits::{DropEdits, NOTHING, drop_edits};
use crate::layout::{NodePath, shown_title};
use crate::pipeline::{PreviewEnv, build_menu_with_budget};
use crate::tree::{MenuNode, MenuTree, NodeKind, same_file};
use nss_model::edit::apply_edits;
use nss_model::project::Project;
use std::time::Duration;

/// How long one build may take before its entries count as undetermined.
const BUDGET: Duration = Duration::from_secs(1);

/// A row as the user sees it: `expanded` menus are their entries.
#[derive(Clone)]
struct Row<'t> {
    node: &'t MenuNode,
    dragged: bool,
    /// Where the dragged entry was.
    gone: bool,
    kids: Vec<Row<'t>>,
}

fn rows<'t>(nodes: &'t [MenuNode], dragged: &dyn Fn(&MenuNode) -> bool) -> Vec<Row<'t>> {
    nodes
        .iter()
        .map(|node| Row {
            node,
            dragged: dragged(node),
            gone: false,
            kids: rows(&node.children, dragged),
        })
        .collect()
}

/// The list holding the last step of `path`.
fn level<'r, 't>(rows: &'r mut Vec<Row<'t>>, path: &[usize]) -> Option<&'r mut Vec<Row<'t>>> {
    match path {
        [] => Some(rows),
        [i, rest @ ..] => level(&mut rows.get_mut(*i)?.kids, rest),
    }
}

/// `rows` as drawn: without what is gone, emptied menus and pointless separators. Separators
/// from `sep=` follow their entry, so they only stay when `drawn` asks for them.
fn tidy<'t>(rows: &[Row<'t>], drawn: bool) -> Vec<Row<'t>> {
    let mut out: Vec<Row> = Vec::new();
    for r in rows {
        if r.gone || (r.node.generated && !drawn) {
            continue;
        }
        let kids = tidy(&r.kids, drawn);
        if r.node.kind == NodeKind::Menu && kids.is_empty() {
            continue;
        }
        let new = if r.node.expanded {
            kids
        } else {
            vec![Row { kids, ..r.clone() }]
        };
        for n in new {
            let sep = |r: &Row| r.node.kind == NodeKind::Separator;
            if !sep(&n) || out.last().is_some_and(|last| !sep(last)) {
                out.push(n);
            }
        }
    }
    if out
        .last()
        .is_some_and(|r| r.node.kind == NodeKind::Separator)
    {
        out.pop();
    }
    out
}

/// The dragged row's place, when there is exactly one.
fn place(rows: &[Row]) -> Option<Vec<usize>> {
    fn walk(rows: &[Row], at: &mut Vec<usize>, found: &mut Vec<Vec<usize>>) {
        for (i, r) in rows.iter().enumerate() {
            at.push(i);
            if r.dragged {
                found.push(at.clone());
            }
            walk(&r.kids, at, found);
            at.pop();
        }
    }
    let mut found = Vec::new();
    walk(rows, &mut Vec::new(), &mut found);
    (found.len() == 1).then(|| found.remove(0))
}

fn list_at<'r, 't>(rows: &'r [Row<'t>], path: &[usize]) -> &'r [Row<'t>] {
    match path {
        [] | [_] => rows,
        [i, rest @ ..] => list_at(&rows[*i].kids, rest),
    }
}

/// Whether both menus look the same. The dragged entry may have a new title (it can depend on
/// where it is).
fn same(a: &[Row], b: &[Row]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.dragged == b.dragged
                && a.node.kind == b.node.kind
                && a.node.state == b.node.state
                && (a.node.kind == NodeKind::Separator
                    || a.node.source.is_none() == b.node.source.is_none())
                && (a.dragged || a.node.title == b.node.title)
                && same(&a.kids, &b.kids)
        })
}

/// Whether a separator is right before and right after the dragged row.
fn fences(rows: &[Row]) -> Option<(bool, bool)> {
    let at = place(rows)?;
    let list = list_at(rows, &at);
    let i = *at.last()?;
    let sep = |r: Option<&Row>| r.is_some_and(|r| r.node.kind == NodeKind::Separator);
    Some((
        sep(i.checked_sub(1).and_then(|i| list.get(i))),
        sep(list.get(i + 1)),
    ))
}

/// The menu once `drop` is done.
fn built_after(project: &Project, env: &PreviewEnv, drop: &DropEdits) -> Option<MenuTree> {
    let mut project = project.clone();
    for (file, edits) in &drop.files {
        let text = apply_edits(&project.file(file)?.text, edits).ok()?;
        project.set_text(file, text);
    }
    Some(build_menu_with_budget(&project, env, Some(BUDGET)))
}

/// What a plan does.
pub(crate) enum Outcome {
    /// Exactly what the slot promises.
    Right,
    /// The entry lands in the right menu, this many rows too early; 0 when only its neighbours
    /// are wrong.
    Off(i64),
    /// The right place but for a `sep=` line, which stays with the entry it belongs to.
    Fenced,
    Wrong,
    /// The edit can't be made.
    Unwritable(String),
}

/// The menu a drop promises.
pub(crate) struct Promise<'a> {
    project: &'a Project,
    env: &'a PreviewEnv<'a>,
    dragged: &'a MenuNode,
    want: Vec<Row<'a>>,
    at: Vec<usize>,
    /// The separators around it; `None` when it brings its own.
    fences: Option<(bool, bool)>,
}

impl<'a> Promise<'a> {
    /// The node at `from` in `tree` moved to slot `index` of the menu at `parent`; `Err` when that
    /// changes nothing the user could see. `own_sep`: the entry has a `sep=`.
    pub(crate) fn new(
        project: &'a Project,
        env: &'a PreviewEnv<'a>,
        tree: &'a MenuTree,
        from: &NodePath,
        (parent, index): (&NodePath, usize),
        own_sep: bool,
    ) -> Result<Promise<'a>, &'static str> {
        const LOST: &str = "the dragged entry is no longer in the menu";
        let (&i, menu) = from.0.split_last().ok_or(LOST)?;
        let mut all = rows(&tree.root, &|_| false);
        let old = level(&mut all, menu)
            .and_then(|l| l.get_mut(i))
            .ok_or(LOST)?;
        old.dragged = true;
        let before = tidy(&all, false);
        let old = &mut level(&mut all, menu).ok_or(LOST)?[i];
        let moved = old.clone();
        (old.gone, old.dragged) = (true, false);
        let dragged = moved.node;
        let slot = level(&mut all, &parent.0).ok_or("the target menu is no longer there")?;
        slot.insert(index.min(slot.len()), moved);
        // The path of `parent` still holds: the old row is only marked as gone.
        let want = tidy(&all, false);
        let at = place(&want).ok_or("a separator there would not show")?;
        // A drop beside its own `sep=` lines, or past a menu it leaves empty, is no move either.
        if same(&before, &want) {
            return Err("that is where it already is");
        }
        Ok(Promise {
            project,
            env,
            dragged,
            fences: fences(&tidy(&all, true)).filter(|_| !own_sep),
            want,
            at,
        })
    }

    /// The row the entry gets in its menu, counted without `sep=` lines as Shell does, and how
    /// many rows follow it.
    pub(crate) fn row(&self) -> (usize, usize) {
        let row = self.at.last().copied().unwrap_or_default();
        (row, list_at(&self.want, &self.at).len() - 1 - row)
    }

    pub(crate) fn outcome(&self, plan: &DropPlan) -> Outcome {
        match drop_edits(self.project, plan) {
            Ok(drop) => self.after(&drop).unwrap_or(Outcome::Wrong),
            Err(why) if why == NOTHING => Outcome::Wrong,
            Err(why) => Outcome::Unwritable(why),
        }
    }

    fn after(&self, drop: &DropEdits) -> Option<Outcome> {
        let tree = built_after(self.project, self.env, drop)?;
        let (file, start) = &drop.entry;
        let is_dragged = |n: &MenuNode| match &self.dragged.origin {
            Some(o) => n.origin.as_ref() == Some(o),
            None => n
                .source
                .as_ref()
                .is_some_and(|s| s.range.start() == *start && same_file(&s.file, file)),
        };
        let all = rows(&tree.root, &is_dragged);
        let got = tidy(&all, false);
        if same(&got, &self.want) {
            let right = self.fences.is_none() || fences(&tidy(&all, true)) == self.fences;
            return Some(if right {
                Outcome::Right
            } else {
                Outcome::Fenced
            });
        }
        let at = place(&got)?;
        let ((row, menu), (want, want_menu)) = (at.split_last()?, self.at.split_last()?);
        let early = i64::try_from(*want).ok()? - i64::try_from(*row).ok()?;
        (menu == want_menu).then_some(Outcome::Off(early))
    }
}

/// What must become of the entry a rule changes; all else stays as it is.
#[derive(Clone, Copy)]
pub(crate) enum Expect<'a> {
    Gone,
    Back,
    Titled(&'a str),
    /// Nothing changes in this menu.
    Same,
}

/// What a plan for a rule does.
pub(crate) enum Verdict {
    /// Exactly what is expected.
    Right,
    /// Something else: the edits, and the menu they give.
    Wrong(DropEdits, Box<MenuTree>),
    /// The edit can't be made.
    Unwritable(String),
}

/// Whether `plan` makes of the entry `key` in `tree` what `expect` says, and nothing else.
pub(crate) fn check_rule(
    project: &Project,
    env: &PreviewEnv,
    tree: &MenuTree,
    key: &RowKey,
    expect: Expect,
    plan: &DropPlan,
) -> Verdict {
    let drop = match drop_edits(project, plan) {
        Ok(drop) => drop,
        Err(why) => return Verdict::Unwritable(why),
    };
    let Some(after) = built_after(project, env, &drop) else {
        return Verdict::Unwritable("the edit doesn't fit the file".into());
    };
    let (old, new) = (marked(tree, key), marked(&after, key));
    let found = place(&new).and_then(|at| list_at(&new, &at).get(*at.last()?));
    let right = match expect {
        Expect::Gone => found.is_none() && same_menus(&without(&old), &new),
        Expect::Back => found.is_some() && same_menus(&old, &without(&new)),
        Expect::Same => {
            let all = |tree| rows(tree, &|_| false);
            same_menus(&all(&tree.root), &all(&after.root))
        }
        Expect::Titled(title) => {
            found.is_some_and(|r| shown_title(&r.node.title) == title) && same_menus(&old, &new)
        }
    };
    if right {
        Verdict::Right
    } else {
        Verdict::Wrong(drop, Box::new(after))
    }
}

fn marked<'t>(tree: &'t MenuTree, key: &RowKey) -> Vec<Row<'t>> {
    rows(&tree.root, &|n| n.key().as_ref() == Some(key))
}

/// As `rows` are drawn, `sep=` lines too.
fn same_menus(a: &[Row], b: &[Row]) -> bool {
    same(&tidy(a, true), &tidy(b, true))
}

/// `rows` without the marked entry and the lines that are there only for it.
fn without<'t>(rows: &[Row<'t>]) -> Vec<Row<'t>> {
    fn walk(rows: &mut [Row], key: Option<&RowKey>) {
        for r in rows {
            let only_its =
                !r.node.drawn_for.is_empty() && r.node.drawn_for.iter().all(|of| Some(of) == key);
            r.gone |= r.dragged || only_its;
            r.dragged = false;
            walk(&mut r.kids, key);
        }
    }
    let marked = place(rows).and_then(|at| list_at(rows, &at).get(*at.last()?));
    let key = marked.and_then(|r| r.node.key());
    let mut rows = rows.to_vec();
    walk(&mut rows, key.as_ref());
    rows
}
