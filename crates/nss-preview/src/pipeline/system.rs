//! Windows' own items, and what the settings take away from them.

use crate::system_items::SysItem;
use crate::tree::{MenuNode, NodeKind, SourceRef, SysOrigin, VisState};
use nss_eval::Value;
use std::collections::BTreeMap;

use super::assemble::collapse_separators;
use super::props::clean;
use super::{B, Builder, path_of};

impl<'a> Builder<'a> {
    // ---- step 2: system items ----

    /// `menus` holds the titles of the menus around `items`, `parent` is the menu they are in.
    pub(super) fn system_nodes(
        &mut self,
        items: &[SysItem],
        menus: &[String],
        parent: Option<usize>,
    ) -> Vec<B> {
        items
            .iter()
            .map(|i| {
                let kind = if i.sep {
                    NodeKind::Separator
                } else if i.sub.is_empty() {
                    NodeKind::Item
                } else {
                    NodeKind::Menu
                };
                let mut n = MenuNode::new(kind, i.title.clone());
                n.sys_id = i.id.clone();
                n.image = i.glyph.map(Value::Glyph);
                n.origin = Some(SysOrigin {
                    title: i.title.clone(),
                    menus: menus.to_vec(),
                });
                let at = self.listing.add_windows(&mut n, parent);
                let mut b = self.node(n);
                if kind == NodeKind::Menu {
                    let inside = [menus, std::slice::from_ref(&i.title)].concat();
                    self.sys_menus.insert(path_of(&inside), b.uid);
                    b.kids = self.system_nodes(&i.sub, &inside, Some(at));
                }
                b
            })
            .collect()
    }

    // ---- step 3: settings.modify.* and settings.new.* ----

    /// Reads the `settings.modify` and `settings.new` switches and applies `modify.remove.*` to
    /// the Windows items. Returns where `remove.duplicate` is switched on, so it can run again
    /// over the finished menu.
    pub(super) fn settings_cleanup(&mut self, roots: &mut Vec<B>) -> Option<SourceRef> {
        let mut flags: BTreeMap<String, (bool, SourceRef)> = BTreeMap::new();
        for pa in nss_model::flatten_project(self.project, "settings") {
            let path = pa.assign.path.join(".").to_lowercase();
            let s = &mut self.switches;
            let switch = match path.as_str() {
                "new" | "new.enabled" => Some(&mut s.new),
                "modify" | "modify.enabled" => Some(&mut s.modify),
                "modify.title" => Some(&mut s.title),
                "modify.visibility" => Some(&mut s.visibility),
                "modify.parent" => Some(&mut s.parent),
                "modify.position" => Some(&mut s.position),
                "modify.separator" => Some(&mut s.separator),
                _ => None,
            };
            let key = path
                .strip_prefix("modify.remove.")
                .filter(|k| matches!(*k, "duplicate" | "disabled" | "separator"));
            if switch.is_none() && key.is_none() {
                continue;
            }
            let out = self.ev.eval(&pa.assign.value);
            if out.undetermined.is_some() {
                continue;
            }
            let on = out.value.truthy();
            if let Some(switch) = switch {
                *switch = on;
            }
            if let Some(key) = key {
                let source = SourceRef {
                    file: pa.file.clone(),
                    range: pa.assign.range,
                };
                flags.insert(key.to_string(), (on, source));
            }
        }
        if !self.switches.modify {
            return None;
        }
        for key in ["duplicate", "disabled"] {
            if let Some((true, source)) = flags.get(key) {
                self.drop_where(roots, source, key);
            }
        }
        if let Some((true, source)) = flags.get("separator") {
            let mut dropped = Vec::new();
            collapse_separators(roots, &mut dropped);
            for n in &dropped {
                let reason = "removed by settings.modify.remove.separator".to_string();
                self.hide(source.clone(), reason, n);
            }
        }
        flags
            .remove("duplicate")
            .and_then(|(on, source)| on.then_some(source))
    }

    pub(super) fn drop_where(&mut self, list: &mut Vec<B>, source: &SourceRef, key: &str) {
        let mut seen: Vec<String> = Vec::new();
        let mut kept = Vec::new();
        for mut b in std::mem::take(list) {
            let drop = match key {
                "duplicate" => {
                    b.n.kind != NodeKind::Separator && {
                        let t = clean(&b.n.title);
                        let dup = seen.contains(&t);
                        seen.push(t);
                        dup
                    }
                }
                _ => b.n.state == VisState::Disabled,
            };
            if drop {
                let reason = format!("removed by settings.modify.remove.{key}");
                let at = b.n.source.clone().unwrap_or_else(|| source.clone());
                self.hide(at, reason, &b.n);
            } else {
                self.drop_where(&mut b.kids, source, key);
                kept.push(b);
            }
        }
        *list = kept;
    }
}
