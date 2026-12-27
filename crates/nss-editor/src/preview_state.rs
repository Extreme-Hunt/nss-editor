//! The live preview's state: the scenarios, the menu tree and theme built for the current one,
//! and which submenus are open. Building is gated on the workspace's refresh generation, so it
//! happens after a refresh or a scenario change, never per frame.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use nss_eval::{MemoSystem, Scenario, System, load_scenarios, remove_scenario, save_scenario};
use nss_model::Entry;
use nss_model::ast::PropValue;
use nss_model::outline::as_label;
use nss_preview::columns::{Columns, Nesting, Row, RowKey};
use nss_preview::{
    BUILD_BUDGET, DrawList, Explain, FieldValue, IconSource, MenuTree, NodeKind, NodePath,
    PreviewEnv, ResolvedTheme, SourceRef, build_menu_with_budget, resolve_theme, shown_title,
};
use nss_syntax::SyntaxNode;

use crate::app::Chosen;
use crate::preview_cache::{
    BuildKeys, BuildMarks, BuildView, ExplainCache, FontsPending, PreviewCache, SectionKeys,
    chain_to, find_source, mark_key, node_at,
};
use crate::workspace::Workspace;

/// Submenu hover delay when the project sets no `settings.showdelay`.
pub const DEFAULT_SHOW_DELAY: Duration = Duration::from_millis(200);
/// `settings.showdelay`'s schema range, in milliseconds.
const MAX_SHOW_DELAY_MS: f64 = 4000.0;

/// Goes after the name of a changed copy.
pub(crate) const NOT_SAVED: &str = ", not saved";

pub struct PreviewState {
    /// The app's own scenarios and the saved ones, as they are in the file.
    pub scenarios: Vec<Scenario>,
    pub current: usize,
    /// The current scenario when it was changed: a copy that only Save as keeps.
    unsaved: Option<Scenario>,
    /// The paths that a smaller number of selected things cut off, `None` for a made-up one: a
    /// larger number brings them back, until something else is right-clicked.
    pub(crate) cut: Vec<Option<String>>,
    /// Whether the disk was checked before "Several selected" was pressed: pressed again, it is
    /// as it was.
    before_several: Option<bool>,
    pub tree: Option<MenuTree>,
    pub theme: Option<ResolvedTheme>,
    /// The open submenus, outermost first; each is the path of a `Menu` node.
    pub open: Vec<NodePath>,
    /// The actionable row under the pointer.
    pub hover: Option<NodePath>,
    pub notes: Vec<String>,
    /// The workspace refresh generation the tree was built from.
    pub built_for: u64,
    /// The generation of the last build, also one that failed and left the tree as it was.
    attempted_for: u64,
    /// How many times the tree was built.
    rebuilds: u64,
    build_time: Duration,
    /// The folder of the detected Shell install, for scenarios that set none.
    install_dir: Option<String>,
    /// The scenario the tree was built for, with its install folder filled in.
    built_scenario: Scenario,
    /// Why `scenarios.toml`, or part of it, could not be loaded.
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
    /// How many pictures of a menu were laid out (see `preview::Picture`).
    pub(crate) pictures_made: u64,
    /// The selection, its row and the build that the pinned chain was derived from.
    pinned_for: Option<(Chosen, Option<RowKey>, u64)>,
    /// A path of the scenario as typed (which, the text, when it last changed), until it is
    /// applied.
    pub(crate) path_draft: Option<(usize, String, Instant)>,
    /// The open chain of the selected entry: it stays open while the user hovers elsewhere.
    pub(crate) pinned: Vec<NodePath>,
    /// The row of the selected entry.
    pub(crate) selected: Option<NodePath>,
    /// The selection changed since the menu was last drawn: its row is to be scrolled to.
    pub(crate) reveal: bool,
    /// Notes the painter adds (fonts); kept across rebuilds.
    extra_notes: Vec<String>,
    /// What is wrong with the current theme's fonts, and the fonts that would not load.
    font_notes: Vec<String>,
    unloadable_fonts: Vec<String>,
    /// The notes about the menu's build are unfolded.
    pub(crate) notes_open: bool,
    /// The marks of the entries; rebuilt with the tree.
    marks: BuildMarks,
    /// `explain` for the inspector's entry, kept until the selection or the tree changes.
    explained: ExplainCache,
    /// The inspector's evaluated fields and icons, for the current build only.
    cache: PreviewCache,
    /// The titles looked up since the last build, by entry.
    titles: HashMap<(String, u32), Option<ShownTitle>>,
    /// The theme and settings keys of the last build; `None` before the first.
    keys: Option<BuildKeys>,
    /// The columns of the last build, and the rows of those looked at since, by the path of
    /// their menu.
    columns: Option<Columns>,
    rows: HashMap<Vec<RowKey>, Option<Arc<[Row]>>>,
}

