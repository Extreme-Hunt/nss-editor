//! What the columns list: the entries of one submenu, those the simulated menu shows and those it
//! leaves out, each at its place.
//!
//! The menu gives the order. What it leaves out goes after the nearest shown entry before it: in
//! the user's text for their own, in Windows' order for Windows'.

use crate::conditions::conditions;
use crate::layout::{NodePath, shown_title};
use crate::pipeline::{Decl, declarations, raw};
use crate::tree::{Hidden, MenuNode, MenuTree, NodeKind, SourceRef, SysOrigin, is_entry};
use nss_model::outline::as_label;
use nss_model::project::Project;
use nss_model::{Entry, LiteralValue, PropValue, Property, literal_value};
use std::collections::{HashMap, HashSet};

/// Which entry a row is, also after the menu was built again.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RowKey {
    /// An entry in the user's files. `nth`: which one, when a file that is imported twice gives
    /// the same entry twice.
    Own { source: SourceRef, nth: usize },
    /// One of Windows' own. `nth`: which one, as the separators of a menu are otherwise alike.
    Windows {
        origin: SysOrigin,
        sys_id: Option<String>,
        nth: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// `None` only for a separator Shell draws itself, for a neighbour's `sep=`.
    pub key: Option<RowKey>,
    /// Its place in the tree, when it shows.
    pub node: Option<NodePath>,
    pub kind: NodeKind,
    /// As the menu shows it. For a hidden entry, or one without a title: the written title, else
    /// the command, else the kind.
    pub title: String,
    /// The entry itself has a condition; those of the submenus around it are theirs.
    pub conditional: bool,
    /// Why it doesn't show.
    pub hidden: Option<String>,
}

/// The user's submenus around an entry, outermost first, each with its entry; all of one parse.
/// Windows' own have none and are left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nesting {
    pub written_in: Vec<(SourceRef, Entry)>,
    /// Where it lands, when it or a submenu around it is moved by `menu=`.
    pub lands_in: Option<Vec<(SourceRef, Entry)>>,
}

/// What the pipeline knows about where entries belong and the finished menu doesn't show.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Listing {
    /// Windows' entries as Windows has them, each menu before what is in it.
    windows: Vec<WindowsEntry>,
    /// The menu each entry with a `menu=` that was found went to; `None` is the top level.
    pub(crate) landed: HashMap<RowKey, Option<RowKey>>,
    /// Windows' entries a rule gave a position in their menu.
    pub(crate) placed: HashSet<RowKey>,
}

#[derive(Debug, Clone, PartialEq)]
struct WindowsEntry {
    key: RowKey,
    kind: NodeKind,
    /// Index of the menu it is in.
    parent: Option<usize>,
}

impl Listing {
    /// Adds Windows' entry `n` and numbers it; returns its index, for the entries in it.
    pub(crate) fn add_windows(&mut self, n: &mut MenuNode, parent: Option<usize>) -> usize {
        while let Some(key) = n.key() {
            if self.windows.iter().any(|w| w.key == key) {
                n.nth += 1;
                continue;
            }
            self.windows.push(WindowsEntry {
                key,
                kind: n.kind,
                parent,
            });
            break;
        }
        self.windows.len() - 1
    }

    pub(crate) fn land(&mut self, n: &MenuNode, menu: Option<RowKey>) {
        if let Some(key) = n.key() {
            self.landed.insert(key, menu);
        }
    }
}

impl MenuNode {
    /// The row it is in the columns; `None` for a separator Shell draws itself.
    pub fn key(&self) -> Option<RowKey> {
        let own = self.source.as_ref().map(|source| RowKey::Own {
            source: source.clone(),
            nth: self.nth,
        });
        own.or_else(|| windows_key(self.origin.as_ref(), self.sys_id.as_ref(), self.nth))
    }
}

impl Hidden {
    /// The row it is in the columns.
    pub fn key(&self) -> Option<RowKey> {
        if self.system {
            return windows_key(self.origin.as_ref(), self.sys_id.as_ref(), self.nth);
        }
        Some(RowKey::Own {
            source: self.source.clone(),
            nth: self.nth,
        })
    }
}

fn windows_key(origin: Option<&SysOrigin>, sys_id: Option<&String>, nth: usize) -> Option<RowKey> {
    Some(RowKey::Windows {
        origin: origin?.clone(),
        sys_id: sys_id.cloned(),
        nth,
    })
}

