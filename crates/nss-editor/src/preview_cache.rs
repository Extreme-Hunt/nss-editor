//! What is worked out once per preview build and looked up after: the inspector's field values
//! and icons (cached per entry and name, so a repaint evaluates nothing) and the outline's marks.

use std::collections::{BTreeMap, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use nss_eval::{Scenario, System, Value};
use nss_model::project::Project;
use nss_preview::places::inside_hidden;
use nss_preview::{
    Explain, FieldValue, IconSource, KeyValue, MenuNode, MenuTree, NodeKind, NodePath, PreviewEnv,
    ResolvedTheme, SourceRef, field_value, icon_source, key_values, target_file,
};
use nss_syntax::SyntaxNode;

use crate::app::Selection;
use crate::preview_state::same_file;
use crate::workspace::norm;

/// (entry: normalised file, range start), canonical field name (or image declaration name).
pub(crate) type FieldKey = ((String, u32), String);

/// What a build was made from: all an evaluation needs besides the system.
pub(crate) struct BuildView<'a> {
    pub tree: &'a MenuTree,
    pub theme: &'a ResolvedTheme,
    pub scenario: &'a Scenario,
    /// Built while the font index was still loading (font checks answer false).
    pub provisional: bool,
}

impl BuildView<'_> {
    /// Runs `f` with the tree and the environment it was built in (font checks answer false
    /// while the build is provisional).
    fn with_env<R>(&self, system: &dyn System, f: impl FnOnce(&MenuTree, &PreviewEnv) -> R) -> R {
        let pending = FontsPending(system);
        let system: &dyn System = if self.provisional { &pending } else { system };
        let env = PreviewEnv {
            scenario: self.scenario,
            system,
            theme_dark: self.theme.dark,
            image_colors: self.theme.image_colors,
        };
        f(self.tree, &env)
    }

    /// The icon that the image `value` finds is, if any.
    fn icon(
        &self,
        system: &dyn System,
        value: impl FnOnce(&MenuTree, &PreviewEnv) -> Option<Value>,
    ) -> Option<IconSource> {
        self.with_env(system, |tree, env| {
            catch_unwind(AssertUnwindSafe(|| match value(tree, env) {
                None | Some(Value::Null) => None,
                Some(v) => Some(icon_source(&v, &mut |n| tree.image_decl(n, env))),
            }))
            .ok()
            .flatten()
        })
    }
}

/// The inspector's evaluated fields and icons, for the current build only.
#[derive(Default)]
pub(crate) struct PreviewCache {
    fields: HashMap<FieldKey, Option<FieldValue>>,
    icons: HashMap<FieldKey, Option<IconSource>>,
    /// The icons of the menu's nodes, by their path.
    node_icons: HashMap<Vec<usize>, Option<IconSource>>,
    /// How many fields and icons were evaluated (cache misses).
    evaluations: u64,
}

impl PreviewCache {
    /// Evaluated fields belong to one build.
    pub fn clear(&mut self) {
        self.fields.clear();
        self.icons.clear();
        self.node_icons.clear();
    }

    pub fn evaluations(&self) -> u64 {
        self.evaluations
    }

    /// What property `name` (canonical) of the entry `key` names evaluates to in `build`; `expr`
    /// is its value, from the text the tree was built from. A hit evaluates nothing. `None`
    /// without a build.
    pub fn field_value(
        &mut self,
        build: Option<&BuildView>,
        system: &dyn System,
        key: FieldKey,
        source: &SourceRef,
        expr: &SyntaxNode,
    ) -> Option<FieldValue> {
        if let Some(hit) = self.fields.get(&key) {
            return hit.clone();
        }
        let value = build.map(|b| {
            b.with_env(system, |tree, env| {
                catch_unwind(AssertUnwindSafe(|| {
                    field_value(tree, env, source, &key.1, expr)
                }))
                .unwrap_or_else(|_| FieldValue::CantEvaluate("the evaluation failed".into()))
            })
        });
        self.evaluations += 1;
        self.fields.insert(key, value.clone());
        value
    }

    /// The icon of the entry at `source`: for an image declaration (`decl` is its name) its
    /// value, else the shown row's `image`. Cached like [`Self::field_value`].
    pub fn icon(
        &mut self,
        build: Option<&BuildView>,
        system: &dyn System,
        key: FieldKey,
        source: &SourceRef,
        decl: Option<&str>,
    ) -> Option<IconSource> {
        if let Some(hit) = self.icons.get(&key) {
            return hit.clone();
        }
        let icon = build.and_then(|b| {
            b.icon(system, |tree, env| match decl {
                Some(name) => tree.image_decl(name, env),
                None => shown_node(&tree.root, source).and_then(|n| n.image.clone()),
            })
        });
        self.evaluations += 1;
        self.icons.insert(key, icon.clone());
        icon
    }

    /// The icon of the node at `path`. Cached like [`Self::field_value`].
    pub fn node_icon(
        &mut self,
        build: Option<&BuildView>,
        system: &dyn System,
        path: &NodePath,
    ) -> Option<IconSource> {
        if let Some(hit) = self.node_icons.get(&path.0) {
            return hit.clone();
        }
        let icon = build.and_then(|b| b.icon(system, |tree, _| node_at(tree, path)?.image.clone()));
        self.evaluations += 1;
        self.node_icons.insert(path.0.clone(), icon.clone());
        icon
    }
}

