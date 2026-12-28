//! `build_menu`: the Windows items for a scenario, changed by the user's `modify`/`remove` rules,
//! plus the user's own `item`/`menu`/`separator` entries, placed and evaluated.
//!
//! Nothing here executes anything: expressions go through the `nss-eval` evaluator, whose side
//! effects are skipped. A condition or property that cannot be decided never hides an entry; it
//! adds a reason to the node so the preview can draw it dashed.

mod assemble;
mod decls;
mod entries;
mod props;
mod rules;
mod system;
mod values;

pub(crate) use decls::literal_text;
pub(crate) use props::{Prop, parse_vis, prop_of, raw};
pub(crate) use values::{eval_field, eval_global_vars, eval_image_decl, project_globals};

use crate::columns::{Listing, RowKey};
use crate::drop::capitalised;
use crate::matchers::{FindPattern, menu_path};
use crate::system_items::lookup;
use crate::tree::{Hidden, Idle, MenuNode, MenuTree, NodeKind, RuleLog, SourceRef};
use assemble::inherit_images;
use decls::{Numbers, collect_loc, nest};
use nss_eval::{
    Context, EvalError, Evaluator, Rgba, Scenario, ScenarioCtx, System, ThisItem, Value,
    assigned_vars, is_fixed,
};
use nss_model::project::Project;
use nss_model::{Entry, plain_title, walk_entries};
use nss_syntax::SyntaxNode;
use props::target_label;
use rowan::TextRange;
use rules::{Gone, RIGHT_CLICK_MENU};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Everything the pipeline reads besides the project.
pub struct PreviewEnv<'a> {
    pub scenario: &'a Scenario,
    pub system: &'a dyn System,
    pub theme_dark: bool,
    pub image_colors: [Rgba; 3],
}

/// The scenario context with a `this` that can change while one `Evaluator` (and its variables)
/// lives on.
struct PreviewCtx<'a> {
    env: &'a PreviewEnv<'a>,
    loc: &'a HashMap<String, String>,
    this: RefCell<Option<ThisItem>>,
}

impl PreviewCtx<'_> {
    fn scenario_ctx(&self) -> ScenarioCtx<'_> {
        ScenarioCtx {
            scenario: self.env.scenario,
            system: self.env.system,
            this: self.this.borrow().clone(),
            loc: self.loc,
            theme_dark: self.env.theme_dark,
            image_colors: self.env.image_colors,
        }
    }
}

impl Context for PreviewCtx<'_> {
    fn call(
        &self,
        ev: &mut Evaluator,
        name: &[String],
        args: &[Value],
    ) -> Result<Value, EvalError> {
        self.scenario_ctx().call(ev, name, args)
    }

    fn member(&self, ev: &mut Evaluator, name: &[String]) -> Result<Value, EvalError> {
        self.scenario_ctx().member(ev, name)
    }
}

/// An entry with the entries of its menu body.
pub(crate) struct Decl {
    pub(crate) file: PathBuf,
    pub(crate) entry: Entry,
    /// As on [`MenuNode::nth`]; 0 for what isn't a row.
    pub(crate) nth: usize,
    pub(crate) kids: Vec<Decl>,
}

/// A top-level `$name = expr` (the expression is absent for `$name =`).
pub(crate) type GlobalDecl = (String, Option<SyntaxNode>);

type ImageDecls = BTreeMap<String, (PathBuf, SyntaxNode)>;

type Flat = Vec<(PathBuf, Entry, usize)>;

/// Where an entry goes, from `menu`, `pos` and `sep`. For a Windows item the last matching rule
/// decides: one without `pos` or `sep` puts them back to their defaults, as in Shell.
#[derive(Debug, Clone, Default)]
struct Place {
    menu: Option<String>,
    pos: Option<Pos>,
    /// `(before, after)`.
    sep: Option<(bool, bool)>,
}

#[derive(Debug, Clone)]
enum Pos {
    Top,
    Bottom,
    Middle,
    Auto,
    Index(i64),
    /// `indexof:n:title`: `n` places after the first item matching the pattern. `indexof:n,p:title`
    /// has the position for when there is none: Shell knows `top` and `middle`, else the end.
    After(i64, String, Box<Pos>),
}

