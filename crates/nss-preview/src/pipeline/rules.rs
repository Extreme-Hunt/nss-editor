//! `modify` and `remove`: reading them and running them over the items.

use crate::columns::name_of;
use crate::matchers::{FindPattern, TypeFilter, in_matches, menu_path, mode_matches};
use crate::places::{Does, inside_hidden, mode_reason, type_reason};
use crate::tree::{MenuNode, NodeKind, RuleLog, SourceRef};
use nss_eval::Value;
use nss_model::Entry;

use super::decls::literal_text;
use super::props::{prop_of, raw};
use super::{Applied, B, Builder, Cond, Decl, Info, Inherit, Prop, Rule, RuleState, Saved, join};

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
            },
            has_find: false,
            has_where: false,
            find_hits: 0,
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
                "is left out by its `where`".to_string()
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
                "`{kind}` at {label} was skipped: it has neither `find` nor `where`"
            ));
            self.rules[log].log.skipped = Some("it has neither find nor where".to_string());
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
        for rule in rules {
            let mut saved = Saved::new();
            for (name, value) in &rule.vars {
                self.declare(&mut saved, name, value.clone());
            }
            let mut i = 0;
            while i < list.len() {
                let info = Info {
                    pos: i,
                    count: list.len(),
                    level,
                    parent_title: parent.map(|(title, _)| title.to_string()),
                };
                match self.rule_node(rule, &mut list[i], &info, parent.map(|(_, path)| path)) {
                    Applied::Stays => i += 1,
                    Applied::Hide(reason) => {
                        let b = list.remove(i);
                        self.hide(rule.source.clone(), reason, &b.n);
                    }
                    Applied::Move(dest) => {
                        let b = list.remove(i);
                        if dest.is_empty() {
                            self.listing.land(&b.n, None);
                            self.to_root.push(b);
                        } else {
                            self.moved.push((dest, b));
                        }
                    }
                }
            }
            self.restore(saved);
        }
    }

    /// Applies the rule to `b` when it matches. Its filters see the item as Windows named it, not
    /// as an earlier rule renamed it. `parent` is the path of the menu it is in.
    pub(super) fn rule_node(
        &mut self,
        rule: &Rule,
        b: &mut B,
        info: &Info,
        parent: Option<&str>,
    ) -> Applied {
        if b.n.kind == NodeKind::Separator {
            return Applied::Stays;
        }
        let title = match &b.n.origin {
            Some(o) => o.title.clone(),
            None => b.n.title.clone(),
        };
        if let Some(f) = &rule.find {
            if !f.matches(&title) {
                return Applied::Stays;
            }
            self.rules[rule.log].find_hits += 1;
        }
        if !in_matches(&rule.in_pattern, parent) {
            return Applied::Stays;
        }
        // Below the top level Shell only moves what a `find` named.
        if parent.is_some()
            && rule.find.is_none()
            && !matches!(prop_of(&rule.entry, "menu"), Prop::Absent)
        {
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
                    b.n.undetermined.push(format!("where: {r}"));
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
            return Applied::Hide(format!("removed by `remove` ({})", rule.label));
        }
        if self.apply_props(&rule.entry, b, true, false).is_some() {
            return Applied::Hide(format!("hidden by modify ({})", rule.label));
        }
        match b.place.menu.take().map(|m| menu_path(&m)) {
            Some(dest) if dest != parent.unwrap_or_default() => Applied::Move(dest),
            _ => Applied::Stays,
        }
    }
}