/// The keys of one section (`theme` or `settings`) as one build saw them: every key's sources
/// and effective value, and the file new keys go to by default.
#[derive(Debug, Clone, Default)]
pub(crate) struct SectionKeys {
    pub values: BTreeMap<String, KeyValue>,
    pub target: PathBuf,
}

/// The theme and settings keys of one build.
#[derive(Debug, Clone, Default)]
pub(crate) struct BuildKeys {
    pub theme: SectionKeys,
    pub settings: SectionKeys,
}

impl BuildKeys {
    /// Worked out once per build, in the environment the tree was built in.
    pub fn of(project: &Project, tree: &MenuTree, env: &PreviewEnv) -> BuildKeys {
        let section = |name: &str| SectionKeys {
            values: key_values(project, tree, env, name),
            target: target_file(project, name),
        };
        BuildKeys {
            theme: section("theme"),
            settings: section("settings"),
        }
    }

    /// `section`'s keys; `None` for a section without a form.
    pub fn section(&self, section: &str) -> Option<&SectionKeys> {
        match section {
            "theme" => Some(&self.theme),
            "settings" => Some(&self.settings),
            _ => None,
        }
    }
}

/// The shown node of the entry at `source` (same file, same range start), depth first.
fn shown_node<'t>(nodes: &'t [MenuNode], source: &SourceRef) -> Option<&'t MenuNode> {
    nodes.iter().find_map(|n| {
        let hit = n.source.as_ref().is_some_and(|s| {
            same_file(&s.file, &source.file) && s.range.start() == source.range.start()
        });
        if hit {
            Some(n)
        } else {
            shown_node(&n.children, source)
        }
    })
}

/// A [`System`] for builds while the font index is still loading: font checks answer false
/// instead of blocking the UI thread on the scan. Everything else goes to the inner system.
pub(crate) struct FontsPending<'a>(pub &'a dyn System);

impl System for FontsPending<'_> {
    fn path_exists(&self, p: &str) -> bool {
        self.0.path_exists(p)
    }
    fn is_dir(&self, p: &str) -> bool {
        self.0.is_dir(p)
    }
    fn attributes(&self, p: &str) -> Option<u32> {
        self.0.attributes(p)
    }
    fn package_path(&self, name: &str) -> Option<String> {
        self.0.package_path(name)
    }
    fn reg_get(&self, key: &str, value: &str) -> Option<Value> {
        self.0.reg_get(key, value)
    }
    fn reg_exists(&self, key: &str, value: Option<&str>) -> bool {
        self.0.reg_exists(key, value)
    }
    fn is_remote(&self, p: &str) -> bool {
        self.0.is_remote(p)
    }
    fn font_exists(&self, _family: &str) -> bool {
        false
    }
    fn env(&self, name: &str) -> Option<String> {
        self.0.env(name)
    }
    fn known_folder(&self, name: &str) -> Option<String> {
        self.0.known_folder(name)
    }
    fn which(&self, name: &str) -> Option<String> {
        self.0.which(name)
    }
    fn desktop_wallpaper(&self) -> Option<String> {
        self.0.desktop_wallpaper()
    }
}

/// How the outline shows an entry of the current tree.
#[derive(Debug, Default)]
struct Mark {
    /// Why the entry is left out of the menu.
    hidden: Option<String>,
    /// Why the entry's expressions could not be decided (it is shown).
    undetermined: Vec<String>,
    /// The title in the menu, of a shown entry whose title could be decided.
    title: Option<String>,
}

/// (normalised file, range start): the entry a mark or an explanation belongs to.
pub(crate) fn mark_key(file: &Path, start: rowan::TextSize) -> (String, u32) {
    (norm(file), u32::from(start))
}

/// What the outline marks, by entry, as one build of the tree shows it.
#[derive(Debug, Default)]
pub(crate) struct BuildMarks {
    marks: HashMap<(String, u32), Mark>,
    /// The user's hidden menus (normalised file, range, reason for the entries inside them).
    hidden_menus: Vec<(String, rowan::TextRange, String)>,
}

impl BuildMarks {
    /// The same rule as [`nss_preview::explain`]: the first entry with a source, depth first,
    /// and a shown node wins over a hidden one, so the outline and the inspector agree.
    pub fn of(tree: &MenuTree) -> BuildMarks {
        fn walk(nodes: &[MenuNode], marks: &mut HashMap<(String, u32), Mark>) {
            for n in nodes {
                if let Some(s) = &n.source {
                    marks
                        .entry(mark_key(&s.file, s.range.start()))
                        .or_insert_with(|| Mark {
                            hidden: None,
                            undetermined: n.undetermined.clone(),
                            title: (!n.undetermined.iter().any(|r| r.starts_with("title: ")))
                                .then(|| n.title.clone()),
                        });
                }
                walk(&n.children, marks);
            }
        }
        let mut marks = HashMap::new();
        walk(&tree.root, &mut marks);
        // A system item hidden by a rule is counted under the rule; the rule itself is not hidden.
        for h in tree.hidden.iter().filter(|h| !h.system) {
            marks
                .entry(mark_key(&h.source.file, h.source.range.start()))
                .or_insert_with(|| Mark {
                    hidden: Some(h.reason.clone()),
                    undetermined: Vec::new(),
                    title: None,
                });
        }
        let hidden_menus = tree
            .hidden
            .iter()
            .filter(|h| !h.system)
            .map(|h| {
                let why = inside_hidden(&h.title, &h.reason);
                (norm(&h.source.file), h.source.range, why)
            })
            .collect();
        BuildMarks {
            marks,
            hidden_menus,
        }
    }

