//! The live preview's state: the scenarios, the menu tree and theme built for the current one,
//! and which submenus are open. Building is gated on the workspace's refresh generation, so it
//! happens after a refresh or a scenario change, never per frame.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::time::{Duration, Instant};

use nss_eval::{MemoSystem, Scenario, System, Value, load_scenarios, save_scenarios};
use nss_model::flatten_project;
use nss_model::literal::{LiteralValue, literal_value};
use nss_preview::{
    BUILD_BUDGET, DrawList, Explain, FieldValue, IconSource, MenuNode, MenuTree, NodeKind,
    NodePath, PreviewEnv, ResolvedTheme, SourceRef, build_menu_with_budget, field_value,
    icon_source, resolve_theme,
};
use nss_syntax::SyntaxNode;

use crate::app::Selection;
use crate::workspace::{Workspace, norm};

/// Submenu hover delay when the project sets no `settings.showdelay`.
pub const DEFAULT_SHOW_DELAY: Duration = Duration::from_millis(200);
/// `settings.showdelay`'s schema range, in milliseconds.
const MAX_SHOW_DELAY_MS: f64 = 4000.0;

pub struct PreviewState {
    pub scenarios: Vec<Scenario>,
    pub current: usize,
    pub tree: Option<MenuTree>,
    pub theme: Option<ResolvedTheme>,
    /// The open submenus, outermost first; each is the path of a `Menu` node.
    pub open: Vec<NodePath>,
    /// The actionable row under the pointer.
    pub hover: Option<NodePath>,
    pub notes: Vec<String>,
    /// The workspace refresh generation the tree was built from.
    pub built_for: u64,
    /// How many times the tree was built.
    rebuilds: u64,
    build_time: Duration,
    /// The scenarios as loaded or last saved, without unsaved edits.
    pristine: Vec<Scenario>,
    /// Why `scenarios.toml` could not be loaded; while set, saving moves it aside first.
    load_error: Option<String>,
    /// The scenario changed since the last build.
    dirty: bool,
    /// Built while the font index was still loading (font checks answered false).
    provisional: bool,
    /// The overall time budget of one build; `None` is unlimited.
    budget: Option<Duration>,
    /// `settings.showdelay` of the last build.
    pub(crate) show_delay: Duration,
    /// When `hover` last changed, and whether its open chain has been applied.
    pub(crate) hover_since: Option<Instant>,
    pub(crate) hover_applied: bool,
    /// What was last painted, in content coordinates, and what it was laid out for.
    pub(crate) drawn: Option<(LayoutKey, DrawList)>,
    /// The selection (and build) the pinned chain was derived from. A new selection re-opens
    /// its chain; a new build only re-derives it.
    pinned_for: Option<(Option<Selection>, u64)>,
    /// The scenario's first path as typed, and when it last changed, until it is applied.
    pub(crate) path_draft: Option<(String, Instant)>,
    /// The open chain of the selected entry: it stays open while the user hovers elsewhere.
    pub(crate) pinned: Vec<NodePath>,
    /// The row of the selected entry.
    pub(crate) selected: Option<NodePath>,
    /// Notes the painter adds (fonts); kept across rebuilds.
    extra_notes: Vec<String>,
    /// The "Save scenario as…" name prompt, while shown.
    pub(crate) save_name: Option<String>,
    /// What the outline marks, by entry (normalised file, range start); rebuilt with the tree.
    marks: HashMap<(String, u32), Mark>,
    /// The user's hidden menus (normalised file, range, reason for the entries inside them).
    hidden_menus: Vec<(String, rowan::TextRange, String)>,
    /// `explain` for the inspector's entry, kept until the selection or the tree changes.
    explained: Option<ExplainKey>,
    /// The inspector's evaluated fields and icons, for the current build only.
    fields: HashMap<FieldKey, Option<FieldValue>>,
    icons: HashMap<FieldKey, Option<IconSource>>,
    /// How many fields and icons were evaluated (cache misses).
    field_evaluations: u64,
}

/// (entry: normalised file, range start), canonical field name.
type FieldKey = ((String, u32), String);

type ExplainKey = ((String, u32), u64, Option<Explain>);