/// A node while the pipeline works on it; `n.children` stays empty until the end.
struct B {
    uid: u32,
    n: MenuNode,
    place: Place,
    kids: Vec<B>,
}

/// Where a node sits, for `this.pos`, `this.count`, `this.level` and `this.parent`.
#[derive(Clone)]
pub(crate) struct Info {
    pub(crate) pos: usize,
    pub(crate) count: usize,
    pub(crate) level: u32,
    pub(crate) parent_title: Option<String>,
}

/// The `this` an entry's expressions see.
pub(crate) fn this_item(n: &MenuNode, info: &Info) -> ThisItem {
    ThisItem {
        id: n.sys_id.clone(),
        title: n.title.clone(),
        kind: match n.kind {
            NodeKind::Item => 0,
            NodeKind::Menu => 1,
            NodeKind::Separator => 2,
        },
        pos: i32::try_from(info.pos).unwrap_or(i32::MAX),
        count: info.count,
        level: info.level,
        parent_title: info.parent_title.clone(),
        sys: n.source.is_none(),
    }
}

pub(crate) enum Vis {
    Normal,
    Disabled,
    Label,
    /// With the text that explains it.
    Hide(String),
}

enum Cond {
    Yes,
    No,
    Unknown(String),
    /// The expression would act on the machine; it decides nothing.
    SideEffect,
}

type Saved = Vec<(String, Option<Value>)>;

struct Builder<'a> {
    project: &'a Project,
    scenario: &'a Scenario,
    ctx: &'a PreviewCtx<'a>,
    ev: Evaluator<'a>,
    hidden: Vec<Hidden>,
    rules: Vec<RuleState>,
    notes: Vec<String>,
    next_uid: u32,
    switches: Switches,
    /// The menu-scoped `$vars` in scope while the rules are read.
    scope: Vec<(String, Value)>,
    /// Windows' own submenus by path.
    sys_menus: HashMap<String, u32>,
    /// Windows items a rule moved out of a submenu to the top level.
    to_root: Vec<B>,
    /// Windows items a rule moved to the menu with this path.
    moved: Vec<(String, B)>,
    /// The paths of those menus that there are none of.
    no_menu: HashSet<String>,
    /// New entries with a `menu=`.
    moved_new: Vec<MovedNew>,
    /// Hidden entries with a `menu=`, for the columns.
    hidden_new: Vec<HiddenNew<'a>>,
    /// The submenus that were filled, by the ids that lead to them.
    menus: Vec<(Vec<String>, RowKey)>,
    listing: Listing,
    /// The new submenus being filled, outermost first.
    popups: Vec<String>,
    /// Where the new top-level entries go, and how many items the top level holds while they
    /// are evaluated (see [`Builder::add_top_level`]).
    top_at: usize,
    top_count: usize,
}

/// `settings.new.enabled` and `settings.modify.*`: what Shell processes at all.
struct Switches {
    new: bool,
    modify: bool,
    title: bool,
    visibility: bool,
    parent: bool,
    position: bool,
    separator: bool,
}

impl Default for Switches {
    fn default() -> Self {
        Switches {
            new: true,
            modify: true,
            title: true,
            visibility: true,
            parent: true,
            position: true,
            separator: true,
        }
    }
}

/// A new entry on its way to the menu its `menu=` names.
struct MovedNew {
    /// The menu's titles from the root, as ids.
    ids: Vec<String>,
    /// `menu=` as written.
    dest: String,
    /// The submenu it is written in: Shell learns of the move only once that one was opened.
    written_in: Option<String>,
    b: B,
}

/// A new entry that was left out before its `menu=` was read. The value is only evaluated once
/// the menu is finished, with an evaluator of its own: it can set variables and take time.
struct HiddenNew<'a> {
    key: RowKey,
    menu: HiddenMenu<'a>,
}

