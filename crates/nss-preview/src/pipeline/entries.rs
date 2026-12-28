//! The entries of the config, made into rows.

use crate::matchers::{TypeFilter, menu_path, mode_matches};
use crate::places::{Does, mode_reason, type_reason};
use crate::tree::{MenuNode, NodeKind};
use nss_model::{Entry, title_id};

use super::assemble::first_group_end;
use super::decls::literal_text;
use super::props::{prop_of, raw};
use super::{
    B, Builder, Cond, Decl, HiddenMenu, HiddenNew, Info, MovedNew, Prop, Saved, no_source,
    this_item,
};

/// The ids of the menus a new entry's `menu=` names, from the root; `//` is a `/` in a title.
pub(super) fn menu_ids(dest: &str) -> Vec<String> {
    dest.trim()
        .trim_matches('/')
        .replace("//", "\0")
        .split('/')
        .map(|t| title_id(&t.replace('\0', "/")))
        .filter(|id| !id.is_empty())
        .collect()
}

pub(super) fn menu_mut(list: &mut [B], uid: u32) -> Option<&mut B> {
    list.iter_mut().find_map(|b| {
        if b.uid == uid {
            Some(b)
        } else {
            menu_mut(&mut b.kids, uid)
        }
    })
}

impl<'a> Builder<'a> {
    // ---- step 5: new entries ----

    /// The config's top-level entries, for the menu holding the Windows items `roots`.
    ///
    /// They are evaluated as one block, so a top-level entry's `this.count` counts only the
    /// Windows items, not the config's earlier top-level entries (the user's taskbar.nss shows its
    /// settings menu `where=this.count == 0`, which their Windows 11 taskbar does next to Terminal
    /// and Go To). Inside a new menu, `this.count` is the entries already added to it. Where the
    /// block goes is [`first_group_end`]'s business.
    pub(super) fn top_level_entries(&mut self, decls: &[Decl], roots: &[B]) -> Vec<B> {
        self.top_count = roots.len();
        self.top_at = first_group_end(roots);
        let mut block = Vec::new();
        self.add_decls(decls, &mut block, None, 0);
        block
    }

    /// Logs the entries of `decls` as left out, with everything in them.
    pub(super) fn skip_new(&mut self, decls: &[Decl], why: &str) {
        for d in decls {
            let kind = match d.entry {
                Entry::Item(_) => NodeKind::Item,
                Entry::Menu(_) => NodeKind::Menu,
                Entry::Separator(_) => NodeKind::Separator,
                _ => continue,
            };
            let title = match prop_of(&d.entry, "title") {
                Prop::Val(n) => literal_text(&n).unwrap_or_else(|| raw(&n)),
                _ => String::new(),
            };
            let source = Self::source_of(&d.file, &d.entry);
            let mut n = MenuNode::new(kind, title);
            n.source = Some(source.clone());
            n.nth = d.nth;
            self.hide(source, why.to_string(), &n);
        }
    }

    pub(super) fn add_decls(
        &mut self,
        decls: &[Decl],
        out: &mut Vec<B>,
        parent_title: Option<&str>,
        level: u32,
    ) {
        let mut saved = Saved::new();
        for d in decls {
            match &d.entry {
                Entry::VarDecl(_) if level > 0 => self.declare_var(&d.entry, &mut saved),
                Entry::Item(_) | Entry::Menu(_) | Entry::Separator(_) => {
                    self.add_one(d, out, parent_title, level);
                }
                _ => {}
            }
        }
        self.restore(saved);
    }

