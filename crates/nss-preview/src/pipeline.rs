//! `build_menu`: the Windows items for a scenario, changed by the user's `modify`/`remove` rules,
//! plus the user's own `item`/`menu`/`separator` entries, placed and evaluated.
//!
//! Nothing here executes anything: expressions go through the `nss-eval` evaluator, whose side
//! effects are skipped. A condition or property that cannot be decided never hides an entry; it
//! adds a reason to the node so the preview can draw it dashed.

use crate::icons::{command_exe, icon_file};
use crate::matchers::{FindPattern, TypeFilter, in_matches, mode_matches};
use crate::system_items::{SysItem, lookup};
use crate::tree::{Hidden, MenuNode, MenuTree, NodeKind, RuleLog, SourceRef, VisState};
use nss_eval::{
    Context, EvalError, Evaluator, Rgba, Scenario, ScenarioCtx, System, Target, ThisItem, Value,
};
use nss_model::project::Project;
use nss_model::{
    AstNode, Entry, LiteralValue, PropValue, Root, VarDecl, literal_value, walk_entries,
};
use nss_syntax::{SyntaxKind, SyntaxNode};
use rowan::TextRange;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Everything the pipeline reads besides the project.
pub struct PreviewEnv<'a> {
    pub scenario: &'a Scenario,
    pub system: &'a dyn System,
    pub theme_dark: bool,
    pub image_colors: [Rgba; 3],
}

// ---- evaluation context ---------------------------------------------------------------------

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

// ---- declarations ---------------------------------------------------------------------------

/// An entry with the entries of its menu body.
struct Decl {
    file: PathBuf,
    entry: Entry,
    kids: Vec<Decl>,
}

/// A top-level `$name = expr` (the expression is absent for `$name =`).
pub(crate) type GlobalDecl = (String, Option<SyntaxNode>);
type ImageDecls = BTreeMap<String, (PathBuf, SyntaxNode)>;
type Flat = Vec<(PathBuf, Entry, usize)>;

fn nest(
    flat: &mut std::iter::Peekable<std::vec::IntoIter<(PathBuf, Entry, usize)>>,
    depth: usize,
) -> Vec<Decl> {
    let mut out = Vec::new();
    while flat.peek().is_some_and(|(_, _, d)| *d >= depth) {
        let Some((file, entry, _)) = flat.next() else {
            break;
        };
        let kids = if matches!(entry, Entry::Menu(_)) {
            nest(flat, depth + 1)
        } else {
            Vec::new()
        };
        out.push(Decl { file, entry, kids });
    }
    out
}

fn literal_text(expr: &SyntaxNode) -> Option<String> {
    Some(match literal_value(expr)? {
        LiteralValue::Str(s) | LiteralValue::Color(s) => s,
        LiteralValue::Number(n) => Value::Number(n).to_text(),
        LiteralValue::Glyph(c) => c.to_string(),
    })
}

fn is_lang_section(key: &[String]) -> bool {
    key.first().is_some_and(|k| k == "lang" || k == "loc")
}

/// `key = 'text'` assignments of a language file or of the entries of a `lang{}` block.
fn lang_entries(
    entries: impl Iterator<Item = Entry>,
    prefix: &[String],
    out: &mut HashMap<String, String>,
) {
    for entry in entries {
        match entry {
            Entry::Assign(a) => {
                let mut key = prefix.to_vec();
                key.extend(a.key());
                if let (false, Some(text)) =
                    (key.is_empty(), a.value().and_then(|v| literal_text(&v)))
                {
                    out.insert(key.join("."), text);
                }
            }
            Entry::Section(s) => {
                let key = s.key();
                if prefix.is_empty() && key.len() == 1 && is_lang_section(&key) {
                    lang_entries(s.children().into_iter(), &[], out);
                } else {
                    let mut p = prefix.to_vec();
                    p.extend(key);
                    lang_entries(s.children().into_iter(), &p, out);
                }
            }
            _ => {}
        }
    }
}

/// `loc.key` texts from `import lang` files and `lang{}`/`loc{}` sections, in import order.
fn collect_loc(project: &Project, flat: &Flat) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for (file, entry, depth) in flat {
        if *depth != 0 {
            continue;
        }
        match entry {
            Entry::Section(s) if is_lang_section(&s.key()) => {
                lang_entries(s.children().into_iter(), &[], &mut map);
            }
            Entry::Assign(a)
                if a.syntax()
                    .parent()
                    .is_some_and(|p| p.kind() == SyntaxKind::ROOT) =>
            {
                let key = a.key();
                if key.len() > 1
                    && is_lang_section(&key)
                    && let Some(text) = a.value().and_then(|v| literal_text(&v))
                {
                    map.insert(key[1..].join("."), text);
                }
            }
            Entry::Import(i) if i.is_lang() => {
                let range = i.syntax().text_range();
                let target = project
                    .imports
                    .iter()
                    .find(|e| e.lang && e.exists && e.from == *file && e.range == range)
                    .and_then(|e| project.file(&e.to));
                if let Some(sf) = target {
                    lang_entries(Root::parse(&sf.text).0.entries(), &[], &mut map);
                }
            }
            _ => {}
        }
    }
    map
}

// ---- working tree ---------------------------------------------------------------------------

/// A requested move, from `pos`, `menu` and `sep`.
#[derive(Debug, Clone)]
struct Place {
    seq: u32,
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
    /// `indexof:n:title`: `n` places after the item with that title.
    After(i64, String),
}