enum HiddenMenu<'a> {
    Text(String),
    /// Boxed, as it is large: it has a copy of all variables.
    Computed(Box<(SyntaxNode, ThisItem, Evaluator<'a>)>),
}

/// The menu whose entries are being put in order.
struct Spot {
    /// The open submenus' ids, which a new entry's `menu=` is compared with.
    ids: Vec<String>,
    /// What the paths of the submenus in it start with.
    prefix: String,
    /// The menu itself; `None` is the top level.
    menu: Option<RowKey>,
}

/// The literal `type` and `mode` a menu passes to the rules written inside it.
#[derive(Clone, Default)]
struct Inherit {
    type_text: Option<String>,
    mode: Option<String>,
}

/// A rule's log while the rules run, with the counts its filter outcomes are built from.
struct RuleState {
    log: RuleLog,
    has_find: bool,
    has_where: bool,
    in_pattern: String,
    /// Entries the `find` matched.
    find_hits: u32,
    /// Some entry is in a menu that `in` takes.
    reached: bool,
    /// Of entries in a submenu, which it would move without a `find`.
    needs_find: bool,
    /// An earlier rule took away what it would have changed.
    too_late: Option<Gone>,
    /// The same of what its `find` names, but its `where` leaves out.
    too_late_unmet: Option<Gone>,
    /// Why it doesn't get at an entry its `find` names.
    unreachable: Option<String>,
    /// Entries the `where` was true, false and undetermined for.
    where_counts: [u32; 3],
}

impl RuleState {
    /// Why it changed nothing. `no_menu`: the menus that entries were moved to without there being
    /// one.
    fn idle(&self, no_menu: &HashSet<String>) -> Idle {
        const NOTHING: &str = "Changes nothing here";
        let idle = |short: &str, why: &str| Idle {
            short: capitalised(short),
            why: Some(capitalised(why)),
        };
        if let Some(why) = &self.log.skipped {
            return match why.strip_prefix("it ") {
                Some(short) => Idle {
                    short: capitalised(short),
                    why: None,
                },
                None => idle(NOTHING, why),
            };
        }
        let [_, no, unknown] = self.where_counts;
        if unknown > 0 {
            let why = format!("its where can't be evaluated for {unknown}");
            return idle("can't tell what it changes", &why);
        }
        if let Some(gone) = &self.too_late {
            return idle(NOTHING, &gone.why(no_menu));
        }
        if self.needs_find {
            const NEEDS_FIND: &str = "in a submenu a rule that moves needs a find";
            // Only the top level was asked then.
            return match no {
                0 => idle(NOTHING, NEEDS_FIND),
                _ => {
                    let unmet = "its where isn't met for any entry of Windows in";
                    let why = format!("{unmet} {RIGHT_CLICK_MENU}, and {NEEDS_FIND}");
                    idle(NOTHING, &why)
                }
            };
        }
        if self.has_find && no > 0 {
            let why = format!("it finds {no}, but its where isn't met for any");
            return idle("left out by its where", &why);
        }
        if let Some(gone) = &self.too_late_unmet {
            return idle(NOTHING, &gone.why_unmet(no_menu));
        }
        if self.has_find {
            let why = self.unreachable.as_deref();
            return idle(
                NOTHING,
                why.unwrap_or("no entry of this menu has such a name"),
            );
        }
        let place = match self.in_pattern.trim() {
            "*" => String::new(),
            p if menu_path(p).is_empty() => format!(" in {RIGHT_CLICK_MENU}"),
            p => format!(" in '{p}'"),
        };
        match self.reached {
            true => idle(
                NOTHING,
                &format!("its where isn't met for any entry of Windows{place}"),
            ),
            false => idle(NOTHING, &format!("Windows has no entries{place}")),
        }
    }

    fn finish(mut self, no_menu: &HashSet<String>) -> RuleLog {
        if self.log.applied.is_empty() {
            self.log.idle = Some(self.idle(no_menu));
        }
        if self.has_find {
            let text = format!("matched {}", self.find_hits);
            self.log.evaluated.push(("find".into(), text));
        }
        if self.has_where {
            let [yes, no, unknown] = self.where_counts;
            let mut text = format!("✓ for {yes}, ✗ for {no}");
            if unknown > 0 {
                text.push_str(&format!(", can't evaluate for {unknown}"));
            }
            self.log.evaluated.push(("where".into(), text));
        }
        self.log
    }
}

/// One `modify` or `remove` rule, with its filters read.
struct Rule {
    /// Index into `Builder::rules`.
    log: usize,
    entry: Entry,
    is_remove: bool,
    find: Option<FindPattern>,
    in_pattern: String,
    where_node: Option<SyntaxNode>,
    source: SourceRef,
    label: String,
    /// The `$vars` of the menus it is written in.
    vars: Vec<(String, Value)>,
}

/// What a rule does with an item.
enum Applied {
    Stays,
    Hide(String),
    /// To the menu with the path `dest`; empty is the top level.
    Move {
        dest: String,
        written: String,
    },
}

impl<'a> Builder<'a> {
    fn uid(&mut self) -> u32 {
        self.next_uid += 1;
        self.next_uid
    }

    fn node(&mut self, n: MenuNode) -> B {
        B {
            uid: self.uid(),
            n,
            place: Place::default(),
            kids: Vec::new(),
        }
    }

    fn label(&self, file: &Path, range: TextRange) -> String {
        let name = file
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().to_string());
        let start = usize::from(range.start());
        let line = self
            .project
            .file(file)
            .and_then(|f| f.text.get(..start))
            .map_or(1, |head| head.matches('\n').count() + 1);
        format!("{name}:{line}")
    }

    fn source_of(file: &Path, entry: &Entry) -> SourceRef {
        SourceRef {
            file: file.to_path_buf(),
            range: entry.syntax().text_range(),
        }
    }

    fn set_this(&self, n: &MenuNode, info: &Info) {
        *self.ctx.this.borrow_mut() = Some(this_item(n, info));
    }

    fn clear_this(&self) {
        *self.ctx.this.borrow_mut() = None;
    }

    fn hide(&mut self, source: SourceRef, reason: String, n: &MenuNode) {
        self.hidden.push(Hidden {
            source,
            reason,
            title: n.title.clone(),
            sys_id: n.sys_id.clone(),
            system: n.source.is_none(),
            origin: n.origin.clone(),
            nth: n.nth,
            modified_by: n.modified_by.clone(),
            evaluated: n.evaluated.clone(),
        });
    }
}

