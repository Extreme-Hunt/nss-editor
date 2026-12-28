//! `modify` and `remove`: reading them and running them over the items.

use crate::columns::name_of;
use crate::layout::shown_title;
use crate::matchers::{FindPattern, TypeFilter, in_matches, menu_path, mode_matches};
use crate::places::{Does, inside_hidden, mode_reason, type_reason};
use crate::tree::{MenuNode, NodeKind, RuleLog, SourceRef};
use nss_eval::Value;
use nss_model::Entry;

use std::collections::HashSet;

use super::decls::literal_text;
use super::props::{prop_of, raw};
use super::{Applied, B, Builder, Cond, Decl, Info, Inherit, Prop, Rule, RuleState, Saved, join};

pub(super) const RIGHT_CLICK_MENU: &str = "the right-click menu";

/// An entry of Windows that a rule took out of the menu it was in.
#[derive(Clone)]
pub(super) struct Gone {
    n: MenuNode,
    info: Info,
    /// The rule: `shell.nss:3`.
    by: String,
    /// The menu it moved to, as written; `None` when it was hidden.
    dest: Option<String>,
}

impl Gone {
    fn new(n: &MenuNode, rule: &Rule, info: Info, dest: Option<String>) -> Gone {
        Gone {
            n: n.clone(),
            info,
            by: rule.label.clone(),
            dest,
        }
    }

    /// What became of it, as `<rule> hides <title>` or `<rule> moved <title> to 'Mine'`.
    fn told(&self, title: &str, no_menu: &HashSet<String>) -> String {
        let by = format!("an earlier rule ({})", self.by);
        let Some(dest) = &self.dest else {
            return format!("{by} hides{title}");
        };
        let path = menu_path(dest);
        match dest.trim().trim_matches('/') {
            "" => format!("{by} moved{title} to {RIGHT_CLICK_MENU}"),
            dest if no_menu.contains(&path) => {
                format!("{by} moved{title} to '{dest}', which isn't in this menu")
            }
            dest => format!("{by} moved{title} to '{dest}'"),
        }
    }

    /// Why a rule that would change it comes too late.
    pub(super) fn why(&self, no_menu: &HashSet<String>) -> String {
        let title = shown(original_title(&self.n));
        self.told(&format!(" '{title}'"), no_menu)
    }

    /// Why a rule whose `where` leaves it out doesn't change it.
    pub(super) fn why_unmet(&self, no_menu: &HashSet<String>) -> String {
        let title = shown(original_title(&self.n));
        let told = self.told("", no_menu);
        format!("Only when isn't met for '{title}', which {told}")
    }
}

/// The title Windows gave `n`, which is what a rule sees.
fn original_title(n: &MenuNode) -> &str {
    n.origin.as_ref().map_or(&n.title, |o| &o.title)
}

fn shown(title: &str) -> String {
    shown_title(title).trim().to_string()
}

/// Why `find` doesn't find what has such a name among `nodes`: an entry of the user, or one that
/// was renamed.
fn other_with_name(find: &FindPattern, nodes: &[MenuNode]) -> Option<String> {
    nodes.iter().find_map(|n| {
        let is_named = n.kind != NodeKind::Separator && find.matches(&n.title);
        // One of Windows that `find` does match is no other.
        if is_named && (n.source.is_some() || !find.matches(original_title(n))) {
            let title = shown(&n.title);
            return Some(match n.source.is_some() {
                true => {
                    format!("'{title}' is an entry of your own; rules only change Windows' entries")
                }
                false => {
                    let windows = shown(original_title(n));
                    format!(
                        "another rule renames '{windows}' to '{title}'; rules find it as \
                         '{windows}'"
                    )
                }
            });
        }
        other_with_name(find, &n.children)
    })
}