/// A node while the pipeline works on it; `n.children` stays empty until the end.
struct B {
    uid: u32,
    n: MenuNode,
    places: Vec<Place>,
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

/// A property as written.
enum Prop {
    Absent,
    Bare,
    Val(SyntaxNode),
}

fn prop_of(entry: &Entry, name: &str) -> Prop {
    match entry.prop(name).map(|p| (p.has_assign(), p.value())) {
        None => Prop::Absent,
        Some((_, PropValue::Expr(n) | PropValue::Block(n))) => Prop::Val(n),
        Some((true, PropValue::Bare)) => Prop::Absent,
        Some((false, PropValue::Bare)) => Prop::Bare,
    }
}

fn raw(n: &SyntaxNode) -> String {
    n.text().to_string().trim().to_string()
}

/// Lowercase with `&` removed, as titles are compared.
fn clean(s: &str) -> String {
    s.replace('&', "").trim().to_lowercase()
}

fn target_label(t: Target) -> &'static str {
    match t {
        Target::File => "File",
        Target::Dir => "Folder",
        Target::Drive(_) => "Drive",
        Target::Back(_) => "Background",
        Target::Desktop => "Desktop",
        Target::Taskbar => "Taskbar",
        Target::RecycleBin => "Recycle Bin",
        Target::Namespace => "Namespace",
        Target::Computer => "Computer",
        Target::TitleBar => "Title bar",
        Target::Edit => "Edit",
        Target::Start => "Start",
    }
}

/// Splits a title at its first tab (a real one or a written `\t`) into title and keys.
fn split_tab(text: &str) -> (String, Option<String>) {
    let real = text.find('\t').map(|i| (i, 1));
    let written = text.find("\\t").map(|i| (i, 2));
    let hit = match (real, written) {
        (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
        (a, b) => a.or(b),
    };
    match hit {
        Some((i, len)) => {
            let keys = text[i + len..].trim();
            (
                text[..i].trim_end().to_string(),
                (!keys.is_empty()).then(|| keys.to_string()),
            )
        }
        None => (text.to_string(), None),
    }
}

fn set_title(n: &mut MenuNode, text: &str) {
    let (title, keys) = split_tab(text);
    n.title = title;
    if keys.is_some() {
        n.keys = keys;
    }
}

fn parse_pos(v: &Value) -> Option<Pos> {
    match v {
        Value::Number(n) => Some(Pos::Index(*n as i64)),
        Value::Str(s) => {
            let lower = s.trim().to_lowercase();
            Some(match lower.as_str() {
                "top" => Pos::Top,
                "bottom" => Pos::Bottom,
                "middle" => Pos::Middle,
                "auto" | "" => Pos::Auto,
                _ if lower.starts_with("indexof:") => {
                    let rest = s.trim().get("indexof:".len()..).unwrap_or_default();
                    let (n, title) = rest.split_once(':').unwrap_or(("1", rest));
                    Pos::After(n.trim().parse().unwrap_or(1), title.to_string())
                }
                _ => v.as_number().map_or(Pos::Auto, |n| Pos::Index(n as i64)),
            })
        }
        _ => None,
    }
}

fn parse_sep(v: &Value) -> Option<(bool, bool)> {
    match v {
        Value::Bool(true) => Some((true, true)),
        Value::Str(s) => match s.trim().to_lowercase().as_str() {
            "top" | "before" => Some((true, false)),
            "bottom" | "after" => Some((false, true)),
            "both" => Some((true, true)),
            _ => None,
        },
        _ => None,
    }
}

enum Vis {
    Normal,
    Disabled,
    Label,
    /// With the text that explains it.
    Hide(String),
}

fn parse_vis(v: &Value, source: &str) -> Vis {
    match v {
        Value::Bool(false) => Vis::Hide(format!("vis: {source} is false")),
        Value::Number(n) if *n == 0.0 => Vis::Hide(format!("vis: {source} is false")),
        Value::Str(s) => match s.trim().to_lowercase().as_str() {
            "remove" | "hidden" => Vis::Hide(format!("vis is {}", s.trim().to_lowercase())),
            "disable" | "disabled" => Vis::Disabled,
            "static" | "label" => Vis::Label,
            _ => Vis::Normal,
        },
        _ => Vis::Normal,
    }
}

enum Cond {
    Yes,
    No,
    Unknown(String),
    /// The expression would act on the machine; it decides nothing.
    SideEffect,
}

// ---- the builder ----------------------------------------------------------------------------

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
    next_seq: u32,
    /// Where the new top-level entries go, and how many items the top level holds while they
    /// are evaluated (see [`Builder::add_top_level`]).
    top_at: usize,
    top_count: usize,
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
    /// Entries the `find` matched.
    find_hits: u32,
    /// Entries the `where` was true, false and undetermined for.
    where_counts: [u32; 3],
}

impl RuleState {
    fn finish(mut self) -> RuleLog {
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
struct Rule<'e> {
    /// Index into `Builder::rules`.
    log: usize,
    entry: &'e Entry,
    is_remove: bool,
    find: Option<FindPattern>,
    in_pattern: String,
    where_node: Option<SyntaxNode>,
    source: SourceRef,
    label: String,
}

impl<'a> Builder<'a> {
    fn uid(&mut self) -> u32 {
        self.next_uid += 1;
        self.next_uid
    }

    fn seq(&mut self) -> u32 {
        self.next_seq += 1;
        self.next_seq
    }