/// How the outline shows an entry of the current tree.
#[derive(Debug, Default)]
struct Mark {
    /// Why the entry is left out of the menu.
    hidden: Option<String>,
    /// Why the entry's expressions could not be decided (it is shown).
    undetermined: Vec<String>,
}

fn mark_key(file: &Path, start: rowan::TextSize) -> (String, u32) {
    (norm(file), u32::from(start))
}

/// The same rule as [`nss_preview::explain`]: the first entry with a source, depth first, and a
/// shown node wins over a hidden one, so the outline and the inspector agree.
fn index_marks(tree: &MenuTree) -> HashMap<(String, u32), Mark> {
    fn walk(nodes: &[MenuNode], marks: &mut HashMap<(String, u32), Mark>) {
        for n in nodes {
            if let Some(s) = &n.source {
                marks
                    .entry(mark_key(&s.file, s.range.start()))
                    .or_insert_with(|| Mark {
                        hidden: None,
                        undetermined: n.undetermined.clone(),
                    });
            }
            walk(&n.children, marks);
        }
    }
    let mut marks = HashMap::new();
    walk(&tree.root, &mut marks);
    // A system item hidden by a rule is counted under the rule; the rule itself is not hidden.
    for h in tree.hidden.iter().filter(|h| h.sys_id.is_none()) {
        marks
            .entry(mark_key(&h.source.file, h.source.range.start()))
            .or_insert_with(|| Mark {
                hidden: Some(h.reason.clone()),
                undetermined: Vec::new(),
            });
    }
    marks
}

/// What a laid-out [`DrawList`] depends on besides the tree.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LayoutKey {
    pub rebuilds: u64,
    pub open: Vec<NodePath>,
    pub font: String,
    /// The visible area in content coordinates, rounded to whole points.
    pub view: [i32; 4],
}

impl PreviewState {
    /// The built-in and saved scenarios of the project at `root` (built-ins only without one).
    pub fn new(root: Option<&Path>) -> PreviewState {
        let (mut scenarios, load_error) = match root {
            Some(r) => load_scenarios(r),
            None => (nss_eval::builtin_scenarios(), None),
        };
        if scenarios.is_empty() {
            scenarios.push(Scenario {
                name: "File".into(),
                ..Scenario::default()
            });
        }
        PreviewState {
            pristine: scenarios.clone(),
            scenarios,
            current: 0,
            tree: None,
            theme: None,
            open: Vec::new(),
            hover: None,
            notes: Vec::new(),
            built_for: 0,
            rebuilds: 0,
            build_time: Duration::ZERO,
            load_error,
            dirty: true,
            provisional: false,
            budget: Some(BUILD_BUDGET),
            show_delay: DEFAULT_SHOW_DELAY,
            hover_since: None,
            hover_applied: false,
            drawn: None,
            pinned_for: None,
            path_draft: None,
            pinned: Vec::new(),
            selected: None,
            extra_notes: Vec::new(),
            save_name: None,
            marks: HashMap::new(),
            hidden_menus: Vec::new(),
            explained: None,
            fields: HashMap::new(),
            icons: HashMap::new(),
            field_evaluations: 0,
        }
    }

    /// Why the entry at `file`/`range` is left out of the current menu. An entry the tree has no
    /// trace of, inside a hidden menu, is left out with it (as the inspector says).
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

    /// The tree's account of the entry at `source`, cached per entry and build.
    pub fn explain(&mut self, file: &Path, range: rowan::TextRange) -> Option<&Explain> {
        let key = mark_key(file, range.start());
        let stale = self
            .explained
            .as_ref()
            .is_none_or(|(k, built, _)| *k != key || *built != self.rebuilds);
        if stale {
            let source = nss_preview::SourceRef {
                file: file.to_path_buf(),
                range,
            };
            let found = self
                .tree
                .as_ref()
                .and_then(|t| nss_preview::explain(t, &source));
            self.explained = Some((key, self.rebuilds, found));
        }
        self.explained.as_ref()?.2.as_ref()
    }

    /// How many inspector field values and icons were evaluated (cache misses).
    pub fn field_evaluations(&self) -> u64 {
        self.field_evaluations
    }