/// No place in the user's files.
fn no_source() -> SourceRef {
    SourceRef {
        file: PathBuf::new(),
        range: TextRange::default(),
    }
}

/// `title` under `path` in a menu path, as Shell compares it.
fn join(path: &str, title: &str) -> String {
    format!("{path}/{}", plain_title(title).to_lowercase())
        .trim_matches('/')
        .to_string()
}

/// The path of the menu these titles lead to.
fn path_of(titles: &[String]) -> String {
    titles.iter().fold(String::new(), |path, t| join(&path, t))
}

/// The time one [`build_menu`] may spend evaluating. Past it every remaining expression is
/// undetermined ("preview time budget"), so its entries are shown dashed, never hidden.
pub const BUILD_BUDGET: Duration = Duration::from_millis(250);

/// Builds the simulated menu for `env.scenario` from `project`'s in-memory text, within
/// [`BUILD_BUDGET`].
pub fn build_menu(project: &Project, env: &PreviewEnv) -> MenuTree {
    build_menu_with_budget(project, env, Some(BUILD_BUDGET))
}

/// Every entry of the project in import order.
fn flat_entries(project: &Project) -> Flat {
    let mut flat = Vec::new();
    walk_entries(project, &mut |file, entry, depth| {
        flat.push((file.to_path_buf(), entry.clone(), depth));
    });
    flat
}

/// The variables of `project` that have one value, whatever is right-clicked: declared once, as
/// something fixed, and set nowhere else.
pub fn fixed_variables(project: &Project) -> HashSet<String> {
    let flat = flat_entries(project);
    let mut values: HashMap<String, Option<SyntaxNode>> = HashMap::new();
    for (_, entry, depth) in &flat {
        if let Entry::VarDecl(v) = entry {
            // A second one makes it none.
            let value = v.value();
            let known = values.entry(v.name().to_lowercase());
            known.and_modify(|v| *v = None).or_insert(value);
        }
        if *depth == 0 {
            for name in assigned_vars(entry.syntax()) {
                values.insert(name, None);
            }
        }
    }
    let mut fixed = HashSet::new();
    loop {
        let more = values.iter().filter(|(name, value)| {
            let value = value.as_ref().filter(|_| !fixed.contains(*name));
            value.is_some_and(|v| is_fixed(v, &|var| fixed.contains(var)))
        });
        let more: Vec<String> = more.map(|(name, _)| name.clone()).collect();
        if more.is_empty() {
            return fixed;
        }
        fixed.extend(more);
    }
}