    fn node(&mut self, n: MenuNode) -> B {
        B {
            uid: self.uid(),
            n,
            places: Vec::new(),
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

    /// Starts the log of the rule at `source`; returns its index.
    fn log_rule(&mut self, source: &SourceRef, skipped: Option<String>) -> usize {
        self.rules.push(RuleState {
            log: RuleLog {
                source: source.clone(),
                skipped,
                applied: Vec::new(),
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
    fn skip_rules(&mut self, decls: &[Decl], why: &str) {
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

    fn hide(&mut self, source: SourceRef, reason: String, n: &MenuNode) {
        self.hidden.push(Hidden {
            source,
            reason,
            title: n.title.clone(),
            sys_id: n.sys_id.clone(),
            evaluated: n.evaluated.clone(),
        });
    }

    // ---- variables ----

    fn declare(&mut self, saved: &mut Saved, name: &str, value: Value) {
        saved.push((name.to_string(), self.ev.var(name).cloned()));
        self.ev.set_var(name, value);
    }

    fn restore(&mut self, saved: Saved) {
        for (name, old) in saved.into_iter().rev() {
            match old {
                Some(v) => self.ev.set_var(&name, v),
                None => self.ev.unset_var(&name),
            }
        }
    }

    fn declare_var(&mut self, entry: &Entry, saved: &mut Saved) {
        let Entry::VarDecl(v) = entry else { return };
        let value = var_value(&mut self.ev, v);
        self.declare(saved, &v.name(), value);
    }

    // ---- evaluating properties ----

    /// The value of `n`, or `None` after noting why it is undetermined on `b`.
    fn value_of(&mut self, n: &SyntaxNode, b: &mut B, label: &str) -> Option<Value> {
        let out = self.ev.eval(n);
        b.n.side_effect |= out.side_effect;
        match out.undetermined {
            Some(r) => {
                b.n.undetermined.push(format!("{label}: {r}"));
                None
            }
            None => Some(out.value),
        }
    }

    fn cond(&mut self, n: &SyntaxNode) -> Cond {
        let out = self.ev.eval(n);
        if out.side_effect {
            Cond::SideEffect
        } else if let Some(r) = out.undetermined {
            Cond::Unknown(r)
        } else if out.value.truthy() {
            Cond::Yes
        } else {
            Cond::No
        }
    }

    fn eval_title(&mut self, n: &SyntaxNode, b: &mut B) {
        let out = self.ev.eval(n);
        b.n.side_effect |= out.side_effect;
        let text = match out.undetermined {
            Some(r) => {
                b.n.undetermined.push(format!("title: {r}"));
                literal_text(n).unwrap_or_else(|| raw(n))
            }
            // A title that only had a side effect shows its source, so the item is not dropped.
            None if out.side_effect && out.value.to_text().is_empty() => raw(n),
            None => out.value.to_text(),
        };
        // `title=''` means unset.
        if !text.is_empty() {
            set_title(&mut b.n, &text);
        }
    }

    /// Evaluates the properties shared by `modify` rules and new entries. `with_title` is false
    /// for new entries, whose title is evaluated first so the filters can see `this.title`.
    /// Returns the reason when `vis` hides the node.
    fn apply_props(
        &mut self,
        entry: &Entry,
        b: &mut B,
        with_title: bool,
        is_new: bool,
    ) -> Option<String> {
        if with_title && let Prop::Val(n) = prop_of(entry, "title") {
            self.eval_title(&n, b);
        }
        match prop_of(entry, "image") {
            // A bare `image` and `image=cmd` both take the icon from the command.
            Prop::Bare => {
                b.n.image_from_cmd = true;
                b.n.image = self.command_icon(entry).map(Value::Str);
            }
            Prop::Val(n) if raw(&n).eq_ignore_ascii_case("cmd") => {
                b.n.image_from_cmd = true;
                b.n.image = self.command_icon(entry).map(Value::Str);
            }
            Prop::Val(n) => {
                if let Some(v) = self.value_of(&n, b, "image") {
                    b.n.image_from_cmd = false;
                    b.n.image = match v {
                        Value::Null => None,
                        Value::Str(ref s) if s.trim().eq_ignore_ascii_case("none") => None,
                        other => Some(other),
                    };
                }
            }
            Prop::Absent => {}
        }
        if let Prop::Val(n) = prop_of(entry, "tip")
            && let Some(v) = self.value_of(&n, b, "tip")
        {
            let text = match &v {
                Value::Array(items) => items.first().map(Value::to_text).unwrap_or_default(),
                other => other.to_text(),
            };
            b.n.tip = (!text.is_empty()).then_some(text);
        }
        if let Prop::Val(n) = prop_of(entry, "keys")
            && let Some(v) = self.value_of(&n, b, "keys")
        {
            let text = v.to_text();
            if !text.is_empty() {
                b.n.keys = Some(text);
            }
        }
        match prop_of(entry, "checked") {
            Prop::Bare => {
                b.n.checked = 1;
                b.n.evaluated.push(("checked".into(), "✓".into()));
            }
            Prop::Val(n) => {
                let seen = b.n.undetermined.len();
                if let Some(v) = self.value_of(&n, b, "checked") {
                    b.n.checked = v
                        .as_number()
                        .map_or(u8::from(v.truthy()), |n| n.clamp(0.0, 2.0) as u8);
                    let text = if b.n.checked == 0 { "✗" } else { "✓" };
                    b.n.evaluated.push(("checked".into(), text.into()));
                } else if let Some(r) = b.n.undetermined.get(seen) {
                    let r = r.strip_prefix("checked: ").unwrap_or(r);
                    let text = format!("can't evaluate: {r}");
                    b.n.evaluated.push(("checked".into(), text));
                }
            }
            Prop::Absent => {}
        }
        if is_new {
            for (name, slot) in [("default", 0), ("col", 1), ("expanded", 2)] {
                let flag = match prop_of(entry, name) {
                    Prop::Bare => Some(true),
                    Prop::Val(n) => self.value_of(&n, b, name).map(|v| v.truthy()),
                    Prop::Absent => None,
                };
                if let Some(f) = flag {
                    match slot {
                        0 => b.n.default = f,
                        1 => b.n.col = f,
                        _ => b.n.expanded = f,
                    }
                }
            }
        }
        let hide = self.apply_vis(entry, b);
        self.record_place(entry, b);
        hide
    }

    /// The file a bare `image` takes its icon from: the program of the entry's command. The
    /// typed commands and a bare `cmd` (its args run through cmd.exe) name their shell; a `cmd`
    /// value is evaluated (quietly: a command that cannot be decided, or that has a side effect,
    /// just gives no icon) and resolved by [`command_exe`]. Runs once per build, through the
    /// build's memoised system.
    fn command_icon(&mut self, entry: &Entry) -> Option<String> {
        let system = self.ctx.env.system;
        let root = || system.env("SystemRoot");
        let typed = |name| !matches!(prop_of(entry, name), Prop::Absent);
        let cmd = prop_of(entry, "cmd");
        if typed("cmd-line") || matches!(cmd, Prop::Bare) {
            return icon_file(&format!(r"{}\System32\cmd.exe", root()?), system);
        }
        if typed("cmd-ps") {
            let ps = format!(
                r"{}\System32\WindowsPowerShell\v1.0\powershell.exe",
                root()?
            );
            return icon_file(&ps, system);
        }
        if typed("cmd-pwsh") {
            return icon_file(&system.which("pwsh.exe")?, system);
        }
        if typed("cmd-shell") || typed("cmd-explorer") {
            return icon_file(&format!(r"{}\explorer.exe", root()?), system);
        }
        let Prop::Val(n) = cmd else {
            return None;
        };
        let out = self.ev.eval(&n);
        if out.undetermined.is_some() || out.side_effect {
            return None;
        }
        command_exe(&out.value.to_text(), system)
    }

    /// R13: a new entry's `find` filters on the selected paths (any one matching shows it).
    /// Returns the reason when it hides the entry; an undetermined `find` keeps it.
    fn apply_find(&mut self, entry: &Entry, b: &mut B) -> Option<String> {
        let Prop::Val(n) = prop_of(entry, "find") else {
            return None;
        };
        let seen = b.n.undetermined.len();
        let Some(value) = self.value_of(&n, b, "find") else {
            if let Some(r) = b.n.undetermined.get(seen) {
                let r = r.strip_prefix("find: ").unwrap_or(r);
                let text = format!("can't evaluate: {r}");
                b.n.evaluated.push(("find".into(), text));
            }
            return None;
        };
        let text = value.to_text();
        // An empty pattern (or one that only had a side effect) filters nothing.
        if text.trim().is_empty() {
            return None;
        }
        let pattern = FindPattern::parse(&text);
        let paths = &self.scenario.paths;
        if paths.is_empty() {
            b.n.evaluated
                .push(("find".into(), "✗ nothing is selected".into()));
            return Some(format!("find '{text}': nothing is selected"));
        }
        if paths.iter().any(|p| pattern.matches(p)) {
            b.n.evaluated.push(("find".into(), "✓".into()));
            None
        } else {
            b.n.evaluated.push(("find".into(), "✗".into()));
            Some(format!("find '{text}' doesn't match the selection"))
        }
    }

    fn apply_vis(&mut self, entry: &Entry, b: &mut B) -> Option<String> {
        let Prop::Val(n) = prop_of(entry, "vis") else {
            return None;
        };
        let out = self.ev.eval(&n);
        if out.side_effect {
            b.n.side_effect = true;
            b.n.evaluated
                .push(("vis".into(), "side effect skipped".into()));
            return None;
        }
        if let Some(r) = out.undetermined {
            b.n.evaluated
                .push(("vis".into(), format!("can't evaluate: {r}")));
            b.n.undetermined.push(format!("vis: {r}"));
            return None;
        }
        b.n.evaluated.push(("vis".into(), out.value.to_text()));
        match parse_vis(&out.value, &raw(&n)) {
            Vis::Hide(why) => Some(why),
            Vis::Disabled => {
                b.n.state = VisState::Disabled;
                None
            }
            Vis::Label => {
                b.n.state = VisState::Label;
                None
            }
            Vis::Normal => {
                b.n.state = VisState::Normal;
                None
            }
        }
    }

    fn record_place(&mut self, entry: &Entry, b: &mut B) {
        let menu = match prop_of(entry, "menu") {
            Prop::Val(n) => self
                .value_of(&n, b, "menu")
                .map(|v| v.to_text())
                .filter(|t| !t.trim().is_empty()),
            _ => None,
        };
        let pos = match prop_of(entry, "pos") {
            Prop::Val(n) => self.value_of(&n, b, "pos").and_then(|v| parse_pos(&v)),
            _ => None,
        };
        let sep = match prop_of(entry, "sep") {
            Prop::Bare => Some((true, true)),
            Prop::Val(n) => self.value_of(&n, b, "sep").and_then(|v| parse_sep(&v)),
            Prop::Absent => None,
        };
        if menu.is_some() || pos.is_some() || sep.is_some() {
            let seq = self.seq();
            b.places.push(Place {
                seq,
                menu,
                pos,
                sep,
            });
        }
    }

    // ---- step 1: globals ----

    fn globals(&mut self, flat: &Flat) -> (ImageDecls, Vec<GlobalDecl>) {
        let mut images = BTreeMap::new();
        let mut vars = Vec::new();
        self.clear_this();
        for (file, entry, depth) in flat {
            match entry {
                Entry::VarDecl(v) if *depth == 0 => {
                    let value = var_value(&mut self.ev, v);
                    vars.push((v.name(), v.value()));
                    self.ev.set_var(&v.name(), value);
                }
                Entry::ImageDecl(i) => {
                    if let Some(value) = i.value() {
                        for name in i.names() {
                            images.insert(name, (file.clone(), value.clone()));
                        }
                    }
                }
                _ => {}
            }
        }
        (images, vars)
    }

    // ---- step 2: system items ----

    fn system_nodes(&mut self, items: &[SysItem]) -> Vec<B> {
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
                let mut b = self.node(n);
                b.kids = self.system_nodes(&i.sub);
                b
            })
            .collect()
    }

    // ---- step 3: settings.modify.remove.* ----

    /// Applies `settings.modify.remove.*` to the Windows items. Returns where
    /// `remove.duplicate` is switched on, so it can run again over the finished menu.
    fn settings_cleanup(&mut self, roots: &mut Vec<B>) -> Option<SourceRef> {
        let mut flags: BTreeMap<String, (bool, SourceRef)> = BTreeMap::new();
        for pa in nss_model::flatten_project(self.project, "settings") {
            let path = &pa.assign.path;
            if let [m, r, key] = path.as_slice()
                && m == "modify"
                && r == "remove"
                && matches!(key.as_str(), "duplicate" | "disabled" | "separator")
            {
                let on = self.ev.eval(&pa.assign.value).value.truthy();
                let source = SourceRef {
                    file: pa.file.clone(),
                    range: pa.assign.range,
                };
                flags.insert(key.clone(), (on, source));
            }
        }
        for key in ["duplicate", "disabled"] {
            if let Some((true, source)) = flags.get(key) {
                self.drop_where(roots, source, key);
            }
        }
        if flags.get("separator").is_some_and(|(on, _)| *on) {
            collapse_separators(roots);
        }
        flags
            .remove("duplicate")
            .and_then(|(on, source)| on.then_some(source))
    }

    fn drop_where(&mut self, list: &mut Vec<B>, source: &SourceRef, key: &str) {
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
                self.hide(source.clone(), reason, &b.n);
            } else {
                self.drop_where(&mut b.kids, source, key);
                kept.push(b);
            }
        }
        *list = kept;
    }

    // ---- step 4: modify / remove ----

    /// `inherit` is `Some` inside a menu body: the menu's literal `type` and `mode`.
    fn rules_pass(&mut self, decls: &[Decl], roots: &mut Vec<B>, inherit: Option<&Inherit>) {
        let mut saved = Saved::new();
        for d in decls {
            match &d.entry {
                Entry::VarDecl(_) if inherit.is_some() => {
                    self.clear_this();
                    self.declare_var(&d.entry, &mut saved);
                }
                Entry::Modify(_) | Entry::Remove(_) => self.apply_rule(d, roots, inherit),
                Entry::Menu(_) => self.menu_rules(d, roots, inherit),
                _ => {}
            }
        }
        self.restore(saved);
    }

    /// Runs the rules inside a menu body, unless the menu itself is filtered out (R9).
    fn menu_rules(&mut self, d: &Decl, roots: &mut Vec<B>, outer: Option<&Inherit>) {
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
        let type_ok = match (&own_type, outer) {
            (Some(t), _) => TypeFilter::parse(t).matches(&self.scenario.target),
            (None, Some(_)) => true,
            (None, None) => TypeFilter::default().matches(&self.scenario.target),
        };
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
            let count = if outer.is_none() { roots.len() } else { 0 };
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
            let which = if !type_ok {
                "type"
            } else if !mode_ok {
                "mode"
            } else {
                "where"
            };
            self.skip_rules(&d.kids, &format!("its menu is filtered out by {which}"));
            return;
        }
        self.rules_pass(&d.kids, roots, Some(&inherit));
    }

    fn text_prop(&mut self, entry: &Entry, name: &str) -> Result<Option<String>, ()> {
        match prop_of(entry, name) {
            Prop::Val(n) => {
                let out = self.ev.eval(&n);
                if out.undetermined.is_some() {
                    Err(())
                } else {
                    Ok(Some(out.value.to_text()))
                }
            }
            _ => Ok(None),
        }
    }

    fn apply_rule(&mut self, d: &Decl, roots: &mut Vec<B>, inherit: Option<&Inherit>) {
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
                    return;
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
            return;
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
            let why = format!("type doesn't match {}", target_label(self.scenario.target));
            self.rules[log].log.skipped = Some(why);
            return;
        }
        if !mode_matches(mode.as_deref(), self.scenario) {
            let why = format!(
                "mode '{}' doesn't match selection ({})",
                mode.as_deref().unwrap_or_default(),
                self.scenario.sel_mode()
            );
            self.rules[log].log.skipped = Some(why);
            return;
        }
        self.rules[log].has_find = find.is_some();
        self.rules[log].has_where = where_node.is_some();
        let rule = Rule {
            log,
            entry,
            is_remove: matches!(entry, Entry::Remove(_)),
            find: find.map(|f| FindPattern::parse(&f)),
            in_pattern: in_pattern.unwrap_or_default(),
            where_node,
            source,
            label,
        };
        self.rule_walk(&rule, roots, None, 0);
    }

    fn rule_walk(
        &mut self,
        rule: &Rule,
        list: &mut Vec<B>,
        parent_title: Option<&str>,
        level: u32,
    ) {
        let mut i = 0;
        while i < list.len() {
            let info = Info {
                pos: i,
                count: list.len(),
                level,
                parent_title: parent_title.map(str::to_string),
            };
            if let Some(reason) = self.rule_node(rule, &mut list[i], &info) {
                let b = list.remove(i);
                let source = b.n.source.clone().unwrap_or_else(|| rule.source.clone());
                self.hide(source, reason, &b.n);
                continue;
            }
            let title = list[i].n.title.clone();
            self.rule_walk(rule, &mut list[i].kids, Some(&title), level + 1);
            i += 1;
        }
    }

    /// Applies the rule to `b` when it matches. Returns the reason when `b` is to be hidden.
    fn rule_node(&mut self, rule: &Rule, b: &mut B, info: &Info) -> Option<String> {
        if b.n.kind == NodeKind::Separator {
            return None;
        }
        if let Some(f) = &rule.find {
            if !f.matches(&b.n.title) {
                return None;
            }
            self.rules[rule.log].find_hits += 1;
        }
        if !in_matches(&rule.in_pattern, info.parent_title.as_deref()) {
            return None;
        }
        self.set_this(&b.n, info);
        if let Some(w) = &rule.where_node {
            match self.cond(w) {
                Cond::Yes => self.rules[rule.log].where_counts[0] += 1,
                Cond::No => {
                    self.rules[rule.log].where_counts[1] += 1;
                    return None;
                }
                Cond::Unknown(r) => {
                    self.rules[rule.log].where_counts[2] += 1;
                    b.n.undetermined.push(format!("where: {r}"));
                    return None;
                }
                Cond::SideEffect => {
                    self.rules[rule.log].where_counts[2] += 1;
                    b.n.side_effect = true;
                    return None;
                }
            }
        }
        let title = b.n.title.replace('&', "");
        self.rules[rule.log].log.applied.push(title);
        if rule.is_remove {
            return Some(format!("removed by `remove` ({})", rule.label));
        }
        b.n.modified_by.push(rule.source.clone());
        let hide = self.apply_props(rule.entry, b, true, false);
        hide.map(|_| format!("hidden by modify ({})", rule.label))
    }

    // ---- step 5: new entries ----

    /// Adds the config's top-level entries to the Windows items in `roots`.
    ///
    /// They are evaluated as one block and then inserted together, so a top-level entry's
    /// `this.count` counts only the Windows items, not the config's earlier top-level entries
    /// (the user's taskbar.nss shows its settings menu `where=this.count == 0`, which their
    /// Windows 11 taskbar does next to Terminal and Go To). Inside a new menu, `this.count` is
    /// the entries already added to it.
    ///
    /// Where the block goes (default `pos=auto`): when the menu has Windows items, after the
    /// first group of them (the rows up to and including the first separator); otherwise at
    /// the end. Derived from the user's Windows 11 folder-background screenshot (2026-12-09:
    /// View, Sort by, Group by, Refresh, separator, then Shell's entries, then Paste ...);
    /// Shell's exact rule is unverified.
    fn add_top_level(&mut self, decls: &[Decl], roots: &mut Vec<B>) {
        self.top_count = roots.len();
        self.top_at = match roots.iter().position(|b| b.n.kind == NodeKind::Separator) {
            Some(sep) => sep + 1,
            None => roots.len(),
        };
        let mut block = Vec::new();
        self.add_decls(decls, &mut block, None, 0);
        let at = self.top_at;
        roots.splice(at..at, block);
    }

    fn add_decls(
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

    fn add_one(&mut self, d: &Decl, out: &mut Vec<B>, parent_title: Option<&str>, level: u32) {
        let entry = &d.entry;
        let kind = match entry {
            Entry::Menu(_) => NodeKind::Menu,
            Entry::Separator(_) => NodeKind::Separator,
            _ => NodeKind::Item,
        };
        let source = Self::source_of(&d.file, entry);
        let mut n = MenuNode::new(kind, "");
        n.source = Some(source.clone());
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

        let type_filter = match prop_of(entry, "type") {
            Prop::Val(n) => {
                let t = literal_text(&n);
                if t.is_none() {
                    let label = self.label(&d.file, source.range);
                    self.notes.push(format!(
                        "`type` at {label} is not a literal and was ignored"
                    ));
                }
                t.map(|t| (TypeFilter::parse(&t), t))
            }
            _ => None,
        };
        let type_ok = match &type_filter {
            Some((f, _)) => f.matches(&target),
            // Inside a menu, an entry without `type` follows its menu.
            None => level > 0 || TypeFilter::default().matches(&target),
        };
        if !type_ok {
            let shown = type_filter.map_or_else(|| "(default)".to_string(), |(_, t)| t);
            let reason = format!("type '{shown}' doesn't match {}", target_label(target));
            self.hide(source, reason, &b.n);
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
            let reason = format!(
                "mode '{text}' doesn't match selection ({})",
                self.scenario.sel_mode()
            );
            self.hide(source, reason, &b.n);
            return;
        }
        if let Some(reason) = self.apply_find(entry, &mut b) {
            self.hide(source, reason, &b.n);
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
                    let reason = format!("where: {} is false", raw(&w));
                    self.hide(source, reason, &b.n);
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
            self.hide(source, why, &b.n);
            return;
        }
        if let Entry::Menu(_) = entry {
            self.set_this(&b.n, &info);
            let title = b.n.title.clone();
            let mut kids = Vec::new();
            self.add_decls(&d.kids, &mut kids, Some(&title), level + 1);
            b.kids = kids;
        }
        out.push(b);
    }

    // ---- step 6: placement ----

    fn place_all(&mut self, roots: &mut Vec<B>) {
        let mut queue = Vec::new();
        collect_places(roots, &mut queue);
        queue.sort_by_key(|(_, p)| p.seq);
        for (uid, place) in queue {
            self.place_node(roots, uid, &place);
        }
    }

    fn place_node(&mut self, roots: &mut Vec<B>, uid: u32, place: &Place) {
        let Some(path) = path_to(roots, uid) else {
            return;
        };
        let Some((&index, parent_path)) = path.split_last() else {
            return;
        };
        let parent_path = parent_path.to_vec();
        let node = list_at(roots, &parent_path).remove(index);

        let dest = match &place.menu {
            None => parent_path.clone(),
            Some(name) => match find_menu(roots, &clean(name)) {
                Some(p) => p,
                None => {
                    let title = name.trim().to_string();
                    self.notes.push(format!(
                        "created submenu '{title}' for a missing `menu` destination"
                    ));
                    let created = self.node(MenuNode::new(NodeKind::Menu, title));
                    roots.push(created);
                    vec![roots.len() - 1]
                }
            },
        };
        let same_list = dest == parent_path;
        let list = list_at(roots, &dest);
        let current = if same_list {
            index.min(list.len())
        } else {
            list.len()
        };
        let at = match &place.pos {
            None | Some(Pos::Auto) => current,
            Some(Pos::Top) => 0,
            Some(Pos::Bottom) => list.len(),
            Some(Pos::Middle) => list.len() / 2,
            Some(Pos::Index(n)) => (*n).clamp(0, list.len() as i64) as usize,
            Some(Pos::After(n, title)) => {
                let want = clean(title);
                match list
                    .iter()
                    .position(|b| b.n.kind != NodeKind::Separator && clean(&b.n.title) == want)
                {
                    Some(i) => (i as i64 + n).clamp(0, list.len() as i64) as usize,
                    None => current,
                }
            }
        };
        list.insert(at, node);
        if let Some((before, after)) = place.sep {
            let is_sep = |list: &Vec<B>, i: usize| {
                list.get(i).is_some_and(|b| b.n.kind == NodeKind::Separator)
            };
            if after && at + 1 < list.len() && !is_sep(list, at + 1) {
                let sep = self.node(MenuNode::new(NodeKind::Separator, ""));
                list.insert(at + 1, sep);
            }
            if before && at > 0 && !is_sep(list, at - 1) {
                let sep = self.node(MenuNode::new(NodeKind::Separator, ""));
                list.insert(at, sep);
            }
        }
    }

    // ---- step 7: final tree ----

    fn finish(&mut self, list: Vec<B>) -> Vec<MenuNode> {
        let mut out = Vec::new();
        for mut b in list {
            let blank = b.n.kind != NodeKind::Separator
                && b.n.title.is_empty()
                && b.n.image.is_none()
                && !b.n.image_from_cmd;
            if blank {
                let source =
                    b.n.source
                        .clone()
                        .or_else(|| b.n.modified_by.first().cloned())
                        .unwrap_or_else(|| SourceRef {
                            file: PathBuf::new(),
                            range: TextRange::default(),
                        });
                self.hide(source, "no title or image".to_string(), &b.n);
                continue;
            }
            b.n.children = self.finish(std::mem::take(&mut b.kids));
            // A user submenu with nothing visible left in it is not shown (R10).
            if b.n.kind == NodeKind::Menu
                && b.n.children.is_empty()
                && let Some(source) = b.n.source.clone()
            {
                self.hide(source, "empty menu".to_string(), &b.n);
                continue;
            }
            out.push(b.n);
        }
        collapse_nodes(&mut out);
        out
    }
}

/// Replaces `image=inherit` (or `parent`) with the image of the menu the node is in. A menu
/// without an image passes its own parent's on only when it is `expanded` (spliced inline);
/// otherwise there is nothing to inherit and the node has no icon.
fn inherit_images(list: &mut [B], parent: Option<&Value>) {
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

/// Collapses consecutive separators and trims leading and trailing ones from one level.
fn collapse_nodes(list: &mut Vec<MenuNode>) {
    let mut kept: Vec<MenuNode> = Vec::new();
    for n in std::mem::take(list) {
        let doubled = kept.last().is_none_or(|p| p.kind == NodeKind::Separator);
        if n.kind == NodeKind::Separator && doubled {
            continue;
        }
        kept.push(n);
    }
    while kept.last().is_some_and(|n| n.kind == NodeKind::Separator) {
        kept.pop();
    }
    *list = kept;
}

// ---- tree helpers ---------------------------------------------------------------------------

fn collapse_separators(list: &mut Vec<B>) {
    let mut kept: Vec<B> = Vec::new();
    for mut b in std::mem::take(list) {
        collapse_separators(&mut b.kids);
        let sep = b.n.kind == NodeKind::Separator;
        let after_sep_or_start = kept.last().is_none_or(|p| p.n.kind == NodeKind::Separator);
        if sep && after_sep_or_start {
            continue;
        }
        kept.push(b);
    }
    while kept.last().is_some_and(|b| b.n.kind == NodeKind::Separator) {
        kept.pop();
    }
    *list = kept;
}

fn collect_places(list: &[B], out: &mut Vec<(u32, Place)>) {
    for b in list {
        out.extend(b.places.iter().map(|p| (b.uid, p.clone())));
        collect_places(&b.kids, out);
    }
}

/// Indices from the root down to the node with `uid`.
fn path_to(list: &[B], uid: u32) -> Option<Vec<usize>> {
    for (i, b) in list.iter().enumerate() {
        if b.uid == uid {
            return Some(vec![i]);
        }
        if let Some(mut rest) = path_to(&b.kids, uid) {
            rest.insert(0, i);
            return Some(rest);
        }
    }
    None
}

/// The list reached by following `path` through `kids`; an empty path is the root list.
fn list_at<'t>(root: &'t mut Vec<B>, path: &[usize]) -> &'t mut Vec<B> {
    let mut cur = root;
    for &i in path {
        cur = &mut cur[i].kids;
    }
    cur
}

fn node_at<'t>(root: &'t [B], path: &[usize]) -> Option<&'t B> {
    let (first, rest) = path.split_first()?;
    let mut cur = root.get(*first)?;
    for &i in rest {
        cur = cur.kids.get(i)?;
    }
    Some(cur)
}