    /// What property `name` (canonical) of the entry at `file`/`range` evaluates to in the
    /// current build; `expr` is its value, from the text the tree was built from. Cached per
    /// (build, entry, name), as the caches are cleared on every build: a hit evaluates
    /// nothing. `None` without a tree or theme.
    pub(crate) fn field_value(
        &mut self,
        system: &dyn System,
        file: &Path,
        range: rowan::TextRange,
        name: &str,
        expr: &SyntaxNode,
    ) -> Option<FieldValue> {
        let key = (mark_key(file, range.start()), name.to_string());
        if let Some(hit) = self.fields.get(&key) {
            return hit.clone();
        }
        let source = SourceRef {
            file: file.to_path_buf(),
            range,
        };
        let value = self.with_env(system, |tree, env| {
            catch_unwind(AssertUnwindSafe(|| {
                field_value(tree, env, &source, name, expr)
            }))
            .unwrap_or_else(|_| FieldValue::CantEvaluate("the evaluation failed".into()))
        });
        self.field_evaluations += 1;
        self.fields.insert(key, value.clone());
        value
    }

    /// The icon the entry at `file`/`range` shows: for an image declaration (`decl` is its
    /// name) its value, else the shown row's `image`. Cached like [`Self::field_value`].
    pub(crate) fn icon(
        &mut self,
        system: &dyn System,
        file: &Path,
        range: rowan::TextRange,
        decl: Option<&str>,
    ) -> Option<IconSource> {
        let key = (
            mark_key(file, range.start()),
            decl.unwrap_or_default().to_string(),
        );
        if let Some(hit) = self.icons.get(&key) {
            return hit.clone();
        }
        let source = SourceRef {
            file: file.to_path_buf(),
            range,
        };
        let icon = self
            .with_env(system, |tree, env| {
                catch_unwind(AssertUnwindSafe(|| {
                    let value = match decl {
                        Some(name) => tree.image_decl(name, env),
                        None => shown_node(&tree.root, &source).and_then(|n| n.image.clone()),
                    };
                    match value {
                        None | Some(Value::Null) => None,
                        Some(v) => Some(icon_source(&v, &mut |n| tree.image_decl(n, env))),
                    }
                }))
                .ok()
                .flatten()
            })
            .flatten();
        self.field_evaluations += 1;
        self.icons.insert(key, icon.clone());
        icon
    }

    /// Runs `f` with the tree and the environment it was built in (font checks answer false
    /// while the build is provisional). `None` without a tree or theme.
    fn with_env<R>(
        &self,
        system: &dyn System,
        f: impl FnOnce(&MenuTree, &PreviewEnv) -> R,
    ) -> Option<R> {
        let (tree, theme) = (self.tree.as_ref()?, self.theme.as_ref()?);
        let pending = FontsPending(system);
        let system: &dyn System = if self.provisional { &pending } else { system };
        let env = PreviewEnv {
            scenario: self.scenario(),
            system,
            theme_dark: theme.dark,
            image_colors: theme.image_colors,
        };
        Some(f(tree, &env))
    }

    /// How many times the tree has been built.
    pub fn rebuild_count(&self) -> u64 {
        self.rebuilds
    }

    /// How long the last build took (theme and menu).
    pub fn last_build_time(&self) -> Duration {
        self.build_time
    }

    /// The current scenario.
    pub fn scenario(&self) -> &Scenario {
        let i = self.current.min(self.scenarios.len().saturating_sub(1));
        &self.scenarios[i]
    }

    /// Makes scenario `i` current; out of range is ignored.
    pub fn select_scenario(&mut self, i: usize) {
        if i < self.scenarios.len() && i != self.current {
            self.current = i;
            self.path_draft = None;
            self.dirty = true;
        }
    }

    /// Makes the scenario named `name` (case-insensitive) current. False when there is none.
    pub fn select_scenario_named(&mut self, name: &str) -> bool {
        match self
            .scenarios
            .iter()
            .position(|s| nss_eval::same_scenario_name(&s.name, name))
        {
            Some(i) => {
                self.select_scenario(i);
                true
            }
            None => false,
        }
    }

    /// Replaces the current scenario's settings (an unsaved edit).
    pub fn edit_scenario(&mut self, scenario: Scenario) {
        let i = self.current.min(self.scenarios.len().saturating_sub(1));
        if let Some(slot) = self.scenarios.get_mut(i)
            && *slot != scenario
        {
            *slot = scenario;
            self.dirty = true;
        }
    }