impl<'a> Builder<'a> {
    /// Starts the log of the rule at `source`; returns its index.
    pub(super) fn log_rule(&mut self, source: &SourceRef, skipped: Option<String>) -> usize {
        self.rules.push(RuleState {
            log: RuleLog {
                source: source.clone(),
                skipped,
                applied: Vec::new(),
                idle: None,
                evaluated: Vec::new(),
                on: None,
            },
            has_find: false,
            has_where: false,
            in_pattern: String::new(),
            find_hits: 0,
            reached: false,
            needs_find: false,
            too_late: None,
            too_late_unmet: None,
            unreachable: None,
            where_counts: [0; 3],
        });
        self.rules.len() - 1
    }

    /// Logs every rule in `decls` (and in the menus among them) as not run.
    pub(super) fn skip_rules(&mut self, decls: &[Decl], why: &str) {
        for d in decls {
            match &d.entry {
                Entry::Modify(_) | Entry::Remove(_) => {
                    let source = Self::source_of(&d.file, &d.entry);
                    self.log_rule(&source, Some(why.to_string()));
                }
                Entry::Menu(_) => self.skip_rules(&d.kids, why),
                _ => {}
            }
        }
    }

    // ---- step 4: modify / remove ----

    /// Reads the rules among `decls` in file order. `inherit` is `Some` inside a menu body: the
    /// menu's literal `type` and `mode`; `count` is how many Windows items the top level has.
    pub(super) fn read_rules(
        &mut self,
        decls: &[Decl],
        count: usize,
        inherit: Option<&Inherit>,
        out: &mut Vec<Rule>,
    ) {
        let mut saved = Saved::new();
        let scope = self.scope.len();
        for d in decls {
            match &d.entry {
                Entry::VarDecl(v) if inherit.is_some() => {
                    self.clear_this();
                    self.declare_var(&d.entry, &mut saved);
                    let name = v.name();
                    let value = self.ev.var(&name).cloned().unwrap_or(Value::Null);
                    self.scope.push((name, value));
                }
                Entry::Modify(_) | Entry::Remove(_) => out.extend(self.read_rule(d, inherit)),
                Entry::Menu(_) => self.menu_rules(d, count, inherit, out),
                _ => {}
            }
        }
        self.scope.truncate(scope);
        self.restore(saved);
    }

    /// Reads the rules inside a menu body, unless the menu itself is filtered out (R9).
    pub(super) fn menu_rules(
        &mut self,
        d: &Decl,
        count: usize,
        outer: Option<&Inherit>,
        out: &mut Vec<Rule>,
    ) {
        let entry = &d.entry;
        let label = self.label(&d.file, entry.syntax().text_range());
        self.clear_this();
        let own_type = match prop_of(entry, "type") {
            Prop::Val(n) => match literal_text(&n) {
                Some(t) => Some(t),
                None => {
                    self.notes.push(format!(
                        "`type` at {label} is not a literal and was ignored"
                    ));
                    None
                }
            },
            _ => None,
        };
        let mode = match prop_of(entry, "mode") {
            Prop::Val(n) => {
                let out = self.ev.eval(&n);
                out.undetermined.is_none().then(|| out.value.to_text())
            }
            _ => None,
        };
        let inherit = Inherit {
            type_text: own_type
                .clone()
                .or_else(|| outer.and_then(|o| o.type_text.clone())),
            mode: mode.clone().or_else(|| outer.and_then(|o| o.mode.clone())),
        };
        let filter = TypeFilter::written(own_type.as_deref(), outer.is_some());
        let type_ok = filter.matches(&self.scenario.target);
        let mode_ok = match (&mode, outer) {
            (Some(m), _) => mode_matches(Some(m), self.scenario),
            (None, Some(_)) => true,
            (None, None) => mode_matches(None, self.scenario),
        };
        let mut where_ok = true;
        if type_ok
            && mode_ok
            && let Prop::Val(w) = prop_of(entry, "where")
        {
            let title = match prop_of(entry, "title") {
                Prop::Val(t) => literal_text(&t).unwrap_or_else(|| raw(&t)),
                _ => String::new(),
            };
            // A top-level menu sees the Windows items, as when it is added (step 5). Known
            // mismatch: a nested menu sees 0 here, while step 5 gives it the siblings already
            // added. Which siblings are added depends on their own filters, which only step 5
            // evaluates, so this pass cannot know the count.
            let count = if outer.is_none() { count } else { 0 };
            let info = Info {
                pos: 0,
                count,
                level: 0,
                parent_title: None,
            };
            self.set_this(&MenuNode::new(NodeKind::Menu, title), &info);
            where_ok = !matches!(self.cond(&w), Cond::No);
            self.clear_this();
        }
        if !(type_ok && mode_ok && where_ok) {
            self.notes.push(format!(
                "rules inside the menu at {label} were skipped: the menu is filtered out"
            ));
            let why = if !type_ok {
                type_reason(&filter, self.scenario.target, Does::Show)
            } else if !mode_ok {
                // Without one at the top level, it is for one thing.
                let mode = mode.as_deref().unwrap_or("single");
                mode_reason(mode, self.scenario, Does::Show)
            } else {
                "is left out by Only when".to_string()
            };
            let why = inside_hidden(&name_of(entry), &format!("it {why}"));
            self.skip_rules(&d.kids, &why);
            return;
        }
        self.read_rules(&d.kids, count, Some(&inherit), out);
    }