/// The path of the first submenu titled `name` (already cleaned), breadth first.
fn find_menu(root: &[B], name: &str) -> Option<Vec<usize>> {
    let mut queue: VecDeque<Vec<usize>> = (0..root.len()).map(|i| vec![i]).collect();
    while let Some(path) = queue.pop_front() {
        let b = node_at(root, &path)?;
        if b.n.kind == NodeKind::Menu && clean(&b.n.title) == name {
            return Some(path);
        }
        for i in 0..b.kids.len() {
            let mut p = path.clone();
            p.push(i);
            queue.push_back(p);
        }
    }
    None
}

// ---- entry point ----------------------------------------------------------------------------

/// The time one [`build_menu`] may spend evaluating. Past it every remaining expression is
/// undetermined ("preview time budget"), so its entries are shown dashed, never hidden.
pub const BUILD_BUDGET: Duration = Duration::from_millis(250);

/// Builds the simulated menu for `env.scenario` from `project`'s in-memory text, within
/// [`BUILD_BUDGET`].
pub fn build_menu(project: &Project, env: &PreviewEnv) -> MenuTree {
    build_menu_with_budget(project, env, Some(BUILD_BUDGET))
}

/// [`build_menu`] with an explicit overall time budget. `None` is no overall deadline (the
/// per-expression caps still apply), so the result does not depend on the machine's speed.
pub fn build_menu_with_budget(
    project: &Project,
    env: &PreviewEnv,
    budget: Option<Duration>,
) -> MenuTree {
    let mut flat: Flat = Vec::new();
    walk_entries(project, &mut |file, entry, depth| {
        flat.push((file.to_path_buf(), entry.clone(), depth));
    });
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
        next_seq: 0,
        top_at: 0,
        top_count: 0,
    };
    b.ev.set_overall_deadline(budget.map(|d| Instant::now() + d));

    let (image_decls, global_decls) = b.globals(&flat);
    let decls = nest(&mut flat.into_iter().peekable(), 0);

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
    let mut roots = b.system_nodes(&items);
    let remove_duplicate = b.settings_cleanup(&mut roots);
    b.rules_pass(&decls, &mut roots, None);

    b.add_top_level(&decls, &mut roots);

    b.place_all(&mut roots);
    // settings.modify.remove.duplicate also covers what the config added.
    if let Some(source) = remove_duplicate {
        b.drop_where(&mut roots, &source, "duplicate");
    }
    // Before `finish`, so an entry whose inherited image is empty is dropped as blank.
    inherit_images(&mut roots, None);
    let root = b.finish(roots);

    MenuTree {
        root,
        hidden: b.hidden,
        rules: b.rules.into_iter().map(RuleState::finish).collect(),
        notes: b.notes,
        image_decls,
        global_decls,
        loc,
        ..MenuTree::default()
    }
}