    /// Forces the next frame to build again (e.g. the system changed).
    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    pub fn build_budget(&self) -> Option<Duration> {
        self.budget
    }

    /// The overall time budget of one build; `None` is unlimited.
    pub fn set_build_budget(&mut self, budget: Option<Duration>) {
        self.budget = budget;
    }

    pub fn is_provisional(&self) -> bool {
        self.provisional
    }

    /// Whether the tree is missing or older than the workspace's text or the scenario.
    pub fn needs_rebuild(&self, ws: &Workspace) -> bool {
        self.tree.is_none() || self.dirty || self.built_for != ws.generation()
    }

    /// Builds the theme and menu tree for the current scenario from the workspace's preview
    /// project (files with parse errors shown from their last good text).
    pub fn rebuild(&mut self, ws: &Workspace, system: &dyn System) {
        let started = Instant::now();
        let project = ws.preview_project();
        let scenario = self.scenario().clone();
        let budget = self.budget;
        // One build asks the real system each distinct question once.
        let memo = MemoSystem::new(system);
        let system: &dyn System = &memo;
        let built = catch_unwind(AssertUnwindSafe(|| {
            let theme = resolve_theme(&project, &scenario, system);
            let env = PreviewEnv {
                scenario: &scenario,
                system,
                theme_dark: theme.dark,
                image_colors: theme.image_colors,
            };
            (theme, build_menu_with_budget(&project, &env, budget))
        }));
        self.build_time = started.elapsed();
        let Ok((theme, tree)) = built else {
            // Keep the last good tree, and do not retry until the text or scenario changes.
            let note = "preview build failed; showing the last good menu".to_string();
            if !self.notes.contains(&note) {
                self.notes.push(note);
            }
            self.built_for = ws.generation();
            self.dirty = false;
            return;
        };
        self.show_delay = show_delay(&project);

        let mut notes = Vec::new();
        if let Some(e) = &self.load_error {
            notes.push(format!("scenarios: {e}"));
        }
        for path in ws.stale_files() {
            let shown = path.strip_prefix(ws.root()).unwrap_or(&path);
            notes.push(format!(
                "showing last good version of {} (it has parse errors)",
                shown.display()
            ));
        }
        notes.extend(tree.notes.iter().cloned());
        notes.extend(self.extra_notes.iter().cloned());
        self.notes = notes;

        // Keep the open chain where it still leads through menus.
        let valid = self
            .open
            .iter()
            .take_while(|p| node_at(&tree, p).is_some_and(|n| n.kind == NodeKind::Menu))
            .count();
        self.open.truncate(valid);
        self.hover = None;
        self.hover_since = None;
        self.drawn = None;
        // `pinned_for` keeps its selection half; its build half no longer matches, so the next
        // sync re-derives the chain but only extends `open`, never replaces a hovered chain.
        self.marks = index_marks(&tree);
        self.hidden_menus = tree
            .hidden
            .iter()
            .filter(|h| h.sys_id.is_none())
            .map(|h| {
                let why = format!("inside hidden menu '{}'", h.title);
                (norm(&h.source.file), h.source.range, why)
            })
            .collect();
        self.tree = Some(tree);
        self.theme = Some(theme);
        self.built_for = ws.generation();
        self.rebuilds += 1;
        // Evaluated fields belong to one build.
        self.fields.clear();
        self.icons.clear();
        self.dirty = false;
        self.provisional = false;
    }

    pub(crate) fn set_provisional(&mut self, provisional: bool) {
        self.provisional = provisional;
    }

    /// Says (once, even when the build failed and kept the previous notes) that the font list is
    /// still loading. It goes with the next successful build, which replaces the notes.
    pub fn note_fonts_pending(&mut self) {
        let note = "the font list is still loading; font checks answer false for now";
        if !self.notes.iter().any(|n| n == note) {
            self.notes.push(note.into());
        }
    }

    /// Adds a note (once) that survives rebuilds, e.g. a missing font.
    pub(crate) fn add_note(&mut self, note: String) {
        if !self.extra_notes.contains(&note) {
            self.extra_notes.push(note.clone());
        }
        if !self.notes.contains(&note) {
            self.notes.push(note);
        }
    }