    pub(super) fn add_one(
        &mut self,
        d: &Decl,
        out: &mut Vec<B>,
        parent_title: Option<&str>,
        level: u32,
    ) {
        let entry = &d.entry;
        let kind = match entry {
            Entry::Menu(_) => NodeKind::Menu,
            Entry::Separator(_) => NodeKind::Separator,
            _ => NodeKind::Item,
        };
        let source = Self::source_of(&d.file, entry);
        let mut n = MenuNode::new(kind, "");
        n.source = Some(source.clone());
        n.nth = d.nth;
        let mut b = self.node(n);
        // The written title names the entry if a filter leaves it out; it is replaced below.
        let written_title = match prop_of(entry, "title") {
            Prop::Val(n) if kind != NodeKind::Separator => Some(n),
            _ => None,
        };
        if let Some(n) = &written_title {
            b.n.title = literal_text(n).unwrap_or_else(|| raw(n));
        }
        // See `add_top_level`: the top level holds the Windows items while its entries are
        // evaluated; a new menu holds the entries added to it so far.
        let (pos, count) = if level == 0 {
            (self.top_at + out.len(), self.top_count)
        } else {
            (out.len(), out.len())
        };
        let info = Info {
            pos,
            count,
            level,
            parent_title: parent_title.map(str::to_string),
        };
        let target = self.scenario.target;

        let types = match prop_of(entry, "type") {
            Prop::Val(n) => {
                let t = literal_text(&n);
                if t.is_none() {
                    let label = self.label(&d.file, source.range);
                    self.notes.push(format!(
                        "`type` at {label} is not a literal and was ignored"
                    ));
                }
                t
            }
            _ => None,
        };
        let filter = TypeFilter::written(types.as_deref(), level > 0);
        if !filter.matches(&target) {
            let reason = format!("it {}", type_reason(&filter, target, Does::Show));
            self.leave_out(entry, reason, &b.n, &info);
            return;
        }

        self.set_this(&b.n, &info);
        // An undetermined `mode` keeps the entry (and notes why).
        let mode = match prop_of(entry, "mode") {
            Prop::Val(n) => self.value_of(&n, &mut b, "mode").map(|v| v.to_text()),
            // Inside a menu, an entry without `mode` follows its menu.
            _ if level > 0 => None,
            _ => Some("single".to_string()),
        };
        if let Some(text) = mode
            && !mode_matches(Some(&text), self.scenario)
        {
            let reason = format!("it {}", mode_reason(&text, self.scenario, Does::Show));
            self.leave_out(entry, reason, &b.n, &info);
            return;
        }
        if let Some(reason) = self.apply_find(entry, &mut b) {
            self.leave_out(entry, reason, &b.n, &info);
            return;
        }

        if let Some(n) = &written_title {
            b.n.title.clear();
            self.eval_title(n, &mut b);
        }
        self.set_this(&b.n, &info);
        if let Prop::Val(w) = prop_of(entry, "where") {
            match self.cond(&w) {
                Cond::Yes => b.n.evaluated.push(("where".into(), "✓".into())),
                Cond::No => {
                    b.n.evaluated.push(("where".into(), "✗".into()));
                    let reason = format!("Only when: {} is false", raw(&w));
                    self.leave_out(entry, reason, &b.n, &info);
                    return;
                }
                Cond::Unknown(r) => {
                    b.n.evaluated
                        .push(("where".into(), format!("can't evaluate: {r}")));
                    b.n.undetermined.push(format!("where: {r}"));
                }
                Cond::SideEffect => {
                    b.n.evaluated
                        .push(("where".into(), "side effect skipped".into()));
                    b.n.side_effect = true;
                }
            }
        }

        if let Some(why) = self.apply_props(entry, &mut b, false, true) {
            self.leave_out(entry, why, &b.n, &info);
            return;
        }
        if let Entry::Menu(_) = entry {
            self.set_this(&b.n, &info);
            let title = b.n.title.clone();
            let mut kids = Vec::new();
            if !b.n.expanded {
                self.popups.push(title.clone());
            }
            self.add_decls(&d.kids, &mut kids, Some(&title), level + 1);
            if !b.n.expanded {
                self.popups.pop();
            }
            b.kids = kids;
        }
        // Shell doesn't move separators.
        let dest = b.place.menu.take();
        match dest.filter(|m| kind != NodeKind::Separator && !menu_path(m).is_empty()) {
            Some(dest) => self.moved_new.push(MovedNew {
                ids: menu_ids(&dest),
                dest: dest.trim().to_string(),
                written_in: self.popups.last().cloned(),
                b,
            }),
            None => out.push(b),
        }
    }

    /// Hides the new entry `n`, and notes the menu its `menu=` names for the columns.
    fn leave_out(&mut self, entry: &Entry, reason: String, n: &MenuNode, info: &Info) {
        let source = n.source.clone().unwrap_or_else(no_source);
        self.hide(source, reason, n);
        let Prop::Val(menu) = prop_of(entry, "menu") else {
            return;
        };
        // Shell doesn't move separators.
        if n.kind != NodeKind::Separator
            && let Some(key) = n.key()
        {
            let menu = match literal_text(&menu) {
                Some(text) => HiddenMenu::Text(text),
                None => HiddenMenu::Computed(Box::new((menu, this_item(n, info), self.ev.clone()))),
            };
            self.hidden_new.push(HiddenNew { key, menu });
        }
    }

    /// Finds the menus the `menu=` of hidden entries name; one that isn't there leaves its entry
    /// where it is written.
    pub(super) fn place_hidden(&mut self) {
        for h in std::mem::take(&mut self.hidden_new) {
            let named = match h.menu {
                HiddenMenu::Text(text) => text,
                HiddenMenu::Computed(computed) => {
                    let (menu, this, mut ev) = *computed;
                    self.ctx.this.replace(Some(this));
                    let out = ev.eval(&menu);
                    if out.undetermined.is_some() {
                        continue;
                    }
                    out.value.to_text()
                }
            };
            let ids = menu_ids(&named);
            if let Some((_, menu)) = self.menus.iter().find(|(at, _)| *at == ids) {
                self.listing.landed.insert(h.key, Some(menu.clone()));
            }
        }
    }

    // ---- step 6: placement ----

    /// Puts the items rules moved into Windows' own submenus where they go; the rest of
    /// `self.moved` is for the config's menus.
    pub(super) fn settle_moved(&mut self, roots: &mut [B]) {
        let mut pending = std::mem::take(&mut self.moved);
        let mut i = 0;
        while i < pending.len() {
            let Some(&uid) = self.sys_menus.get(&pending[i].0) else {
                i += 1;
                continue;
            };
            let (dest, b) = pending.remove(i);
            // The submenu may itself be on its way to another menu.
            let home = menu_mut(roots, uid).or_else(|| {
                pending
                    .iter_mut()
                    .find_map(|(_, m)| menu_mut(std::slice::from_mut(m), uid))
            });
            match home {
                Some(m) => {
                    self.listing.land(&b.n, m.n.key());
                    m.kids.push(b);
                }
                None => self.lost(&b, &dest),
            }
        }
        self.moved = pending;
    }

    /// An entry whose `menu=` names no menu on show: Shell leaves it out.
    pub(super) fn lost(&mut self, b: &B, dest: &str) {
        let rule = b.n.modified_by.last().filter(|_| b.n.source.is_none());
        let reason = match rule {
            Some(rule) => {
                self.no_menu.insert(dest.to_string());
                let label = self.label(&rule.file, rule.range);
                format!("moved by a rule ({label}) to '{dest}', which isn't in this menu")
            }
            None => format!("its Parent menu names '{dest}', which isn't in this menu"),
        };
        let title = b.n.title.replace('&', "");
        self.notes.push(format!("'{title}' is not shown: {reason}"));
        let source =
            b.n.source
                .clone()
                .or_else(|| b.n.modified_by.last().cloned())
                .unwrap_or_else(no_source);
        self.hide(source, reason, &b.n);
    }
}