    /// Why the entry at `file`/`range` is left out of the menu. An entry the tree has no trace
    /// of, inside a hidden menu, is left out with it (as the inspector says).
    pub fn hidden_reason(&self, file: &Path, range: rowan::TextRange) -> Option<&str> {
        let key = mark_key(file, range.start());
        if let Some(mark) = self.marks.get(&key) {
            return mark.hidden.as_deref();
        }
        self.hidden_menus
            .iter()
            .find(|(f, r, _)| *f == key.0 && r.contains_inclusive(range.start()))
            .map(|(_, _, why)| why.as_str())
    }

    /// Why the shown entry's expressions could not be decided (empty when they could).
    pub fn undetermined_reasons(&self, file: &Path, range: rowan::TextRange) -> &[String] {
        self.marks
            .get(&mark_key(file, range.start()))
            .map_or(&[], |m| &m.undetermined)
    }

    /// The title a shown entry has in the menu, as evaluated; `None` when it is not shown or its
    /// title could not be decided.
    pub fn title(&self, file: &Path, range: rowan::TextRange) -> Option<&str> {
        self.marks
            .get(&mark_key(file, range.start()))?
            .title
            .as_deref()
    }
}

/// The node at `path` (empty: none).
pub(crate) fn node_at<'a>(tree: &'a MenuTree, path: &NodePath) -> Option<&'a MenuNode> {
    let (last, parents) = path.0.split_last()?;
    let mut nodes = &tree.root;
    for &i in parents {
        nodes = &nodes.get(i)?.children;
    }
    nodes.get(*last)
}

pub(crate) fn node_at_mut<'a>(tree: &'a mut MenuTree, path: &NodePath) -> Option<&'a mut MenuNode> {
    let (last, parents) = path.0.split_last()?;
    let mut nodes = &mut tree.root;
    for &i in parents {
        nodes = &mut nodes.get_mut(i)?.children;
    }
    nodes.get_mut(*last)
}

/// The submenus to open to show the node at `path`: every enclosing menu that is not spliced
/// inline (`expanded`), plus the node itself when it is a menu.
pub(crate) fn chain_to(tree: &MenuTree, path: &NodePath) -> Vec<NodePath> {
    let mut chain = Vec::new();
    let mut nodes = &tree.root;
    for (depth, &i) in path.0.iter().enumerate() {
        let Some(node) = nodes.get(i) else { break };
        if node.kind != NodeKind::Menu {
            break;
        }
        if !node.expanded {
            chain.push(NodePath(path.0[..=depth].to_vec()));
        }
        nodes = &node.children;
    }
    chain
}

/// The deepest node whose source contains the selection's start.
pub(crate) fn find_source(tree: &MenuTree, sel: &Selection) -> Option<NodePath> {
    fn walk(nodes: &[MenuNode], sel: &Selection, prefix: &mut Vec<usize>) -> Option<NodePath> {
        for (i, node) in nodes.iter().enumerate() {
            let hit = node.source.as_ref().is_some_and(|s| {
                same_file(&s.file, &sel.file) && s.range.contains_inclusive(sel.range.start())
            });
            prefix.push(i);
            if let Some(deeper) = walk(&node.children, sel, prefix) {
                prefix.pop();
                return Some(deeper);
            }
            if hit {
                let found = NodePath(prefix.clone());
                prefix.pop();
                return Some(found);
            }
            prefix.pop();
        }
        None
    }
    walk(&tree.root, sel, &mut Vec::new())
}

/// `explain` for the inspector's entry, kept until the entry or the build changes.
#[derive(Default)]
pub(crate) struct ExplainCache(Option<((String, u32), u64, Option<Explain>)>);

impl ExplainCache {
    /// The tree's account of the entry at `file`/`range` in build number `built`.
    pub fn lookup(
        &mut self,
        tree: Option<&MenuTree>,
        built: u64,
        file: &Path,
        range: rowan::TextRange,
    ) -> Option<&Explain> {
        let key = mark_key(file, range.start());
        let stale = self
            .0
            .as_ref()
            .is_none_or(|(k, b, _)| *k != key || *b != built);
        if stale {
            let source = SourceRef {
                file: file.to_path_buf(),
                range,
            };
            let found = tree.and_then(|t| nss_preview::explain(t, &source));
            self.0 = Some((key, built, found));
        }
        self.0.as_ref()?.2.as_ref()
    }
}