    /// App selection → preview: the row whose source contains the selection's start becomes
    /// the selected row, and its chain opens (and stays pinned open).
    pub(crate) fn sync_selection(&mut self, sel: Option<&Selection>) {
        let Some(tree) = &self.tree else { return };
        let key = (sel.cloned(), self.rebuilds);
        if self.pinned_for.as_ref() == Some(&key) {
            return;
        }
        let selection_changed = self.pinned_for.as_ref().map(|(s, _)| s) != Some(&key.0);
        self.selected = sel.and_then(|s| find_source(tree, s));
        self.pinned = self
            .selected
            .as_ref()
            .map(|p| chain_to(tree, p))
            .unwrap_or_default();
        if selection_changed {
            if !self.pinned.is_empty() {
                self.open = self.pinned.clone();
            }
        } else if self.pinned.starts_with(&self.open) {
            self.open = self.pinned.clone();
        }
        self.pinned_for = Some(key);
    }

    /// Saves the current scenario under `name` (replacing a saved one of that name) and makes
    /// it current. When the scenarios file could not be loaded, it is first moved to
    /// `scenarios.toml.bad`, so the broken file is never overwritten; if that fails, nothing is
    /// saved.
    pub fn save_as(&mut self, root: &Path, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("a scenario needs a name".into());
        }
        if self.load_error.is_some() {
            let dir = root.join(".nss-editor");
            let file = dir.join("scenarios.toml");
            if file.exists() {
                // Never onto an earlier backup (a rename would replace it): the first free name.
                let backup = (0..1000)
                    .map(|n| match n {
                        0 => "scenarios.toml.bad".to_string(),
                        n => format!("scenarios.toml.bad.{n}"),
                    })
                    .find(|name| !dir.join(name).exists())
                    .ok_or("scenario not saved: too many scenarios.toml backups")?;
                std::fs::rename(&file, dir.join(&backup)).map_err(|e| {
                    format!("scenario not saved: could not move the unreadable scenarios.toml aside: {e}")
                })?;
                self.add_note(format!("moved the unreadable scenarios.toml to {backup}"));
            }
            self.load_error = None;
        }
        let mut scenario = self.scenario().clone();
        scenario.name = name.to_string();
        let mut list = self.pristine.clone();
        let index = match list
            .iter()
            .position(|s| nss_eval::same_scenario_name(&s.name, &scenario.name))
        {
            Some(i) => {
                // Replaced in place, keeping the name it already had.
                scenario.name = list[i].name.clone();
                list[i] = scenario;
                i
            }
            None => {
                list.push(scenario);
                list.len() - 1
            }
        };
        save_scenarios(root, &list).map_err(|e| format!("could not save scenarios: {e}"))?;
        self.pristine = list.clone();
        self.scenarios = list;
        self.current = index;
        self.dirty = true;
        Ok(())
    }
}

/// `settings.showdelay` (milliseconds, the last literal value wins), else the default.
fn show_delay(project: &nss_model::project::Project) -> Duration {
    flatten_project(project, "settings")
        .into_iter()
        .filter(|a| a.assign.path == ["showdelay"])
        .filter_map(|a| match literal_value(&a.assign.value) {
            Some(LiteralValue::Number(n)) if n.is_finite() => Some(n),
            _ => None,
        })
        .next_back()
        .map_or(DEFAULT_SHOW_DELAY, |ms| {
            Duration::from_millis(ms.clamp(0.0, MAX_SHOW_DELAY_MS) as u64)
        })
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
fn find_source(tree: &MenuTree, sel: &Selection) -> Option<NodePath> {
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

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || nss_model::project::key_of(a) == nss_model::project::key_of(b)
}

/// A [`System`] for builds while the font index is still loading: font checks answer false
/// instead of blocking the UI thread on the scan. Everything else goes to `inner`.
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
    fn font_exists(&self, _family: &str) -> bool {
        false
    }
    fn env(&self, name: &str) -> Option<String> {
        self.0.env(name)
    }
    fn known_folder(&self, name: &str) -> Option<String> {
        self.0.known_folder(name)
    }
}