/// An entry with the menu it is a row of.
struct Listed {
    row: Row,
    /// Of one of the user's.
    entry: Option<Entry>,
    /// Index of that menu; `None` is the top level.
    home: Option<usize>,
    /// Index of the menu Windows or the text has it in.
    written: Option<usize>,
    /// Its place among all that shows, top to bottom.
    rank: usize,
    /// A Windows entry that a rule gave a position.
    placed: bool,
    /// The name of one of the user's own when its title comes out empty.
    untitled: Option<String>,
    /// Of a line Shell draws: the entries it is for.
    drawn_for: Vec<usize>,
}

/// The columns of one built menu.
pub struct Columns {
    /// Windows' entries, then the user's in the order of the text, then the lines Shell draws.
    list: Vec<Listed>,
    by_key: HashMap<RowKey, usize>,
}

impl Columns {
    /// Of `tree`, the menu built from `project`.
    pub fn of(project: &Project, tree: &MenuTree) -> Columns {
        let mut all = Columns {
            list: Vec::new(),
            by_key: HashMap::new(),
        };
        for w in &tree.listing.windows {
            let title = match &w.key {
                RowKey::Windows { origin, .. } if w.kind != NodeKind::Separator => {
                    shown_title(&origin.title)
                }
                _ => "separator".to_string(),
            };
            let i = all.add(Some(w.key.clone()), w.kind, title, w.parent);
            all.list[i].placed = tree.listing.placed.contains(&w.key);
        }
        all.add_written(&declarations(project), None);
        all.show(&tree.root, None, &mut Vec::new(), &mut 0);
        all.settle(tree);
        all
    }

    /// The rows of the menu at `path` (empty: the right-click menu); `None` when it isn't there.
    pub fn rows(&self, path: &[RowKey]) -> Option<Vec<Row>> {
        let mut menu = None;
        for key in path {
            let i = *self.by_key.get(key)?;
            let e = &self.list[i];
            if e.row.kind != NodeKind::Menu || e.home != menu {
                return None;
            }
            menu = Some(i);
        }
        Some(self.column(menu))
    }

    /// The path to `source`, through hidden menus too: the menus it is in from the outside in,
    /// then the entry itself. Of an entry that is there twice, the one that shows. `None` for
    /// what isn't a row, such as a rule.
    pub fn path_to(&self, source: &SourceRef) -> Option<Vec<RowKey>> {
        let is_source = |e: &&Listed| match &e.row.key {
            Some(RowKey::Own { source: s, .. }) => is_entry(s, source),
            _ => false,
        };
        let mut found = self.list.iter().filter(is_source);
        let first = found.next()?;
        let e = match first.row.node {
            Some(_) => first,
            None => found.find(|e| e.row.node.is_some()).unwrap_or(first),
        };
        Some(self.path(e))
    }

    /// The path to the row `key` is, as [`Self::path_to`] gives it; `None` when it is gone.
    pub fn path_of(&self, key: &RowKey) -> Option<Vec<RowKey>> {
        self.by_key.get(key).map(|&i| self.path(&self.list[i]))
    }

    /// The row `key` is, in whichever column.
    pub fn row(&self, key: &RowKey) -> Option<&Row> {
        self.by_key.get(key).map(|&i| &self.list[i].row)
    }

    /// The submenus around the row `key`, as written and as they are in the menu.
    pub fn menus_around(&self, key: &RowKey) -> Option<Nesting> {
        let e = &self.list[*self.by_key.get(key)?];
        let written = self.menus_from(e.written, |m| m.written);
        let home = self.menus_from(e.home, |m| m.home);
        let with_entries = |menus: &[usize]| {
            let of = |&i: &usize| match &self.list[i].row.key {
                Some(RowKey::Own { source, .. }) => {
                    Some((source.clone(), self.list[i].entry.clone()?))
                }
                _ => None,
            };
            menus.iter().filter_map(of).collect()
        };
        Some(Nesting {
            written_in: with_entries(&written),
            lands_in: (home != written).then(|| with_entries(&home)),
        })
    }

    /// `menu` and the menus around it, outermost first; `next` is the one around a menu.
    fn menus_from(
        &self,
        mut menu: Option<usize>,
        next: impl Fn(&Listed) -> Option<usize>,
    ) -> Vec<usize> {
        let mut menus = Vec::new();
        while let Some(i) = menu {
            menus.push(i);
            menu = next(&self.list[i]);
        }
        menus.reverse();
        menus
    }

