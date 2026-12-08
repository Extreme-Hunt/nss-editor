//! `build_menu`: the Windows items for a scenario, changed by the user's `modify`/`remove` rules,
//! plus the user's own `item`/`menu`/`separator` entries, placed and evaluated.
//!
//! Nothing here executes anything: expressions go through the `nss-eval` evaluator, whose side
//! effects are skipped. A condition or property that cannot be decided never hides an entry; it
//! adds a reason to the node so the preview can draw it dashed.

use crate::matchers::{FindPattern, TypeFilter, in_matches, mode_matches};
use crate::system_items::{SysItem, system_items};
use crate::tree::{Hidden, MenuNode, MenuTree, NodeKind, SourceRef, VisState};
use nss_eval::{
    Context, EvalError, Evaluator, Rgba, Scenario, ScenarioCtx, System, Target, ThisItem, Value,
};
use nss_model::project::Project;
use nss_model::{AstNode, Entry, LiteralValue, PropValue, Root, literal_value, walk_entries};
use nss_syntax::{SyntaxKind, SyntaxNode};
use rowan::TextRange;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};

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
struct Info {
    pos: usize,
    count: usize,
    level: u32,
    parent_title: Option<String>,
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
    notes: Vec<String>,
    next_uid: u32,
    next_seq: u32,
    /// `settings.modify.remove.separator`: collapse again on the final tree.
    collapse_final: bool,
}