/// An entry's title as the menu shows it in the current scenario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ShownTitle {
    pub text: String,
    /// The expression it comes from, as written.
    pub written: String,
}

/// What a laid-out [`DrawList`] depends on besides the tree.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LayoutKey {
    pub rebuilds: u64,
    pub open: Vec<NodePath>,
    pub font: String,
    /// The height of the room it is in, in whole points.
    pub room: i32,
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
            install_dir: None,
            built_scenario: Scenario::default(),
            scenarios,
            current: 0,
            unsaved: None,
            cut: Vec::new(),
            before_several: None,
            tree: None,
            theme: None,
            open: Vec::new(),
            hover: None,
            notes: Vec::new(),
            built_for: 0,
            attempted_for: 0,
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
            pictures_made: 0,
            pinned_for: None,
            path_draft: None,
            pinned: Vec::new(),
            selected: None,
            reveal: false,
            extra_notes: Vec::new(),
            font_notes: Vec::new(),
            unloadable_fonts: Vec::new(),
            notes_open: false,
            marks: BuildMarks::default(),
            explained: ExplainCache::default(),
            cache: PreviewCache::default(),
            titles: HashMap::new(),
            keys: None,
            columns: None,
            rows: HashMap::new(),
        }
    }

    /// Why the entry at `file`/`range` is left out of the current menu. An entry the tree has no
    /// trace of, inside a hidden menu, is left out with it (as the inspector says).
    pub fn hidden_reason(&self, file: &Path, range: rowan::TextRange) -> Option<&str> {
        self.marks.hidden_reason(file, range)
    }

    /// Why the shown entry's expressions could not be decided (empty when they could).
    pub fn undetermined_reasons(&self, file: &Path, range: rowan::TextRange) -> &[String] {
        self.marks.undetermined_reasons(file, range)
    }

    /// The tree's account of the entry at `source`, cached per entry and build.
    pub fn explain(&mut self, file: &Path, range: rowan::TextRange) -> Option<&Explain> {
        self.explained
            .lookup(self.tree.as_ref(), self.rebuilds, file, range)
    }

    /// How many inspector field values and icons were evaluated (cache misses).
    pub fn field_evaluations(&self) -> u64 {
        self.cache.evaluations()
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
        let source = SourceRef {
            file: file.to_path_buf(),
            range,
        };
        let (build, cache) = self.build_and_cache();
        cache.field_value(build.as_ref(), system, key, &source, expr)
    }

    /// The files whose refreshed text is not what the current tree was built from: `None` when
    /// that is all of them (a build is owed, or the preview is hidden).
    pub(crate) fn outdated_files(&self, ws: &Workspace) -> Option<Vec<PathBuf>> {
        (self.tree.is_some() && self.built_for == ws.generation()).then(|| ws.stale_files())
    }

    /// The title of the entry at `file`/`range` as the menu shows it in the current scenario;
    /// `entry` finds it in the text the tree was built from, and is asked once per build. An
    /// entry the menu leaves out has its title evaluated on its own. `None` without a title, or
    /// when it is empty or can't be decided.
    pub(crate) fn title(
        &mut self,
        system: &dyn System,
        file: &Path,
        range: rowan::TextRange,
        entry: impl FnOnce() -> Option<Entry>,
    ) -> Option<ShownTitle> {
        let key = mark_key(file, range.start());
        if let Some(hit) = self.titles.get(&key) {
            return hit.clone();
        }
        let title = entry().and_then(|e| self.find_title(system, file, range, &e));
        self.titles.insert(key, title.clone());
        title
    }

    fn find_title(
        &mut self,
        system: &dyn System,
        file: &Path,
        range: rowan::TextRange,
        entry: &Entry,
    ) -> Option<ShownTitle> {
        let PropValue::Expr(expr) = entry.prop("title")?.value() else {
            return None;
        };
        let title = match self.marks.title(file, range) {
            Some(title) => title.to_string(),
            None => match self.field_value(system, file, range, "title", &expr)? {
                FieldValue::Text(title) => title,
                _ => return None,
            },
        };
        let text = as_label(&shown_title(&title));
        (!text.is_empty()).then(|| ShownTitle {
            text,
            written: as_label(&expr.text().to_string()),
        })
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
        let source = SourceRef {
            file: file.to_path_buf(),
            range,
        };
        let (build, cache) = self.build_and_cache();
        cache.icon(build.as_ref(), system, key, &source, decl)
    }

    /// The icon of the menu's node at `path`, one of Windows' own included. Cached like
    /// [`Self::field_value`].
    pub(crate) fn node_icon(&mut self, system: &dyn System, path: &NodePath) -> Option<IconSource> {
        let (build, cache) = self.build_and_cache();
        cache.node_icon(build.as_ref(), system, path)
    }

    /// Runs `f` in the environment the current tree was built in.
    pub(crate) fn with_env<R>(&self, system: &dyn System, f: impl FnOnce(&PreviewEnv) -> R) -> R {
        const NO_COLOR: nss_eval::Rgba = nss_eval::Rgba {
            r: 0,
            g: 0,
            b: 0,
            a: 0,
        };
        let pending = FontsPending(system);
        let system: &dyn System = if self.provisional { &pending } else { system };
        let theme = self.theme.as_ref();
        f(&PreviewEnv {
            scenario: &self.built_scenario,
            system,
            theme_dark: theme.is_some_and(|t| t.dark),
            // Without a theme there is no tree either, and nothing is evaluated.
            image_colors: theme.map_or([NO_COLOR; 3], |t| t.image_colors),
        })
    }

    /// The build to evaluate against (none without a tree or theme), and the cache to fill.
    fn build_and_cache(&mut self) -> (Option<BuildView<'_>>, &mut PreviewCache) {
        let Self {
            tree,
            theme,
            built_scenario,
            provisional,
            cache,
            ..
        } = self;
        let build = match (tree.as_ref(), theme.as_ref()) {
            (Some(tree), Some(theme)) => Some(BuildView {
                tree,
                theme,
                scenario: built_scenario,
                provisional: *provisional,
            }),
            _ => None,
        };
        (build, cache)
    }

    /// The keys of `section` (`theme` or `settings`) as the last build saw them: their sources
    /// and effective values. `None` before the first build.
    pub(crate) fn keys(&self, section: &str) -> Option<&SectionKeys> {
        self.keys.as_ref()?.section(section)
    }

    /// The rows of the menu at `path` in the current build (empty: the right-click menu), worked
    /// out once per build. `None` when the menu isn't there any more, or before the first build.
    pub fn column(&mut self, path: &[RowKey]) -> Option<&Arc<[Row]>> {
        let columns = self.columns.as_ref()?;
        if !self.rows.contains_key(path) {
            let rows = columns.rows(path).map(Arc::from);
            self.rows.insert(path.to_vec(), rows);
        }
        self.rows.get(path)?.as_ref()
    }

    /// The path to the entry at `source` in the current build, as [`Columns::path_to`] gives it.
    pub fn path_to(&self, source: &SourceRef) -> Option<Vec<RowKey>> {
        self.columns.as_ref()?.path_to(source)
    }

    /// [`Self::column`] of a menu that is not open yet.
    pub(crate) fn rows_of(&self, path: &[RowKey]) -> Option<Vec<Row>> {
        self.columns.as_ref()?.rows(path)
    }

    /// The path to the row `key` is in the current build, itself included; `None` when it is gone.
    pub(crate) fn path_of(&self, key: &RowKey) -> Option<Vec<RowKey>> {
        self.columns.as_ref()?.path_of(key)
    }

    /// The submenus around the row `key` in the current build.
    pub(crate) fn menus_around(&self, key: &RowKey) -> Option<Nesting> {
        self.columns.as_ref()?.menus_around(key)
    }

    /// The row `key` is in the current build.
    pub(crate) fn row(&self, key: &RowKey) -> Option<&Row> {
        self.columns.as_ref()?.row(key)
    }

    /// The submenu hover delay: the effective `settings.showdelay` of the last build.
    pub fn show_delay(&self) -> Duration {
        self.show_delay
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
        self.unsaved.as_ref().unwrap_or(&self.scenarios[i])
    }

    /// Whether the current scenario is a changed copy that is not in the list.
    pub(crate) fn is_unsaved(&self) -> bool {
        self.unsaved.is_some()
    }

    /// What the current scenario is called in the window.
    pub(crate) fn scenario_title(&self) -> String {
        let name = &self.scenario().name;
        match self.is_unsaved() {
            true => format!("{name}{NOT_SAVED}"),
            false => name.clone(),
        }
    }

    /// Makes scenario `i` current; out of range is ignored. A changed copy is dropped.
    pub fn select_scenario(&mut self, i: usize) {
        if i < self.scenarios.len() && (i != self.current || self.is_unsaved()) {
            self.current = i;
            self.unsaved = None;
            self.cut.clear();
            self.before_several = None;
            self.path_draft = None;
            self.scenario_changed();
        }
    }

    /// Another menu is to be built. What is open is a place in this one, where the other can have
    /// something else: only the menus around the selected entry open in it.
    fn scenario_changed(&mut self) {
        self.open.clear();
        self.dirty = true;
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

    /// Selects one thing or several instead (`sc`). The disk is checked as before the last time when
    /// nothing else of the selection was changed since.
    pub(crate) fn switch_several(&mut self, mut sc: Scenario) {
        let before = self.scenario().use_real_paths;
        if let Some(real) = self.before_several.take() {
            sc.use_real_paths = real;
        }
        self.edit_scenario(sc);
        self.before_several = Some(before);
    }

    /// A path that is still being typed counts as finished.
    pub(crate) fn finish_path(&mut self) {
        let Some((i, path, _)) = self.path_draft.take() else {
            return;
        };
        let mut sc = self.scenario().clone();
        set_path(&mut sc, i, path);
        self.edit_scenario(sc);
    }

    /// Makes a copy with these settings the current scenario. One of the list that is the same but
    /// for its name is selected instead, the one the copy was made from before others.
    pub fn edit_scenario(&mut self, scenario: Scenario) {
        let now = self.scenario();
        if *now == scenario {
            return;
        }
        let selected = |s: &Scenario| (s.target, s.paths.clone(), s.use_real_paths);
        let is_there = now.target == scenario.target;
        if selected(now) != selected(&scenario) {
            self.before_several = None;
        }
        if !is_there {
            self.cut.clear();
        }
        let is_same = |s: &Scenario| {
            let named = Scenario {
                name: scenario.name.clone(),
                ..s.clone()
            };
            named == scenario
        };
        let same = std::iter::once(self.current)
            .chain(0..self.scenarios.len())
            .find(|i| self.scenarios.get(*i).is_some_and(is_same));
        match same {
            Some(i) => {
                self.current = i;
                self.unsaved = None;
            }
            None => self.unsaved = Some(scenario),
        }
        self.scenario_changed();
    }

    /// The detected install's folder, `app.dir` for scenarios that set none of their own.
    pub fn set_install_dir(&mut self, dir: Option<&Path>) {
        let dir = dir.map(|d| d.to_string_lossy().into_owned());
        if self.install_dir != dir {
            self.install_dir = dir;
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

    /// Whether the text or the scenario changed since the last build.
    pub fn needs_rebuild(&self, ws: &Workspace) -> bool {
        self.dirty || self.attempted_for != ws.generation()
    }

    /// Builds the theme and menu tree for the current scenario from the workspace's preview
    /// project (files with parse errors shown from their last good text).
    pub fn rebuild(&mut self, ws: &Workspace, system: &dyn System) {
        let started = Instant::now();
        let project = ws.preview_project();
        let mut scenario = self.scenario().clone();
        if let Some(dir) = &self.install_dir
            && scenario.install_dir == nss_eval::DEFAULT_INSTALL_DIR
        {
            scenario.install_dir = dir.clone();
        }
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
            let tree = build_menu_with_budget(&project, &env, budget);
            let keys = BuildKeys::of(&project, &tree, &env);
            let columns = Columns::of(&project, &tree);
            (theme, tree, keys, columns)
        }));
        self.build_time = started.elapsed();
        self.attempted_for = ws.generation();
        self.dirty = false;
        let Ok((theme, tree, keys, columns)) = built else {
            // Keep the last good tree (`built_for` still says of which text), and do not retry
            // until the text or scenario changes.
            let note = "preview build failed; showing the last good menu".to_string();
            if !self.notes.contains(&note) {
                self.notes.push(note);
            }
            return;
        };
        self.show_delay = show_delay(&keys.settings);
        self.keys = Some(keys);

        let mut notes = Vec::new();
        if let Some(e) = &self.load_error {
            notes.push(format!("saved situations: {e}"));
        }
        for path in ws.stale_files() {
            let shown = path.strip_prefix(ws.root()).unwrap_or(&path);
            notes.push(format!(
                "showing last good version of {} (it has parse errors)",
                shown.display()
            ));
        }
        notes.extend(theme.notes.iter().cloned());
        notes.extend(tree.notes.iter().cloned());
        notes.extend(self.extra_notes.iter().cloned());
        // The fonts are looked up again when the menu is drawn.
        self.font_notes.clear();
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
        // Places in the last tree. The next sync derives them again but only extends `open`, never
        // replaces a hovered chain.
        self.selected = None;
        self.pinned.clear();
        self.marks = BuildMarks::of(&tree);
        self.tree = Some(tree);
        self.theme = Some(theme);
        self.built_scenario = scenario;
        self.built_for = ws.generation();
        self.rebuilds += 1;
        // Evaluated fields belong to one build.
        self.cache.clear();
        self.titles.clear();
        self.columns = Some(columns);
        self.rows.clear();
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

    /// Says what is wrong with the current theme's fonts, in place of what it said before:
    /// `missing` for its text font, and any it uses that failed to load (`failed` are new ones).
    pub(crate) fn set_font_notes(&mut self, missing: Option<String>, failed: Vec<String>) {
        self.unloadable_fonts.extend(failed);
        let used = |family: &str| {
            self.theme.as_ref().is_some_and(|t| {
                [Some(t.font_name.as_str()), t.glyph_font.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|name| {
                        family
                            .to_lowercase()
                            .starts_with(&name.trim().to_lowercase())
                    })
            })
        };
        let failed = self.unloadable_fonts.iter().filter(|f| used(f));
        let failed = failed.map(|f| format!("font '{f}' did not load, using Segoe UI"));
        let now: Vec<String> = missing.into_iter().chain(failed).collect();
        if now != self.font_notes {
            self.notes.retain(|n| !self.font_notes.contains(n));
            self.notes.extend(now.iter().cloned());
            self.font_notes = now;
        }
    }

    /// App selection → preview: the row of `chosen` becomes the selected row, and its chain opens
    /// (and stays pinned open). `key` is its row in the columns, when it has one. A new selection
    /// (`reveal`) re-opens its chain; a new build only re-derives it.
    pub(crate) fn sync_selection(&mut self, chosen: Chosen, key: Option<&RowKey>) {
        let Some(tree) = &self.tree else { return };
        let now = (chosen, key.cloned(), self.rebuilds);
        if self.pinned_for.as_ref() == Some(&now) {
            return;
        }
        let node_of = |key: &RowKey| self.row(key).and_then(|r| r.node.clone());
        // The menus to open for it lead to `at`.
        let (selected, at) = match (key, &now.0.0) {
            (Some(key), _) => match node_of(key) {
                Some(node) => (Some(node.clone()), Some(node)),
                // It doesn't show: up to the last menu around it that does.
                None => {
                    let around = self.path_of(key).unwrap_or_default();
                    (None, around.iter().rev().find_map(node_of))
                }
            },
            (None, Some(sel)) => {
                let node = find_source(tree, sel);
                let source = |p: &NodePath| node_at(tree, p)?.source.as_ref().map(|s| s.range);
                let is_it =
                    |p: &NodePath| source(p).is_some_and(|r| r.start() == sel.range.start());
                (node.clone().filter(is_it), node)
            }
            (None, None) => (None, None),
        };
        let pinned = at.map(|p| chain_to(tree, &p)).unwrap_or_default();
        self.selected = selected;
        self.pinned = pinned;
        // `reveal` alone stays while what is selected is hidden.
        let is_new = self.reveal
            && now.0 != (None, None)
            && self.pinned_for.as_ref().map(|p| &p.0) != Some(&now.0);
        if is_new || self.pinned.starts_with(&self.open) {
            self.open = self.pinned.clone();
        }
        self.pinned_for = Some(now);
    }

    /// The first entry in the open menus that `is_it`.
    pub(crate) fn shown_row(&self, is_it: impl Fn(&RowKey) -> bool) -> Option<RowKey> {
        let menus = self.open.iter().filter_map(|p| self.node(p));
        let rows = menus.flat_map(|menu| &menu.children);
        let rows = self.tree.iter().flat_map(|t| &t.root).chain(rows);
        let mut entries = rows.filter(|n| n.kind != NodeKind::Separator);
        entries.find_map(|n| n.key().filter(&is_it))
    }

    fn node(&self, path: &NodePath) -> Option<&nss_preview::MenuNode> {
        node_at(self.tree.as_ref()?, path)
    }

    /// Opens the menus around the selected row again, after others were looked at, and has it
    /// scrolled to. Returns it or, when it doesn't show, the last menu around it that does, or the
    /// first row.
    pub(crate) fn return_to_selected(&mut self) -> Option<RowKey> {
        self.open = self.pinned.clone();
        self.reveal |= self.selected.is_some();
        match self.selected.as_ref().or(self.pinned.last()) {
            Some(path) => self.node(path)?.key(),
            None => self.shown_row(|_| true),
        }
    }

    /// Saves the current scenario under `name` (replacing a saved one of that name) into the file
    /// as it is now, reads the file again and makes the scenario current. A file that is not
    /// valid TOML is moved aside, never overwritten; if that fails, nothing is saved.
    pub fn save_as(&mut self, root: &Path, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("a situation needs a name".into());
        }
        let mut scenario = self.scenario().clone();
        scenario.name = name.to_string();
        let moved =
            save_scenario(root, &scenario).map_err(|e| format!("situation not saved: {e}"))?;
        if let Some(backup) = moved {
            self.add_note(format!("moved the unreadable scenarios.toml to {backup}"));
        }
        let cut = std::mem::take(&mut self.cut);
        self.load(root);
        self.select_scenario_named(name);
        self.cut = cut;
        Ok(())
    }

    /// Takes the current scenario, a saved one, out of the file. Its settings stay as a copy.
    pub(crate) fn delete_saved(&mut self, root: &Path) -> Result<(), String> {
        let scenario = self.scenario().clone();
        remove_scenario(root, &scenario.name).map_err(|e| format!("situation not deleted: {e}"))?;
        self.load(root);
        self.edit_scenario(scenario);
        Ok(())
    }

    /// Reads the file again. The first scenario is current then.
    fn load(&mut self, root: &Path) {
        (self.scenarios, self.load_error) = load_scenarios(root);
        self.current = 0;
        self.unsaved = None;
        self.before_several = None;
        self.dirty = true;
    }
}