    /// One rule with its filters read; `None` (and logged as skipped) when it does not run in
    /// this scenario.
    pub(super) fn read_rule(&mut self, d: &Decl, inherit: Option<&Inherit>) -> Option<Rule> {
        let entry = &d.entry;
        self.clear_this();
        let source = Self::source_of(&d.file, entry);
        let label = self.label(&d.file, source.range);
        let log = self.log_rule(&source, None);
        let kind = if matches!(entry, Entry::Remove(_)) {
            "remove"
        } else {
            "modify"
        };
        let mut texts = Vec::new();
        for name in ["find", "mode", "in"] {
            match self.text_prop(entry, name) {
                Ok(t) => texts.push(t),
                Err(()) => {
                    self.notes.push(format!(
                        "`{kind}` at {label} was skipped: its `{name}` could not be evaluated"
                    ));
                    self.rules[log].log.skipped =
                        Some(format!("its {name} could not be evaluated"));
                    return None;
                }
            }
        }
        let [find, mode, in_pattern] = [texts.remove(0), texts.remove(0), texts.remove(0)];
        let where_node = match prop_of(entry, "where") {
            Prop::Val(n) => Some(n),
            _ => None,
        };
        // A rule needs a `find` or a `where`; otherwise it would change every item.
        if find.is_none() && where_node.is_none() {
            self.notes.push(format!(
                "`{kind}` at {label} was skipped: it has neither Find nor Only when"
            ));
            self.rules[log].log.skipped = Some("it has neither Find nor Only when".to_string());
            return None;
        }
        let own_type = match prop_of(entry, "type") {
            Prop::Val(n) => {
                let t = literal_text(&n);
                if t.is_none() {
                    self.notes.push(format!(
                        "`type` at {label} is not a literal and was ignored"
                    ));
                }
                t
            }
            _ => None,
        };
        let type_filter = own_type
            .or_else(|| inherit.and_then(|i| i.type_text.clone()))
            .map_or_else(TypeFilter::default, |t| TypeFilter::parse(&t));
        let mode = mode.or_else(|| inherit.and_then(|i| i.mode.clone()));
        if !type_filter.matches(&self.scenario.target) {
            let why = type_reason(&type_filter, self.scenario.target, Does::Apply);
            let why = format!("it {why}");
            self.rules[log].log.skipped = Some(why);
            return None;
        }
        if inherit.is_none() && mode.is_none() {
            self.rules[log].log.on = Some(type_filter);
        }
        // Unlike a new entry, a rule without `mode` runs for any selection.
        if let Some(mode) = &mode
            && !mode_matches(Some(mode), self.scenario)
        {
            let why = format!("it {}", mode_reason(mode, self.scenario, Does::Apply));
            self.rules[log].log.skipped = Some(why);
            return None;
        }
        self.rules[log].has_find = find.is_some();
        self.rules[log].has_where = where_node.is_some();
        self.rules[log].in_pattern = in_pattern.clone().unwrap_or_default();
        Some(Rule {
            log,
            entry: entry.clone(),
            is_remove: matches!(entry, Entry::Remove(_)),
            find: find.map(|f| FindPattern::parse(&f)),
            in_pattern: in_pattern.unwrap_or_default(),
            where_node,
            source,
            label,
            vars: self.scope.clone(),
        })
    }

