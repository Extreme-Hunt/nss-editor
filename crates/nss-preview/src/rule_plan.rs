//! What hiding, renaming, moving or showing again one of Windows' own entries writes. The rule goes
//! where dragging the entry would put it, and like a drop it is only offered when it was seen to
//! do exactly what was asked.

use crate::columns::RowKey;
use crate::drop::{
    DropPlan, FENCED, RuleAt, RuleChange, Slot, SystemItem, chain, clean_title, entry_of,
    filter_for, is_moved_out, is_only_for, line_of, no_way, path_to, plan_preview_system,
    rule_places,
};
use crate::drop_check::{Expect, Verdict, check_rule};
use crate::drop_edits::DropEdits;
use crate::layout::{NodePath, shown_title};
use crate::pipeline::{PreviewEnv, Prop, literal_text, prop_of};
use crate::places::{Reach, ignored_type, reach};
use crate::tree::{
    Hidden, MenuNode, MenuTree, NodeKind, SourceRef, SysOrigin, is_entry, same_file,
};
use nss_eval::MemoSystem;
use nss_model::edit::map_range;
use nss_model::form::{FieldState, field_state, fields_for};
use nss_model::project::{Project, relative};
use nss_model::{Entry, PropValue, literal_value};
use std::path::PathBuf;

/// What is asked for one of Windows' entries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wish {
    Hide,
    /// Takes the change away that hides it.
    Show,
    /// The title the menu then shows, as it reads there: a `&` is one.
    Title(String),
    /// To slot `index` of the menu at `parent`, as [`crate::DropTarget::Preview`] has it.
    MoveTo {
        parent: NodePath,
        index: usize,
    },
    /// That `rule`, which changes it, applies where the `type` `on` says; see [`rule_reach`].
    On {
        rule: SourceRef,
        on: Option<String>,
    },
}

impl Wish {
    fn refusal(&self) -> &'static str {
        match self {
            Wish::Hide => "Can't hide it: ",
            Wish::Show => "Can't show it again: ",
            Wish::Title(_) => "Can't rename it: ",
            Wish::MoveTo { .. } => "Can't move it: ",
            Wish::On { .. } => "Can't change where the rule applies: ",
        }
    }
}

/// The rule that does `wish` to Windows' entry `item`, or why there is none. `tree` must have been
/// built from `project` as it is now, with `env`: every way to write it is tried and compared with
/// it.
pub fn plan_rule(
    project: &Project,
    tree: &MenuTree,
    env: &PreviewEnv,
    item: &RowKey,
    wish: &Wish,
) -> DropPlan {
    // The menu is built once per attempt: ask Windows each question only once.
    let system = MemoSystem::new(env.system);
    let env = &PreviewEnv {
        system: &system,
        ..*env
    };
    Planner { project, tree, env }.plan_or_refuse(item, wish)
}

/// Why taking one rule away can't show the hidden entry `item` again, as far as the rules say it
/// without a try: `None` when it is worth one.
pub fn why_it_stays_hidden(
    project: &Project,
    tree: &MenuTree,
    env: &PreviewEnv,
    item: &RowKey,
) -> Option<String> {
    let planner = Planner { project, tree, env };
    let hider = planner.hidden(item).and_then(|(item, hidden)| {
        planner.hider(&item, hidden)?;
        Ok(())
    });
    hider.err()
}

/// Where `rule` changes the entry `item`, which it has to be only for. `None` when more than the
/// `type` of the rule says that.
pub fn rule_reach(
    project: &Project,
    tree: &MenuTree,
    env: &PreviewEnv,
    item: &RowKey,
    rule: &SourceRef,
) -> Option<Reach> {
    Planner { project, tree, env }.reach(item, rule)
}

