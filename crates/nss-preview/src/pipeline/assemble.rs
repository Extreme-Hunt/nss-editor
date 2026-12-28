//! Rows in the order Shell puts them in, with separators and icons settled.

use crate::columns::RowKey;
use crate::matchers::FindPattern;
use crate::tree::{MenuNode, NodeKind};
use nss_eval::Value;
use nss_model::title_id;

use super::{B, Builder, Pos, Spot, join, no_source, path_of};

/// Replaces `image=inherit` (or `parent`) with the image of the menu the node is in. A menu
/// without an image passes its own parent's on only when it is `expanded` (spliced inline);
/// otherwise there is nothing to inherit and the node has no icon.
pub(super) fn inherit_images(list: &mut [B], parent: Option<&Value>) {
    for b in list {
        let n = &mut b.n;
        if let Some(Value::Str(s)) = &n.image
            && (s.eq_ignore_ascii_case("inherit") || s.eq_ignore_ascii_case("parent"))
        {
            n.image = parent.cloned();
        }
        let passed = match &n.image {
            Some(v) => Some(v.clone()),
            None if n.expanded => parent.cloned(),
            None => None,
        };
        inherit_images(&mut b.kids, passed.as_ref());
    }
}

/// Collapses consecutive separators and trims leading and trailing ones from one level. Returns
/// those it took out, each with the reason.
pub(super) fn collapse_nodes(list: &mut Vec<MenuNode>) -> Vec<(MenuNode, &'static str)> {
    let mut dropped = Vec::new();
    let mut kept: Vec<MenuNode> = Vec::new();
    for n in std::mem::take(list) {
        if n.kind != NodeKind::Separator {
            kept.push(n);
            continue;
        }
        match kept.last_mut() {
            None => dropped.push((n, "nothing shows above this line")),
            // A written separator outlasts one drawn for `sep=`.
            Some(p) if p.generated && !n.generated => *p = n,
            Some(p) if p.generated => p.drawn_for.extend(n.drawn_for),
            Some(p) if p.kind == NodeKind::Separator => {
                dropped.push((n, "there already is a line above it"));
            }
            Some(_) => kept.push(n),
        }
    }
    while let Some(n) = kept.pop_if(|n| n.kind == NodeKind::Separator) {
        dropped.push((n, "nothing shows below this line"));
    }
    *list = kept;
    dropped
}

/// The same for Windows' items at every level, before the config's join them.
pub(super) fn collapse_separators(list: &mut Vec<B>, dropped: &mut Vec<MenuNode>) {
    let mut kept: Vec<B> = Vec::new();
    for mut b in std::mem::take(list) {
        collapse_separators(&mut b.kids, dropped);
        let sep = b.n.kind == NodeKind::Separator;
        let after_sep_or_start = kept.last().is_none_or(|p| p.n.kind == NodeKind::Separator);
        if sep && after_sep_or_start {
            dropped.push(b.n);
            continue;
        }
        kept.push(b);
    }
    while let Some(b) = kept.pop_if(|b| b.n.kind == NodeKind::Separator) {
        dropped.push(b.n);
    }
    *list = kept;
}

/// Where the config's entries without a position go in the top level (`pos=auto`): when the menu
/// has Windows items, after the first group of them (the rows up to and including the first
/// separator); otherwise at the end. Derived from the user's Windows 11 folder-background
/// screenshot (2026-12-09: View, Sort by, Group by, Refresh, separator, then Shell's entries,
/// then Paste ...). Shell's source looks for the separator nearest the middle instead, and
/// starts at the top on the taskbar; the screenshot wins.
pub(super) fn first_group_end(list: &[B]) -> usize {
    list.iter()
        .position(|b| b.n.kind == NodeKind::Separator)
        .map_or(list.len(), |sep| sep + 1)
}

/// Entries of an `expanded` menu are entries of the menu around it, so one with a position of its
/// own is placed there.
pub(super) fn hoist(list: Vec<B>) -> Vec<B> {
    let mut out = Vec::with_capacity(list.len());
    for mut b in list {
        let mut placed = Vec::new();
        if b.n.expanded {
            let (own, stay) = hoist(std::mem::take(&mut b.kids))
                .into_iter()
                .partition(|k| !matches!(k.place.pos, None | Some(Pos::Auto)));
            (placed, b.kids) = (own, stay);
        }
        out.push(b);
        out.extend(placed);
    }
    out
}