    fn path<'a>(&'a self, mut e: &'a Listed) -> Vec<RowKey> {
        let mut path = Vec::new();
        loop {
            path.extend(e.row.key.clone());
            match e.home {
                Some(menu) => e = &self.list[menu],
                None => break,
            }
        }
        path.reverse();
        path
    }

    fn add(
        &mut self,
        key: Option<RowKey>,
        kind: NodeKind,
        title: String,
        menu: Option<usize>,
    ) -> usize {
        let i = self.list.len();
        if let Some(key) = &key {
            self.by_key.insert(key.clone(), i);
        }
        self.list.push(Listed {
            row: Row {
                key,
                node: None,
                kind,
                title,
                conditional: false,
                hidden: None,
            },
            entry: None,
            home: menu,
            written: menu,
            rank: 0,
            placed: false,
            untitled: None,
            drawn_for: Vec::new(),
        });
        i
    }

    fn add_written(&mut self, decls: &[Decl], menu: Option<usize>) {
        for d in decls {
            let kind = match &d.entry {
                Entry::Item(_) => NodeKind::Item,
                Entry::Menu(_) => NodeKind::Menu,
                Entry::Separator(_) => NodeKind::Separator,
                _ => continue,
            };
            let key = RowKey::Own {
                source: SourceRef {
                    file: d.file.clone(),
                    range: d.entry.syntax().text_range(),
                },
                nth: d.nth,
            };
            let untitled = untitled(&d.entry);
            let title = name_of(&d.entry);
            let i = self.add(Some(key), kind, title, menu);
            self.list[i].entry = Some(d.entry.clone());
            self.list[i].untitled = Some(untitled);
            self.list[i].row.conditional = !conditions(&d.entry).is_empty();
            self.add_written(&d.kids, Some(i));
        }
    }

    /// Notes what shows of `nodes`, which are in `menu`, and where.
    fn show(
        &mut self,
        nodes: &[MenuNode],
        menu: Option<usize>,
        at: &mut Vec<usize>,
        rank: &mut usize,
    ) {
        for (i, n) in nodes.iter().enumerate() {
            at.push(i);
            let known = n.key().and_then(|k| self.by_key.get(&k).copied());
            let e = known.unwrap_or_else(|| self.add(n.key(), n.kind, "separator".into(), menu));
            let listed = &mut self.list[e];
            listed.rank = *rank;
            listed.row.node = Some(NodePath(at.clone()));
            let title = shown_title(&n.title);
            if !title.trim().is_empty() {
                listed.row.title = title;
            } else if let Some(name) = listed.untitled.take() {
                listed.row.title = name;
            }
            let owners = n.drawn_for.iter().filter_map(|k| self.by_key.get(k));
            listed.drawn_for = owners.copied().collect();
            *rank += 1;
            self.show(&n.children, Some(e), at, rank);
            at.pop();
        }
    }

    /// Finds each entry's menu, and why the ones that don't show are left out.
    fn settle(&mut self, tree: &MenuTree) {
        let mut reasons: HashMap<usize, &str> = HashMap::new();
        for h in &tree.hidden {
            if let Some(i) = h.key().and_then(|k| self.by_key.get(&k)) {
                reasons.entry(*i).or_insert(&h.reason);
            }
        }
        // The menu each went to, which for a Windows entry that is hidden isn't its place.
        for (key, menu) in &tree.listing.landed {
            if let Some(&i) = self.by_key.get(key) {
                let menu = menu.as_ref().and_then(|m| self.by_key.get(m));
                self.list[i].home = menu.copied();
            }
        }
        let why: Vec<Option<String>> = (0..self.list.len())
            .map(|i| {
                if self.list[i].row.node.is_some() {
                    return None;
                }
                if let Some(reason) = reasons.get(&i) {
                    return Some(reason.to_string());
                }
                let mut menu = self.list[i].home;
                while let Some(m) = menu {
                    if reasons.contains_key(&m) {
                        let title = &self.list[m].row.title;
                        return Some(format!("inside hidden menu '{title}'"));
                    }
                    menu = self.list[m].home;
                }
                // A line of Windows' own that ended up beside another one is no loss.
                let e = &self.list[i].row;
                let is_line = e.kind == NodeKind::Separator;
                let windows = matches!(e.key, Some(RowKey::Windows { .. }));
                (!(windows && is_line)).then(|| "it isn't in this menu".to_string())
            })
            .collect();
        for (e, why) in self.list.iter_mut().zip(why) {
            e.row.hidden = why;
            if e.row.node.is_none() && matches!(e.row.key, Some(RowKey::Windows { .. })) {
                e.home = e.written;
            }
        }
    }

    /// The rows of `menu`.
    fn column(&self, menu: Option<usize>) -> Vec<Row> {
        let mut shown: Vec<usize> = (0..self.list.len())
            .filter(|&i| self.list[i].home == menu && self.list[i].row.node.is_some())
            .filter(|&i| !self.is_stray(i, menu))
            .collect();
        shown.sort_by_key(|&i| self.list[i].rank);
        self.drop_doubled(&mut shown);

        // What is hidden, by the shown entry it goes after; `None` is before all.
        let mut after: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
        let (mut own, mut windows) = (None, None);
        for (i, e) in self.list.iter().enumerate() {
            let is_own = matches!(e.row.key, Some(RowKey::Own { .. }));
            let last = if is_own { &mut own } else { &mut windows };
            if e.home != menu {
                continue;
            }
            if e.row.hidden.is_some() {
                after.entry(*last).or_default().push(i);
            } else if e.row.node.is_some() && (is_own || (e.written == menu && !e.placed)) {
                *last = Some(i);
            }
        }
        let mut order = after.remove(&None).unwrap_or_default();
        for i in shown {
            order.push(i);
            order.extend(after.remove(&Some(i)).unwrap_or_default());
        }
        order.iter().map(|&i| self.list[i].row.clone()).collect()
    }

    /// Whether `i` is a line drawn for entries that are not in `menu`: one of an `expanded` menu
    /// with a position of its own is drawn away from it, among the rows of the menu around it.
    fn is_stray(&self, i: usize, menu: Option<usize>) -> bool {
        let e = &self.list[i];
        e.row.key.is_none() && !e.drawn_for.iter().any(|&of| self.list[of].home == menu)
    }

    /// Lines Shell draws can end up at an edge or beside another line when the entry between is
    /// in another column.
    fn drop_doubled(&self, shown: &mut Vec<usize>) {
        let sep = |i: &usize| self.list[*i].row.kind == NodeKind::Separator;
        let drawn = |i: &usize| self.list[*i].row.key.is_none();
        let mut kept: Vec<usize> = Vec::new();
        for i in shown.drain(..) {
            if drawn(&i) && kept.last().is_none_or(sep) {
                continue;
            }
            if sep(&i) {
                kept.pop_if(|last| drawn(last));
            }
            kept.push(i);
        }
        kept.pop_if(|last| drawn(last));
        *shown = kept;
    }
}