/// The files the rules for `item` would go in: more than one when that depends on what is asked.
/// Tries each action once, so it is not for every frame.
pub fn rule_files(
    project: &Project,
    tree: &MenuTree,
    env: &PreviewEnv,
    item: &RowKey,
) -> Vec<PathBuf> {
    let system = MemoSystem::new(env.system);
    let env = &PreviewEnv {
        system: &system,
        ..*env
    };
    let planner = Planner { project, tree, env };
    let wishes = match planner.shown(item) {
        None => vec![Wish::Show],
        Some((path, n)) => {
            let parent = NodePath(path.0[..path.0.len() - 1].to_vec());
            let to = |index| Wish::MoveTo {
                parent: parent.clone(),
                index,
            };
            let first = path.0.last() == Some(&0);
            vec![
                Wish::Hide,
                Wish::Title(format!("{}...", shown_title(&n.title).trim())),
                to(if first { usize::MAX } else { 0 }),
            ]
        }
    };
    let mut files: Vec<PathBuf> = Vec::new();
    for wish in &wishes {
        let file = match planner.plan_or_refuse(item, wish) {
            DropPlan::EditRule { rule, .. } => rule.file,
            DropPlan::NewModify { at, .. } => at.file().to_path_buf(),
            _ => continue,
        };
        if !files.iter().any(|f| same_file(f, &file)) {
            files.push(file);
        }
    }
    if files.is_empty() {
        let places = rule_places(project, None, false);
        files.extend(places.iter().map(|at| at.file().to_path_buf()));
    }
    files
}

struct Planner<'a> {
    project: &'a Project,
    tree: &'a MenuTree,
    env: &'a PreviewEnv<'a>,
}

/// One of Windows' entries and the rules that change it, with their place in the files.
struct Item<'a> {
    key: &'a RowKey,
    origin: &'a SysOrigin,
    sys_id: Option<&'a str>,
    title: String,
    rules: Vec<(&'a SourceRef, Entry)>,
}

impl<'a> Planner<'a> {
    fn plan_or_refuse(&self, key: &RowKey, wish: &Wish) -> DropPlan {
        self.plan(key, wish)
            .unwrap_or_else(|why| DropPlan::Refused(format!("{}{why}", wish.refusal())))
    }