/// One `modify` or `remove` rule, with its filters read.
struct Rule<'e> {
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
        *self.ctx.this.borrow_mut() = Some(ThisItem {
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
        });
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
        let value = v.value().map_or(Value::Null, |n| self.ev.eval(&n).value);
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
                raw(n)
            }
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
            Prop::Bare => {
                b.n.image_from_cmd = true;
                b.n.image = None;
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
            Prop::Bare => b.n.checked = 1,
            Prop::Val(n) => {
                if let Some(v) = self.value_of(&n, b, "checked") {
                    b.n.checked = v
                        .as_number()
                        .map_or(u8::from(v.truthy()), |n| n.clamp(0.0, 2.0) as u8);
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

    fn apply_vis(&mut self, entry: &Entry, b: &mut B) -> Option<String> {
        let Prop::Val(n) = prop_of(entry, "vis") else {
            return None;
        };
        let out = self.ev.eval(&n);
        if out.side_effect {
            b.n.side_effect = true;
            return None;
        }
        if let Some(r) = out.undetermined {
            b.n.undetermined.push(format!("vis: {r}"));
            return None;
        }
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

    fn globals(&mut self, flat: &Flat) -> BTreeMap<String, (PathBuf, SyntaxNode)> {
        let mut images = BTreeMap::new();
        self.clear_this();
        for (file, entry, depth) in flat {
            match entry {
                Entry::VarDecl(v) if *depth == 0 => {
                    let value = v.value().map_or(Value::Null, |n| self.ev.eval(&n).value);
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
        images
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

    fn settings_cleanup(&mut self, roots: &mut Vec<B>) {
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
            self.collapse_final = true;
            collapse_separators(roots);
        }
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

    fn rules_pass(&mut self, decls: &[Decl], roots: &mut Vec<B>, nested: bool) {
        let mut saved = Saved::new();
        for d in decls {
            match &d.entry {
                Entry::VarDecl(_) if nested => {
                    self.clear_this();
                    self.declare_var(&d.entry, &mut saved);
                }
                Entry::Modify(_) | Entry::Remove(_) => self.apply_rule(d, roots),
                Entry::Menu(_) => self.rules_pass(&d.kids, roots, true),
                _ => {}
            }
        }
        self.restore(saved);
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

    fn apply_rule(&mut self, d: &Decl, roots: &mut Vec<B>) {
        let entry = &d.entry;
        self.clear_this();
        let (Ok(find), Ok(mode), Ok(in_pattern)) = (
            self.text_prop(entry, "find"),
            self.text_prop(entry, "mode"),
            self.text_prop(entry, "in"),
        ) else {
            return;
        };
        let where_node = match prop_of(entry, "where") {
            Prop::Val(n) => Some(n),
            _ => None,
        };
        // A rule needs a `find` or a `where`; otherwise it would change every item.
        if find.is_none() && where_node.is_none() {
            return;
        }
        let type_filter = match prop_of(entry, "type") {
            Prop::Val(n) => {
                literal_text(&n).map_or_else(TypeFilter::default, |t| TypeFilter::parse(&t))
            }
            _ => TypeFilter::default(),
        };
        if !type_filter.matches(&self.scenario.target)
            || !mode_matches(mode.as_deref(), self.scenario)
        {
            return;
        }
        let source = Self::source_of(&d.file, entry);
        let label = self.label(&d.file, source.range);
        let rule = Rule {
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
        if rule.find.as_ref().is_some_and(|f| !f.matches(&b.n.title)) {
            return None;
        }
        if !in_matches(&rule.in_pattern, info.parent_title.as_deref()) {
            return None;
        }
        self.set_this(&b.n, info);
        if let Some(w) = &rule.where_node {
            match self.cond(w) {
                Cond::Yes => {}
                Cond::No => return None,
                Cond::Unknown(r) => {
                    b.n.undetermined.push(format!("where: {r}"));
                    return None;
                }
                Cond::SideEffect => {
                    b.n.side_effect = true;
                    return None;
                }
            }
        }
        if rule.is_remove {
            return Some(format!("removed by `remove` ({})", rule.label));
        }
        b.n.modified_by.push(rule.source.clone());
        let hide = self.apply_props(rule.entry, b, true, false);
        hide.map(|_| format!("hidden by modify ({})", rule.label))
    }

    // ---- step 5: new entries ----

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
        let info = Info {
            pos: out.len(),
            // R8: Shell-added entries placed inside `this`; its body is added after the filters run.
            count: 0,
            level,
            parent_title: parent_title.map(str::to_string),
        };
        let target = self.scenario.target;

        let type_filter = match prop_of(entry, "type") {
            Prop::Val(n) => literal_text(&n).map(|t| (TypeFilter::parse(&t), t)),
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

        if let Some(n) = &written_title {
            b.n.title.clear();
            self.eval_title(n, &mut b);
        }
        self.set_this(&b.n, &info);
        if let Prop::Val(w) = prop_of(entry, "where") {
            match self.cond(&w) {
                Cond::Yes => {}
                Cond::No => {
                    let reason = format!("where: {} is false", raw(&w));
                    self.hide(source, reason, &b.n);
                    return;
                }
                Cond::Unknown(r) => b.n.undetermined.push(format!("where: {r}")),
                Cond::SideEffect => b.n.side_effect = true,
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
            out.push(b.n);
        }
        out
    }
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

/// Builds the simulated menu for `env.scenario` from `project`'s in-memory text.
pub fn build_menu(project: &Project, env: &PreviewEnv) -> MenuTree {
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
        notes: Vec::new(),
        next_uid: 0,
        next_seq: 0,
        collapse_final: false,
    };

    let image_decls = b.globals(&flat);
    let decls = nest(&mut flat.into_iter().peekable(), 0);

    let items = system_items(&env.scenario.target);
    if items.is_empty() {
        b.notes.push(format!(
            "no Windows items are known for target {}",
            target_label(env.scenario.target)
        ));
    }
    let mut roots = b.system_nodes(&items);
    b.settings_cleanup(&mut roots);
    b.rules_pass(&decls, &mut roots, false);

    b.add_decls(&decls, &mut roots, None, 0);

    b.place_all(&mut roots);
    if b.collapse_final {
        collapse_separators(&mut roots);
    }
    let root = b.finish(roots);

    MenuTree {
        root,
        hidden: b.hidden,
        notes: b.notes,
        image_decls,
    }
}