/// The value of `p` as a label: `text` of a string, else as written.
fn label(p: &Property, text: impl Fn(&str) -> String) -> Option<String> {
    let (PropValue::Expr(value) | PropValue::Block(value)) = p.value() else {
        return None;
    };
    let label = match literal_value(&value) {
        Some(LiteralValue::Str(s)) => text(&s),
        _ => raw(&value),
    };
    Some(as_label(&label)).filter(|l| !l.is_empty())
}

/// What an entry goes by where its title can't be worked out: the written one, else its command,
/// else its kind.
pub(crate) fn name_of(entry: &Entry) -> String {
    written_title(entry).unwrap_or_else(|| untitled(entry))
}

fn written_title(entry: &Entry) -> Option<String> {
    let title = entry.prop("title")?;
    let titled = !matches!(entry, Entry::Separator(_));
    titled.then(|| label(&title, shown_title)).flatten()
}

/// What an entry without a title goes by: its first command, else its kind.
fn untitled(entry: &Entry) -> String {
    let command = || {
        let Entry::Item(item) = entry else {
            return None;
        };
        let in_body = item.command_groups().into_iter().flatten();
        let mut props = entry.props().into_iter().chain(in_body);
        props.find_map(|p| {
            let name = p.canonical();
            let is_command = name == "cmd" || name.starts_with("cmd-");
            is_command.then(|| label(&p, str::to_string)).flatten()
        })
    };
    command().unwrap_or_else(|| entry.kind_name().to_string())
}