    fn item<'i>(
        &'i self,
        key: &'i RowKey,
        title: &str,
        rules: &'i [SourceRef],
    ) -> Result<Item<'i>, String> {
        let RowKey::Windows { origin, sys_id, .. } = key else {
            return Err("only Windows' own entries are changed by a rule".into());
        };
        Ok(Item {
            key,
            origin,
            sys_id: sys_id.as_deref(),
            title: shown_title(title).trim().to_string(),
            rules: rules
                .iter()
                .filter_map(|r| Some((r, entry_of(self.project, r)?.1)))
                .collect(),
        })
    }

    /// The entry `key`, which doesn't show.
    fn hidden<'i>(&'i self, key: &'i RowKey) -> Result<(Item<'i>, &'i Hidden), String> {
        let is_it = |h: &&Hidden| h.key().as_ref() == Some(key);
        let hidden = self.tree.hidden.iter().find(is_it);
        let hidden = hidden.ok_or("no rule hides it")?;
        let item = self.item(key, &hidden.title, &hidden.modified_by)?;
        Ok((item, hidden))
    }

    fn plan(&self, key: &RowKey, wish: &Wish) -> Result<DropPlan, String> {
        if *wish == Wish::Show {
            let (item, hidden) = self.hidden(key)?;
            return self.show(&item, hidden);
        }
        if let Wish::On { rule, on } = wish {
            return self.set_reach(key, rule, on.as_ref());
        }
        let (path, node) = self.shown(key).ok_or("it isn't in this menu")?;
        if node.kind == NodeKind::Separator {
            return Err("no rule can find a line".into());
        }
        let item = self.item(key, &node.title, &node.modified_by)?;
        if clean_title(&item.origin.title).is_empty() {
            return Err("it has no title to find it by".into());
        }
        match wish {
            Wish::MoveTo { parent, index } => {
                let slot = Slot::new(self.tree, parent, *index)?;
                let dragged = SystemItem {
                    title: &node.title,
                    sys_id: item.sys_id,
                    modified_by: &node.modified_by,
                    path: &path,
                };
                plan_preview_system(self.project, self.tree, self.env, &dragged, &slot).map_err(
                    |why| match why {
                        why if why == FENCED => "the line there belongs to the entry next to it \
                                                 (sep=); choose the place on its other side"
                            .into(),
                        why => why,
                    },
                )
            }
            Wish::Title(title) => {
                let title = asked_title(title, &item.title)?;
                let change = RuleChange::Title(title.into());
                self.first_right(&item, &path, "title", change, Expect::Titled(title))
            }
            _ => self.first_right(&item, &path, "vis", RuleChange::Hide, Expect::Gone),
        }
    }

    fn set_reach(
        &self,
        key: &RowKey,
        rule: &SourceRef,
        on: Option<&String>,
    ) -> Result<DropPlan, String> {
        let entry = entry_of(self.project, rule).map(|(_, entry)| entry);
        let entry = entry.filter(|e| e.syntax().text_range() == rule.range);
        let entry = entry.ok_or("the file changed; try again")?;
        if let Some(why) = ignored_type(&entry) {
            return Err(why.replacen("Its", "its", 1));
        }
        self.reach(key, rule)
            .ok_or("it isn't only for this entry")?;
        let plan = DropPlan::EditRule {
            rule: rule.clone(),
            change: RuleChange::On(on.cloned()),
        };
        match check_rule(self.project, self.env, self.tree, key, Expect::Same, &plan) {
            Verdict::Right => Ok(plan),
            Verdict::Unwritable(why) => Err(why),
            Verdict::Wrong(..) => Err("this menu would change, too".into()),
        }
    }

    fn reach(&self, key: &RowKey, rule: &SourceRef) -> Option<Reach> {
        let item = match self.shown(key) {
            Some((_, n)) => self.item(key, &n.title, &n.modified_by),
            None => self.hidden(key).map(|(item, _)| item),
        };
        let item = item.ok()?;
        let own = item.rules.iter().find(|(source, _)| *source == rule)?;
        if !self.is_its_own(&item, own) {
            return None;
        }
        let log = self.tree.rules.iter().find(|r| is_entry(&r.source, rule))?;
        let text = match prop_of(&own.1, "type") {
            Prop::Val(value) => literal_text(&value).unwrap_or_default(),
            _ => String::new(),
        };
        let mut reach = reach(log.on.as_ref()?, &text, self.env.scenario.target);
        if ignored_type(&own.1).is_some() {
            // Any choice would write over it.
            reach.others.clear();
        }
        Some(reach)
    }

    /// Where `key` shows.
    fn shown(&self, key: &RowKey) -> Option<(NodePath, &'a MenuNode)> {
        let path = path_to(self.tree, &|n| n.key().as_ref() == Some(key))?;
        let node = *chain(self.tree, &path)?.last()?;
        Some((path, node))
    }

    fn is_its_own(&self, item: &Item, (source, rule): &(&SourceRef, Entry)) -> bool {
        is_only_for(self.tree, source, rule, item.sys_id, &item.origin.title)
    }

    /// The first way to write `change`, which sets `prop`, that does what `expect` says: in a rule
    /// of its own that sets it already, else as a new rule where dragging puts it, else beside
    /// the rules that change the entry. A rule that comes after the one that places it takes that
    /// place away, so before it is right for what must stay where it is.
    fn first_right(
        &self,
        item: &Item,
        path: &NodePath,
        prop: &str,
        change: RuleChange,
        expect: Expect,
    ) -> Result<DropPlan, String> {
        let mut plans: Vec<DropPlan> = Vec::new();
        for own in item.rules.iter().rev() {
            if self.is_its_own(item, own) && is_plain(&own.1, prop) {
                plans.push(DropPlan::EditRule {
                    rule: own.0.clone(),
                    change: change.clone(),
                });
            }
        }
        if let Some(filter) = filter_for(self.env, item.sys_id, item.origin) {
            let shown_in = chain(self.tree, path).unwrap_or_default();
            let menus = &shown_in[..shown_in.len().saturating_sub(1)];
            let last = item.rules.last().map(|(rule, _)| *rule);
            let mut places = rule_places(self.project, last, is_moved_out(item.origin, menus));
            for (rule, _) in item.rules.iter().rev() {
                for at in [RuleAt::Before, RuleAt::After].map(|at| at((*rule).clone())) {
                    if !places.contains(&at) {
                        places.push(at);
                    }
                }
            }
            plans.extend(places.into_iter().map(|at| DropPlan::NewModify {
                at,
                filter: filter.clone(),
                change: change.clone(),
            }));
        }
        let mut why = no_way("rule does that");
        for plan in plans {
            match self.check(item, expect, &plan) {
                Verdict::Right => return Ok(plan),
                Verdict::Wrong(drop, after) => {
                    why = self.culprit(item, expect, &drop, &after).unwrap_or(why);
                }
                Verdict::Unwritable(reason) => why = reason,
            }
        }
        Err(why)
    }

    fn check(&self, item: &Item, expect: Expect, plan: &DropPlan) -> Verdict {
        check_rule(self.project, self.env, self.tree, item.key, expect, plan)
    }

    /// The rule that hides `item`, when it is only for that and can be taken back.
    fn hider<'i>(
        &self,
        item: &'i Item,
        hidden: &Hidden,
    ) -> Result<&'i (&'i SourceRef, Entry), String> {
        let by_rule = item.rules.last().filter(|(r, _)| **r == hidden.source);
        let hider = by_rule.ok_or("no rule hides it")?;
        let rule = self.place("rule", hider.0);
        if !self.is_its_own(item, hider) {
            return Err(format!("{rule} hides it, and can find other entries too"));
        }
        if !matches!(hider.1, Entry::Remove(_)) && !is_plain(&hider.1, "vis") {
            return Err(format!("{rule} works out its Visibility"));
        }
        Ok(hider)
    }

    fn show(&self, item: &Item, hidden: &Hidden) -> Result<DropPlan, String> {
        let hider = self.hider(item, hidden)?;
        let plan = DropPlan::EditRule {
            rule: hider.0.clone(),
            change: RuleChange::Show,
        };
        match self.check(item, Expect::Back, &plan) {
            Verdict::Right => Ok(plan),
            Verdict::Unwritable(why) => Err(why),
            Verdict::Wrong(_, after) => {
                let still = after
                    .hidden
                    .iter()
                    .any(|h| h.key().as_ref() == Some(item.key));
                Err(if still {
                    let rule = self.place("one", hider.0);
                    format!("another rule than {rule} hides it, too")
                } else {
                    no_way("rule does that")
                })
            }
        }
    }

    /// `the rule at line 3 in imports/modify.nss`
    fn place(&self, kind: &str, at: &SourceRef) -> String {
        let line = line_of(self.project, at).unwrap_or(1);
        format!("the {kind} at {}", self.line(line, at))
    }

    fn line(&self, line: usize, at: &SourceRef) -> String {
        format!("line {line} in {}", relative(&self.project.root, &at.file))
    }

    /// What stands in the way of `expect` when `drop` gives the menu `after`: an entry whose place
    /// depends on the changed one, or a rule that gives it another title.
    fn culprit(
        &self,
        item: &Item,
        expect: Expect,
        drop: &DropEdits,
        after: &MenuTree,
    ) -> Option<String> {
        if let Some(why) = self.displaced(item, drop, after, false) {
            return Some(why);
        }
        let Expect::Titled(title) = expect else {
            return None;
        };
        if let Some(why) = self.displaced(item, drop, after, true) {
            return Some(why);
        }
        let path = path_to(after, &|n| n.key().as_ref() == Some(item.key))?;
        let node = *chain(after, &path)?.last()?;
        let other = shown_title(&node.title) != title;
        let titles = |(_, rule): &&(&SourceRef, Entry)| rule.prop("title").is_some();
        let rule = item.rules.iter().rev().find(titles).filter(|_| other)?;
        Some(format!(
            "{} gives it another title",
            self.place("rule", rule.0)
        ))
    }

    /// The first entry whose place depends on `item` and is another one in `after`. `beside`: only
    /// its side of `item` changed, so it must look for its title.
    fn displaced(
        &self,
        item: &Item,
        drop: &DropEdits,
        after: &MenuTree,
        beside: bool,
    ) -> Option<String> {
        let skip = (!beside).then_some(item.key);
        let (old, new) = (spots(self.tree, skip), spots(after, skip));
        let place = |key: &RowKey| mapped(key, drop);
        let moved = |(key, spot): &&(RowKey, Spot)| {
            let now = new.iter().find(|(k, _)| Some(k) == place(key).as_ref());
            now.is_none_or(|(_, now)| {
                now.menu != spot.menu.as_ref().and_then(place)
                    || now.above != spot.above.as_ref().and_then(place)
            })
        };
        let mut others = old.iter().filter(|(key, _)| key != item.key).filter(moved);
        others.find_map(|(key, spot)| {
            // The ones without a place of their own only make room.
            let (kind, at, text) = self.placing(key, spot.node)?;
            let title = shown_title(&spot.node.title);
            let title = title.trim();
            if text.to_lowercase().contains(&item.title.to_lowercase()) {
                return Some(format!(
                    "{} looks for '{}' to place '{title}'",
                    self.place(kind, at),
                    item.title
                ));
            }
            let line = self.line(line_of(self.project, at)?, at);
            (!beside).then(|| format!("'{title}' would change its place, too ({line})"))
        })
    }

    /// What gives the entry `key` its place: its own `menu=` or `pos=`, or those of a rule, and
    /// their text.
    fn placing<'n>(
        &self,
        key: &'n RowKey,
        node: &'n MenuNode,
    ) -> Option<(&'static str, &'n SourceRef, String)> {
        let text = |at: &SourceRef| {
            let (_, e) = entry_of(self.project, at)?;
            let props = ["menu", "pos"].map(|p| e.prop(p).and_then(|p| p.value_text()));
            let text: Vec<String> = props.into_iter().flatten().collect();
            (!text.is_empty()).then(|| text.join(" "))
        };
        let rules = node.modified_by.iter().rev().map(|r| ("rule", r));
        let own = match key {
            RowKey::Own { source, .. } => Some(("entry", source)),
            RowKey::Windows { .. } => None,
        };
        rules
            .chain(own)
            .find_map(|(kind, at)| Some((kind, at, text(at)?)))
    }
}