/// Sets path number `i` of `sc`; one that has none gets a first.
pub(crate) fn set_path(sc: &mut Scenario, i: usize, path: String) {
    match sc.paths.get_mut(i) {
        Some(slot) => *slot = path,
        None if i == 0 && !path.is_empty() => sc.paths.push(path),
        None => {}
    }
}

/// The effective `settings.showdelay` (milliseconds), else the default.
fn show_delay(settings: &SectionKeys) -> Duration {
    settings
        .values
        .get("showdelay")
        .and_then(|kv| match &kv.value {
            FieldValue::Text(t) => t.trim().parse::<f64>().ok().filter(|n| n.is_finite()),
            _ => None,
        })
        .map_or(DEFAULT_SHOW_DELAY, |ms| {
            Duration::from_millis(ms.clamp(0.0, MAX_SHOW_DELAY_MS) as u64)
        })
}

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    a == b || nss_model::project::key_of(a) == nss_model::project::key_of(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_notes_follow_the_theme() {
        let td = tempfile::tempdir().unwrap();
        std::fs::write(td.path().join("shell.nss"), "theme.font.name='Ari'").unwrap();
        let ws = Workspace::open(td.path()).unwrap();
        let mut p = PreviewState::new(Some(ws.root()));
        p.add_note("kept".into());
        let mut said = |missing: Option<&str>, failed: &[&str]| {
            p.rebuild(&ws, &nss_eval::FakeSystem::new());
            let failed = failed.iter().map(|f| f.to_string()).collect();
            p.set_font_notes(missing.map(String::from), failed);
            p.notes.clone()
        };
        assert_eq!(said(Some("no 'A'"), &[]), ["kept", "no 'A'"]);
        assert_eq!(said(Some("no 'Ar'"), &[]), ["kept", "no 'Ar'"]);
        // One that did not load is only worth a note while the theme uses it.
        let failed = "font 'ari|400' did not load, using Segoe UI";
        assert_eq!(said(None, &["ari|400", "other"]), ["kept", failed]);
        assert_eq!(said(None, &[]), ["kept", failed]);
    }
}