/// Evaluates the top-level variables in file order under `env`.
pub(crate) fn eval_global_vars(
    decls: &[GlobalDecl],
    loc: &HashMap<String, String>,
    env: &PreviewEnv,
) -> Vec<(String, Value)> {
    let ctx = PreviewCtx {
        env,
        loc,
        this: RefCell::new(None),
    };
    let mut ev = Evaluator::new(&ctx);
    let mut out = Vec::with_capacity(decls.len());
    for (name, expr) in decls {
        let value = decl_value(&mut ev, expr.as_ref());
        ev.set_var(name, value.clone());
        out.push((name.to_lowercase(), value));
    }
    out
}

/// Evaluates one `@name` declaration with the evaluated global variables. `None` when it cannot
/// be decided (undetermined, over a cap) or gives no value.
pub(crate) fn eval_image_decl(
    node: &SyntaxNode,
    vars: &[(String, Value)],
    loc: &HashMap<String, String>,
    env: &PreviewEnv,
) -> Option<Value> {
    let ctx = PreviewCtx {
        env,
        loc,
        this: RefCell::new(None),
    };
    let mut ev = Evaluator::new(&ctx);
    for (name, value) in vars {
        ev.set_var(name, value.clone());
    }
    let out = ev.eval(node);
    (out.undetermined.is_none() && out.value != Value::Null).then_some(out.value)
}