    /// Runs `rules` over `list` as Shell does: the submenus first, each with every rule, then
    /// this level. An item moved to the top level is there in time for the top level's rules; one
    /// moved anywhere else is out of reach of the later ones. `parent` is the menu's title and
    /// path.
    pub(super) fn run_rules(
        &mut self,
        rules: &[Rule],
        list: &mut Vec<B>,
        parent: Option<(&str, &str)>,
        level: u32,
    ) {
        for b in list.iter_mut().filter(|b| !b.kids.is_empty()) {
            let title = b.n.title.clone();
            let path = join(parent.map_or("", |(_, path)| path), &title);
            self.run_rules(rules, &mut b.kids, Some((&title, &path)), level + 1);
        }
        if level == 0 {
            list.append(&mut self.to_root);
        }
        let mut gone = Vec::new();
        for rule in rules {
            let mut saved = Saved::new();
            for (name, value) in &rule.vars {
                self.declare(&mut saved, name, value.clone());
            }
            let earlier = gone.len();
            let mut i = 0;
            while i < list.len() {
                let info = Info {
                    pos: i,
                    count: list.len(),
                    level,
                    parent_title: parent.map(|(title, _)| title.to_string()),
                };
                match self.rule_node(rule, &mut list[i], &info, parent) {
                    Applied::Stays => i += 1,
                    Applied::Hide(reason) => {
                        let b = list.remove(i);
                        gone.push(Gone::new(&b.n, rule, info, None));
                        self.hide(rule.source.clone(), reason, &b.n);
                    }
                    Applied::Move { dest, written } => {
                        let b = list.remove(i);
                        gone.push(Gone::new(&b.n, rule, info, Some(written)));
                        if dest.is_empty() {
                            self.listing.land(&b.n, None);
                            self.to_root.push(b);
                        } else {
                            self.moved.push((dest, b));
                        }
                    }
                }
            }
            self.look_in_gone(rule, &gone[..earlier], parent);
            self.restore(saved);
        }
    }

    /// Notes when `rule` would have found one of `gone`, which earlier rules took out of the menu
    /// `parent`.
    fn look_in_gone(&mut self, rule: &Rule, gone: &[Gone], parent: Option<(&str, &str)>) {
        let state = &self.rules[rule.log];
        if gone.is_empty() || !state.log.applied.is_empty() || state.too_late.is_some() {
            return;
        }
        // Its `where` may set variables, which only counts when Shell asks it.
        let ev = rule.where_node.is_some().then(|| self.ev.clone());
        for g in gone {
            let title = original_title(&g.n);
            if rule.find.as_ref().is_some_and(|f| !f.matches(title)) {
                continue;
            }
            let was_here = in_matches(&rule.in_pattern, parent.map(|(_, path)| path));
            let dest = g.dest.as_deref().map(menu_path);
            let is_there = dest
                .is_some_and(|d| in_matches(&rule.in_pattern, Some(&*d).filter(|d| !d.is_empty())));
            if !was_here && !is_there {
                self.note_unreachable(rule, title, parent);
                continue;
            }
            self.set_this(&g.n, &g.info);
            if let Some(this) = self.ctx.this.borrow_mut().as_mut() {
                this.title = title.to_string();
            }
            let met = match &rule.where_node {
                Some(w) => self.cond(w),
                None => Cond::Yes,
            };
            let state = &mut self.rules[rule.log];
            match met {
                Cond::Yes => {
                    state.too_late = Some(g.clone());
                    break;
                }
                // Without a `find` it isn't about this entry.
                Cond::No if state.has_find && state.too_late_unmet.is_none() => {
                    state.too_late_unmet = Some(g.clone());
                }
                // It is gone whatever the `where` says.
                Cond::Unknown(_) | Cond::SideEffect if state.has_find => {
                    state.too_late = Some(g.clone());
                }
                _ => {}
            }
        }
        if let Some(ev) = ev {
            self.ev = ev;
        }
    }