/// How many rows `b` is: an `expanded` menu is its entries.
pub(super) fn rows(b: &B) -> usize {
    if b.n.expanded {
        b.kids.iter().map(rows).sum()
    } else {
        1
    }
}

/// Inserts `b` before row `at`, or at the end when there are not that many.
pub(super) fn insert_row(list: &mut Vec<B>, mut at: usize, b: B) {
    for i in 0..list.len() {
        if at == 0 {
            list.insert(i, b);
            return;
        }
        let n = rows(&list[i]);
        if at < n {
            insert_row(&mut list[i].kids, at, b);
            return;
        }
        at -= n;
    }
    list.push(b);
}

/// The row of the first entry whose title matches `pattern`, its first alternative first.
pub(super) fn row_matching(list: &[B], pattern: &str) -> Option<usize> {
    fn walk(list: &[B], p: &FindPattern, row: &mut usize) -> bool {
        list.iter().any(|b| {
            if b.n.expanded {
                return walk(&b.kids, p, row);
            }
            let hit = b.n.kind != NodeKind::Separator && p.matches(&b.n.title);
            *row += usize::from(!hit);
            hit
        })
    }
    pattern.split('|').find_map(|alt| {
        let mut row = 0;
        walk(list, &FindPattern::parse(alt), &mut row).then_some(row)
    })
}

/// Shell's order for one menu (`OnInitMenuPopup`): the groups are joined first (new top, Windows
/// top and auto, new auto, bottoms, middles), then the entries with a number or an `indexof`
/// are inserted one at a time into the list so far, new ones before Windows' own. Separators
/// from `sep=` come later and don't count.
pub(super) fn in_order(sys: Vec<B>, new: Vec<B>, top_level: bool) -> Vec<B> {
    #[derive(Default)]
    struct Groups {
        top: Vec<B>,
        auto: Vec<B>,
        middle: Vec<B>,
        bottom: Vec<B>,
        custom: Vec<(Pos, B)>,
    }
    let groups = |list: Vec<B>| {
        let mut g = Groups::default();
        for b in list {
            match b.place.pos.clone() {
                None | Some(Pos::Auto) => g.auto.push(b),
                Some(Pos::Top) => g.top.push(b),
                Some(Pos::Middle) => g.middle.push(b),
                Some(Pos::Bottom) => g.bottom.push(b),
                Some(pos) => g.custom.push((pos, b)),
            }
        }
        g
    };
    let (sys, new) = (groups(sys), groups(new));
    let mut list = new.top;
    list.extend(sys.top);
    list.extend(sys.auto);
    let at = if top_level {
        first_group_end(&list)
    } else {
        list.len()
    };
    list.splice(at..at, new.auto);
    list.extend(sys.bottom);
    list.extend(new.bottom);
    for middle in [sys.middle, new.middle] {
        let half = list.iter().map(rows).sum::<usize>() / 2;
        for (i, b) in middle.into_iter().enumerate() {
            insert_row(&mut list, half + i, b);
        }
    }
    for (pos, b) in new.custom.into_iter().chain(sys.custom) {
        let at = match pos {
            Pos::Index(n) => usize::try_from(n).unwrap_or(usize::MAX),
            Pos::After(n, title, fallback) => match (row_matching(&list, &title), *fallback) {
                (Some(row), _) => {
                    let row = i64::try_from(row).unwrap_or(i64::MAX);
                    usize::try_from(row.saturating_add(n)).unwrap_or(0)
                }
                (None, Pos::Top) => 0,
                (None, Pos::Middle) => list.iter().map(rows).sum::<usize>() / 2,
                (None, _) => usize::MAX,
            },
            _ => usize::MAX,
        };
        insert_row(&mut list, at, b);
    }
    list
}