/// `title` as it can be written; `now` is the one it has.
fn asked_title<'t>(title: &'t str, now: &str) -> Result<&'t str, &'static str> {
    let title = title.trim();
    if title.is_empty() {
        return Err("a title can't be empty");
    }
    if title.chars().any(char::is_control) {
        return Err("a title can't have a tab or a line break");
    }
    if title == now {
        return Err("that already is its title");
    }
    Ok(title)
}

/// Whether `rule` sets `prop` to a plain value, which can be replaced.
fn is_plain(rule: &Entry, prop: &str) -> bool {
    let choice = || {
        let fields = fields_for(rule.kind_name());
        let spec = fields.iter().find(|f| f.name == prop);
        spec.is_some_and(|spec| matches!(field_state(rule, spec), FieldState::Literal(_)))
    };
    rule.prop(prop).is_some_and(|p| match p.value() {
        PropValue::Expr(value) if literal_value(&value).is_some() => true,
        _ => choice(),
    })
}

/// Where an entry is: its menu, and the entry above it.
struct Spot<'t> {
    node: &'t MenuNode,
    menu: Option<RowKey>,
    above: Option<RowKey>,
}

/// The place of each entry, as if `skip` weren't there. Lines don't count.
fn spots<'t>(tree: &'t MenuTree, skip: Option<&RowKey>) -> Vec<(RowKey, Spot<'t>)> {
    fn walk<'t>(
        nodes: &'t [MenuNode],
        menu: Option<&RowKey>,
        skip: Option<&RowKey>,
        out: &mut Vec<(RowKey, Spot<'t>)>,
    ) {
        let mut above = None;
        for n in nodes.iter().filter(|n| n.kind != NodeKind::Separator) {
            let Some(key) = n.key() else { continue };
            if Some(&key) != skip {
                let spot = Spot {
                    node: n,
                    menu: menu.cloned(),
                    above: above.replace(key.clone()),
                };
                out.push((key.clone(), spot));
            }
            walk(&n.children, Some(&key), skip, out);
        }
    }
    let mut out = Vec::new();
    walk(&tree.root, None, skip, &mut out);
    out
}

/// What `key` is once `drop` is done.
fn mapped(key: &RowKey, drop: &DropEdits) -> Option<RowKey> {
    let RowKey::Own { source, nth } = key else {
        return Some(key.clone());
    };
    let edits = drop.files.iter().find(|(f, _)| same_file(f, &source.file));
    let range = match edits {
        Some((_, edits)) => map_range(source.range, edits)?,
        None => source.range,
    };
    Some(RowKey::Own {
        source: SourceRef {
            file: source.file.clone(),
            range,
        },
        nth: *nth,
    })
}