    /// Notes that `rule` names the entry `title` of the menu `parent`, where it doesn't look.
    fn note_unreachable(&mut self, rule: &Rule, title: &str, parent: Option<(&str, &str)>) {
        let state = &mut self.rules[rule.log];
        if rule.find.is_none() || state.unreachable.is_some() {
            return;
        }
        let title = shown(title);
        let home = match parent {
            Some((menu, _)) => format!("the submenu '{}'", shown(menu)),
            None => RIGHT_CLICK_MENU.to_string(),
        };
        let place = rule.in_pattern.trim();
        state.unreachable = Some(match menu_path(place).is_empty() {
            true => format!(
                "Windows has '{title}' in {home}; a rule without In only finds entries of \
                 {RIGHT_CLICK_MENU}"
            ),
            false => format!("Windows has '{title}' in {home}, not in '{place}'"),
        });
    }

    /// For the rules that found nothing: what else in the finished menu has such a name.
    pub(super) fn look_for_names(&mut self, rules: &[Rule], root: &[MenuNode]) {
        for rule in rules {
            let state = &mut self.rules[rule.log];
            if let Some(find) = &rule.find
                && state.find_hits == 0
                && state.unreachable.is_none()
            {
                state.unreachable = other_with_name(find, root);
            }
        }
    }

    /// Applies the rule to `b` when it matches. Its filters see the item as Windows named it, not
    /// as an earlier rule renamed it. `menu` is the title and path of the one it is in.
    pub(super) fn rule_node(
        &mut self,
        rule: &Rule,
        b: &mut B,
        info: &Info,
        menu: Option<(&str, &str)>,
    ) -> Applied {
        let parent = menu.map(|(_, path)| path);
        if b.n.kind == NodeKind::Separator {
            return Applied::Stays;
        }
        let title = original_title(&b.n).to_string();
        if let Some(f) = &rule.find {
            if !f.matches(&title) {
                return Applied::Stays;
            }
            self.rules[rule.log].find_hits += 1;
        }
        if !in_matches(&rule.in_pattern, parent) {
            self.note_unreachable(rule, &title, menu);
            return Applied::Stays;
        }
        self.rules[rule.log].reached = true;
        // Below the top level Shell only moves what a `find` named.
        if parent.is_some()
            && rule.find.is_none()
            && !matches!(prop_of(&rule.entry, "menu"), Prop::Absent)
        {
            self.rules[rule.log].needs_find = true;
            return Applied::Stays;
        }
        self.set_this(&b.n, info);
        if let Some(this) = self.ctx.this.borrow_mut().as_mut() {
            this.title = title.clone();
        }
        if let Some(w) = &rule.where_node {
            match self.cond(w) {
                Cond::Yes => self.rules[rule.log].where_counts[0] += 1,
                Cond::No => {
                    self.rules[rule.log].where_counts[1] += 1;
                    return Applied::Stays;
                }
                Cond::Unknown(r) => {
                    self.rules[rule.log].where_counts[2] += 1;
                    b.n.undetermined.push(format!("Only when: {r}"));
                    return Applied::Stays;
                }
                Cond::SideEffect => {
                    self.rules[rule.log].where_counts[2] += 1;
                    b.n.side_effect = true;
                    return Applied::Stays;
                }
            }
        }
        self.rules[rule.log]
            .log
            .applied
            .push(title.replace('&', ""));
        b.n.modified_by.push(rule.source.clone());
        if rule.is_remove {
            return Applied::Hide(format!("removed by a rule ({})", rule.label));
        }
        if self.apply_props(&rule.entry, b, true, false).is_some() {
            return Applied::Hide(format!("hidden by a rule ({})", rule.label));
        }
        match b.place.menu.take().map(|m| (menu_path(&m), m)) {
            Some((dest, written)) if dest != parent.unwrap_or_default() => {
                Applied::Move { dest, written }
            }
            _ => Applied::Stays,
        }
    }
}