impl<'a> Builder<'a> {
    /// One menu's entries in order, submenus filled: `sys` are the Windows items it has, `new` the
    /// config's and `arrived` the Windows items rules moved to it, which Shell places with the
    /// config's.
    pub(super) fn assemble(
        &mut self,
        mut sys: Vec<B>,
        new: Vec<B>,
        arrived: Vec<B>,
        spot: &Spot,
    ) -> Vec<B> {
        let mut new = hoist(new);
        let (here, rest) = std::mem::take(&mut self.moved_new)
            .into_iter()
            .partition(|m| !spot.ids.is_empty() && m.ids == spot.ids);
        self.moved_new = rest;
        for m in here {
            self.listing.land(&m.b.n, spot.menu.clone());
            if let Some(menu) = &m.written_in {
                self.notes.push(format!(
                    "'{}' shows in '{}' only once '{menu}', where it is written, was opened",
                    m.b.n.title.replace('&', ""),
                    m.dest,
                ));
            }
            new.push(m.b);
        }
        if let Some(menu) = &spot.menu {
            self.menus.push((spot.ids.clone(), menu.clone()));
        }
        for b in &arrived {
            self.listing.land(&b.n, spot.menu.clone());
        }
        for b in &sys {
            if !matches!(b.place.pos, None | Some(Pos::Auto)) {
                self.listing.placed.extend(b.n.key());
            }
        }
        new.extend(arrived);
        for b in sys.iter_mut().chain(&mut new) {
            self.fill(b, spot);
        }
        let list = in_order(sys, new, spot.ids.is_empty());
        self.with_separators(list)
    }

    /// Fills the submenu `b`, which is in the menu `spot`.
    pub(super) fn fill(&mut self, b: &mut B, spot: &Spot) {
        if b.n.kind != NodeKind::Menu {
            return;
        }
        let kids = std::mem::take(&mut b.kids);
        let title = path_of(std::slice::from_ref(&b.n.title));
        if b.n.expanded {
            // Its entries belong to the menu around it. Shell starts the paths of the submenus
            // among them with this menu's title alone.
            let inner = Spot {
                ids: spot.ids.clone(),
                prefix: title,
                menu: spot.menu.clone(),
            };
            let mut kids = kids;
            for k in &mut kids {
                self.fill(k, &inner);
            }
            b.kids = self.with_separators(kids);
            return;
        }
        let system = b.n.source.is_none();
        let id = b.n.sys_id.clone().unwrap_or_else(|| title_id(&b.n.title));
        let path = if system {
            title
        } else {
            join(&spot.prefix, &b.n.title)
        };
        let (here, rest) = std::mem::take(&mut self.moved)
            .into_iter()
            .partition(|(dest, _)| *dest == path);
        self.moved = rest;
        let inner = Spot {
            ids: [spot.ids.as_slice(), &[id]].concat(),
            prefix: path,
            menu: b.n.key(),
        };
        let arrived = here.into_iter().map(|(_, b)| b).collect();
        let (sys, new) = if system {
            (kids, Vec::new())
        } else {
            (Vec::new(), kids)
        };
        b.kids = self.assemble(sys, new, arrived, &inner);
    }

    /// `list` with the separators its entries' `sep=` ask for; doubled ones go in `finish`.
    pub(super) fn with_separators(&mut self, list: Vec<B>) -> Vec<B> {
        let mut out = Vec::with_capacity(list.len());
        for b in list {
            let (before, after) = b.place.sep.unwrap_or_default();
            let of = b.n.key();
            if before {
                out.push(self.drawn_separator(of.clone()));
            }
            out.push(b);
            if after {
                out.push(self.drawn_separator(of));
            }
        }
        out
    }

    /// The line drawn for the `sep=` of the entry `of`.
    pub(super) fn drawn_separator(&mut self, of: Option<RowKey>) -> B {
        let mut n = MenuNode::new(NodeKind::Separator, "");
        n.generated = true;
        n.drawn_for.extend(of);
        self.node(n)
    }

    // ---- step 7: final tree ----

    pub(super) fn finish(&mut self, list: Vec<B>) -> Vec<MenuNode> {
        let mut out = Vec::new();
        for mut b in list {
            let blank = b.n.kind != NodeKind::Separator
                && b.n.title.is_empty()
                && b.n.image.is_none()
                && !b.n.image_from_cmd;
            if blank {
                self.hide(
                    b.n.source
                        .clone()
                        .or_else(|| b.n.modified_by.first().cloned())
                        .unwrap_or_else(no_source),
                    "no title or image".to_string(),
                    &b.n,
                );
                continue;
            }
            b.n.children = self.finish(std::mem::take(&mut b.kids));
            // A submenu with nothing visible left in it is not shown (R10).
            if b.n.kind == NodeKind::Menu && b.n.children.is_empty() {
                let source = b.n.source.clone().unwrap_or_else(no_source);
                self.hide(source, "empty menu".to_string(), &b.n);
                continue;
            }
            out.push(b.n);
        }
        for (n, why) in collapse_nodes(&mut out) {
            // Windows' own follow from what the rules did to the entries around them.
            if let Some(source) = &n.source {
                self.hide(source.clone(), why.to_string(), &n);
            }
        }
        out
    }
}