/// The value a `$name = expr` declaration gives (`$name =` is null).
fn var_value(ev: &mut Evaluator, v: &VarDecl) -> Value {
    decl_value(ev, v.value().as_ref())
}

/// The value of a declaration's expression (`$name =` has none and is null).
fn decl_value(ev: &mut Evaluator, expr: Option<&SyntaxNode>) -> Value {
    expr.map_or(Value::Null, |n| ev.eval(n).value)
}

/// The `$vars` the pipeline has declared when it reaches the entry that holds `expr`: for each
/// enclosing menu, outermost first, the declarations written before the entry. Top-level
/// variables are the globals and are not included.
fn scoped_vars(expr: &SyntaxNode) -> Vec<VarDecl> {
    let mut groups: Vec<Vec<VarDecl>> = Vec::new();
    for a in expr.ancestors() {
        if Entry::cast(a.clone()).is_none() {
            continue;
        }
        let Some(parent) = a.parent() else { continue };
        if !parent.ancestors().any(|p| p.kind() == SyntaxKind::MENU) {
            continue;
        }
        groups.push(
            parent
                .children()
                .take_while(|c| *c != a)
                .filter_map(|c| match Entry::cast(c) {
                    Some(Entry::VarDecl(v)) => Some(v),
                    _ => None,
                })
                .collect(),
        );
    }
    groups.into_iter().rev().flatten().collect()
}

/// Evaluates `expr` as the pipeline would for its entry: `globals` and the menu-scoped variables
/// declared before the entry, with `this` as given. Under the per-expression caps only.
pub(crate) fn eval_field(
    expr: &SyntaxNode,
    globals: &[(String, Value)],
    loc: &HashMap<String, String>,
    env: &PreviewEnv,
    this: Option<ThisItem>,
) -> nss_eval::Outcome {
    let ctx = PreviewCtx {
        env,
        loc,
        this: RefCell::new(this),
    };
    let mut ev = Evaluator::new(&ctx);
    for (name, value) in globals {
        ev.set_var(name, value.clone());
    }
    for v in scoped_vars(expr) {
        let value = var_value(&mut ev, &v);
        ev.set_var(&v.name(), value);
    }
    ev.eval(expr)
}