/// The project's entries as the pipeline reads them, each with those of its menu body.
pub(crate) fn declarations(project: &Project) -> Vec<Decl> {
    nested(flat_entries(project))
}

fn nested(flat: Flat) -> Vec<Decl> {
    nest(&mut flat.into_iter().peekable(), 0, &mut Numbers::new())
}

/// [`build_menu`] with an explicit overall time budget. `None` is no overall deadline (the
/// per-expression caps still apply), so the result does not depend on the machine's speed.
pub fn build_menu_with_budget(
    project: &Project,
    env: &PreviewEnv,
    budget: Option<Duration>,
) -> MenuTree {
    let flat = flat_entries(project);
    let loc = collect_loc(project, &flat);
    let ctx = PreviewCtx {
        env,
        loc: &loc,
        this: RefCell::new(None),
    };
    let mut b = Builder {
        project,
        scenario: env.scenario,
        ctx: &ctx,
        ev: Evaluator::new(&ctx),
        hidden: Vec::new(),
        rules: Vec::new(),
        notes: Vec::new(),
        next_uid: 0,
        switches: Switches::default(),
        scope: Vec::new(),
        sys_menus: HashMap::new(),
        to_root: Vec::new(),
        moved: Vec::new(),
        no_menu: HashSet::new(),
        moved_new: Vec::new(),
        hidden_new: Vec::new(),
        menus: Vec::new(),
        listing: Listing::default(),
        popups: Vec::new(),
        top_at: 0,
        top_count: 0,
    };
    b.ev.set_overall_deadline(budget.map(|d| Instant::now() + d));

    let (image_decls, global_decls) = b.globals(&flat);
    let decls = nested(flat);

    let items = lookup(
        &env.scenario.target,
        env.scenario.windows_build,
        env.scenario.keys.shift,
    )
    .unwrap_or_else(|| {
        b.notes.push(format!(
            "no Windows items are known for target {}",
            target_label(env.scenario.target)
        ));
        Vec::new()
    });
    let mut roots = b.system_nodes(&items, &[], None);
    let remove_duplicate = b.settings_cleanup(&mut roots);
    let mut rules = Vec::new();
    if b.switches.modify {
        b.read_rules(&decls, roots.len(), None, &mut rules);
        b.run_rules(&rules, &mut roots, None, 0);
    } else {
        b.skip_rules(&decls, "settings.modify.enabled is off");
    }
    b.settle_moved(&mut roots);
    let new = if b.switches.new {
        b.top_level_entries(&decls, &roots)
    } else {
        b.skip_new(&decls, "settings.new.enabled is off");
        Vec::new()
    };
    let top = Spot {
        ids: Vec::new(),
        prefix: String::new(),
        menu: None,
    };
    let mut roots = b.assemble(roots, new, Vec::new(), &top);
    for (dest, lost) in std::mem::take(&mut b.moved) {
        b.lost(&lost, &dest);
    }
    for m in std::mem::take(&mut b.moved_new) {
        b.lost(&m.b, &m.dest);
    }
    // settings.modify.remove.duplicate also covers what the config added.
    if let Some(source) = remove_duplicate {
        b.drop_where(&mut roots, &source, "duplicate");
    }
    // Before `finish`, so an entry whose inherited image is empty is dropped as blank.
    inherit_images(&mut roots, None);
    let root = b.finish(roots);
    b.look_for_names(&rules, &root);
    b.place_hidden();
    let no_menu = b.no_menu;
    let rules = b.rules.into_iter().map(|r| r.finish(&no_menu)).collect();

    MenuTree {
        root,
        hidden: b.hidden,
        rules,
        notes: b.notes,
        image_decls,
        global_decls,
        listing: b.listing,
        loc,
        ..MenuTree::default()
    }
}
