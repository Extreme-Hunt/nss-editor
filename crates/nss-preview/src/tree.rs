//! The simulated menu: what [`crate::build_menu`] returns.

use crate::columns::{Listing, RowKey};
use crate::pipeline::{
    GlobalDecl, Info, PreviewEnv, eval_field, eval_global_vars, eval_image_decl, this_item,
};
use crate::places::inside_hidden;
use nss_eval::{Rgba, ThisItem, Value};
use nss_syntax::SyntaxNode;
use rowan::TextRange;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// A place in the user's files.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SourceRef {
    pub file: PathBuf,
    pub range: TextRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeKind {
    Item,
    Menu,
    Separator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisState {
    Normal,
    Disabled,
    Label,
}

/// Where Windows put one of its own items, before any rule: what a rule's `find` and `in` see.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SysOrigin {
    pub title: String,
    /// The titles of the submenus holding it, outermost first.
    pub menus: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MenuNode {
    pub kind: NodeKind,
    /// After evaluation; `&` is kept for rendering.
    pub title: String,
    pub keys: Option<String>,
    /// The raw evaluated image value; icon mapping happens at render time. `inherit`/`parent`
    /// is already replaced by the enclosing menu's image, and a bare `image` holds the path of
    /// the command's program (`None` when it names none).
    pub image: Option<Value>,
    /// A bare `image`: take the icon from the command.
    pub image_from_cmd: bool,
    /// 0 none, 1 check, 2 radio.
    pub checked: u8,
    pub state: VisState,
    pub default: bool,
    pub tip: Option<String>,
    /// Starts a new column.
    pub col: bool,
    /// Menus with this set are spliced inline at layout time.
    pub expanded: bool,
    /// The item or menu entry in the user's files; `None` for a system item.
    pub source: Option<SourceRef>,
    /// The `modify` rules that changed this node, in the order they ran.
    pub modified_by: Vec<SourceRef>,
    pub sys_id: Option<String>,
    /// Set for a Windows item.
    pub origin: Option<SysOrigin>,
    /// Which one it is of those with this `source` (a file that is imported twice gives its entries
    /// twice) or with this `origin` and id (Windows' separators have no title).
    pub nth: usize,
    /// A separator drawn for a neighbour's `sep=`; it goes where that entry goes.
    pub generated: bool,
    /// The entries it was drawn for: two when one line does for both.
    pub(crate) drawn_for: Vec<RowKey>,
    /// Why an expression could not be decided. Non-empty means the preview draws a dashed outline.
    pub undetermined: Vec<String>,
    /// A property called a function with side effects, which the preview skipped.
    pub side_effect: bool,
    /// The filters evaluated for this node (`where`, `vis`, `checked`) and what they gave: `✓`,
    /// `✗`, a value, or `can't evaluate: <reason>`.
    pub evaluated: Vec<(String, String)>,
    pub children: Vec<MenuNode>,
}

impl MenuNode {
    pub fn new(kind: NodeKind, title: impl Into<String>) -> MenuNode {
        MenuNode {
            kind,
            title: title.into(),
            keys: None,
            image: None,
            image_from_cmd: false,
            checked: 0,
            state: VisState::Normal,
            default: false,
            tip: None,
            col: false,
            expanded: false,
            source: None,
            modified_by: Vec::new(),
            sys_id: None,
            origin: None,
            nth: 0,
            generated: false,
            drawn_for: Vec::new(),
            undetermined: Vec::new(),
            side_effect: false,
            evaluated: Vec::new(),
            children: Vec::new(),
        }
    }
}

/// An entry or system item that did not make it into the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hidden {
    /// The entry that was left out. For a system item it is the rule or setting that removed it.
    pub source: SourceRef,
    pub reason: String,
    pub title: String,
    pub sys_id: Option<String>,
    /// A Windows item: `source` is then what removed it, not the item itself.
    pub system: bool,
    /// The Windows item that was left out.
    pub origin: Option<SysOrigin>,
    /// As on [`MenuNode::nth`].
    pub nth: usize,
    /// As on [`MenuNode::modified_by`], with the rule that hid it.
    pub modified_by: Vec<SourceRef>,
    /// The filters evaluated before the entry was left out, as on [`MenuNode::evaluated`].
    pub evaluated: Vec<(String, String)>,
}

/// What one `modify` or `remove` rule did in the current scenario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleLog {
    pub source: SourceRef,
    /// Why the rule was not run (its type, mode or menu is filtered out, or a filter could not
    /// be evaluated).
    pub skipped: Option<String>,
    /// The titles of the entries it changed or removed.
    pub applied: Vec<String>,
    /// The rule's own filters (`find`, `where`) and how they came out.
    pub evaluated: Vec<(String, String)>,
    /// Why it changed nothing, if so.
    pub idle: Option<Idle>,
}

/// Why a rule changed nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Idle {
    /// `Only applies on folders`
    pub short: String,
    /// What there is to say beyond that.
    pub why: Option<String>,
}

/// Why an entry is shown or hidden in the current scenario. See [`explain`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Explain {
    /// For a rule: it was run (`reasons` then lists what it did or why it did not).
    pub shown: bool,
    /// The entry is a `modify` or `remove` rule.
    pub rule: bool,
    /// Why it is hidden, or why its expressions are undetermined while it is shown.
    pub reasons: Vec<String>,
    pub evaluated: Vec<(String, String)>,
    pub side_effect: bool,
}

pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    a == b || nss_model::project::key_of(a) == nss_model::project::key_of(b)
}

pub(crate) fn is_entry(s: &SourceRef, source: &SourceRef) -> bool {
    s.range.start() == source.range.start() && same_file(&s.file, &source.file)
}

/// What the tree says about the entry at `source` (same file, same range start): shown (with
/// what its filters evaluated to) or hidden (with the reason). `None` when the tree has no trace
/// of it: settings, themes, variables and imports are not modelled. A rule reports what it did
/// (or why it did not apply); an entry inside a hidden menu reports the menu. System items hidden
/// by a rule are counted under the rule.
pub fn explain(tree: &MenuTree, source: &SourceRef) -> Option<Explain> {
    fn walk<'t>(nodes: &'t [MenuNode], source: &SourceRef) -> Option<&'t MenuNode> {
        nodes.iter().find_map(|n| {
            if n.source.as_ref().is_some_and(|s| is_entry(s, source)) {
                Some(n)
            } else {
                walk(&n.children, source)
            }
        })
    }
    if let Some(n) = walk(&tree.root, source) {
        return Some(Explain {
            shown: true,
            rule: false,
            reasons: n.undetermined.clone(),
            evaluated: n.evaluated.clone(),
            side_effect: n.side_effect,
        });
    }
    if let Some(r) = tree.rules.iter().find(|r| is_entry(&r.source, source)) {
        let reason = match &r.skipped {
            Some(why) => format!("Does not apply in this scenario: {why}"),
            None => {
                const SHOWN: usize = 6;
                let n = r.applied.len();
                let mut titles = r.applied.iter().take(SHOWN).cloned().collect::<Vec<_>>();
                if n > SHOWN {
                    titles.push("…".into());
                }
                if n == 0 {
                    "Applied to 0 entries".to_string()
                } else {
                    let s = if n == 1 { "entry" } else { "entries" };
                    format!("Applied to {n} {s}: {}", titles.join(", "))
                }
            }
        };
        return Some(Explain {
            shown: r.skipped.is_none(),
            rule: true,
            reasons: vec![reason],
            evaluated: r.evaluated.clone(),
            side_effect: false,
        });
    }
    if let Some(h) = tree
        .hidden
        .iter()
        .find(|h| !h.system && is_entry(&h.source, source))
    {
        return Some(Explain {
            shown: false,
            rule: false,
            reasons: vec![h.reason.clone()],
            evaluated: h.evaluated.clone(),
            side_effect: false,
        });
    }
    // Left out together with the menu around it.
    let menu = tree.hidden.iter().find(|h| {
        !h.system
            && same_file(&h.source.file, &source.file)
            && h.source.range.contains_inclusive(source.range.start())
    })?;
    Some(Explain {
        shown: false,
        rule: false,
        reasons: vec![inside_hidden(&menu.title, &menu.reason)],
        evaluated: Vec::new(),
        side_effect: false,
    })
}

#[derive(Debug, Clone, Default)]
pub struct MenuTree {
    pub root: Vec<MenuNode>,
    pub hidden: Vec<Hidden>,
    /// What each `modify` and `remove` rule did, in file order.
    pub rules: Vec<RuleLog>,
    pub notes: Vec<String>,
    /// `@name = expr` declarations by normalised name, unevaluated. Evaluated lazily when an
    /// `icon.name` is rendered.
    pub image_decls: BTreeMap<String, (PathBuf, SyntaxNode)>,
    /// The top-level `$name = expr` declarations in file order, which image declarations can
    /// read (`@color3`). Kept unevaluated: they depend on the env (`theme.islight`).
    pub global_decls: Vec<GlobalDecl>,
    /// The `loc.key` texts the global variables may read.
    pub(crate) loc: HashMap<String, String>,
    pub(crate) memo: RefCell<ImageMemo>,
    pub(crate) listing: Listing,
}

/// The inputs of image declarations that can change between calls. The scenario and system are
/// not part of it: a tree is rebuilt whenever those change.
#[derive(Debug, Clone, PartialEq)]
struct EnvKey {
    theme_dark: bool,
    image_colors: [Rgba; 3],
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ImageMemo {
    key: Option<EnvKey>,
    vars: Option<Vec<(String, Value)>>,
    values: HashMap<String, Option<Value>>,
}

impl MenuTree {
    /// A tree holding only `root` (for tests and hand-built menus).
    pub fn with_root(root: Vec<MenuNode>) -> MenuTree {
        MenuTree {
            root,
            ..MenuTree::default()
        }
    }

    /// The memo, dropped first when `env`'s theme inputs differ from the ones it was filled for.
    fn memo_for(&self, env: &PreviewEnv) -> std::cell::RefMut<'_, ImageMemo> {
        let want = EnvKey {
            theme_dark: env.theme_dark,
            image_colors: env.image_colors,
        };
        let mut memo = self.memo.borrow_mut();
        if memo.key.as_ref() != Some(&want) {
            *memo = ImageMemo {
                key: Some(want),
                ..ImageMemo::default()
            };
        }
        memo
    }

    /// The evaluated top-level variables, from the memo the image declarations share.
    fn global_vars(&self, env: &PreviewEnv) -> Vec<(String, Value)> {
        self.memo_for(env)
            .vars
            .get_or_insert_with(|| eval_global_vars(&self.global_decls, &self.loc, env, None))
            .clone()
    }

    /// The value of the project's `@name` image declaration, evaluated on first use and memoised
    /// per `env` (`theme_dark` and `image_colors`; the memo is dropped when they change).
    /// `None` for an unknown name, or when the declaration is undetermined, hits an evaluation
    /// cap, or yields nothing.
    pub fn image_decl(&self, name: &str, env: &PreviewEnv) -> Option<Value> {
        let key = name.to_lowercase().replace(' ', "_");
        let (_, node) = self.image_decls.get(&key)?;
        let mut memo = self.memo_for(env);
        if let Some(hit) = memo.values.get(&key) {
            return hit.clone();
        }
        let vars = memo
            .vars
            .get_or_insert_with(|| eval_global_vars(&self.global_decls, &self.loc, env, None));
        let value = eval_image_decl(node, vars, &self.loc, env);
        memo.values.insert(key, value.clone());
        value
    }
}

impl PartialEq for MenuTree {
    fn eq(&self, other: &Self) -> bool {
        // Syntax nodes compare by identity, so two builds compare their declarations by text.
        let decls = |t: &MenuTree| {
            t.image_decls
                .iter()
                .map(|(k, (f, n))| (k.clone(), f.clone(), n.text_range(), n.text().to_string()))
                .collect::<Vec<_>>()
        };
        let globals = |t: &MenuTree| {
            t.global_decls
                .iter()
                .map(|(k, n)| {
                    (
                        k.clone(),
                        n.as_ref().map(|n| (n.text_range(), n.text().to_string())),
                    )
                })
                .collect::<Vec<_>>()
        };
        self.root == other.root
            && self.hidden == other.hidden
            && self.rules == other.rules
            && self.notes == other.notes
            && decls(self) == decls(other)
            && globals(self) == globals(other)
            && self.loc == other.loc
            && self.listing == other.listing
    }
}

/// What a property evaluates to in its entry's context, for the inspector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldValue {
    Yes,
    No,
    Text(String),
    CantEvaluate(String),
    /// The expression calls something with side effects, which the preview skips.
    SideEffect,
}

const TEXT_CAP: usize = 200;

fn capped(text: String) -> String {
    match text.char_indices().nth(TEXT_CAP) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text,
    }
}

/// Maps a string the pipeline wrote to `evaluated`.
fn recorded(evaluated: &[(String, String)], name: &str) -> Option<FieldValue> {
    let (_, text) = evaluated.iter().find(|(k, _)| k == name)?;
    Some(if text == "✓" {
        FieldValue::Yes
    } else if text.starts_with('✗') {
        FieldValue::No
    } else if text == "side effect skipped" {
        FieldValue::SideEffect
    } else if let Some(r) = text.strip_prefix("can't evaluate: ") {
        FieldValue::CantEvaluate(r.to_string())
    } else {
        FieldValue::Text(text.clone())
    })
}

/// The shown node at `source`, with where it sits (for `this`).
fn find_shown<'t>(
    nodes: &'t [MenuNode],
    source: &SourceRef,
    level: u32,
    parent: Option<&'t MenuNode>,
) -> Option<(&'t MenuNode, Info)> {
    for (i, n) in nodes.iter().enumerate() {
        if n.source.as_ref().is_some_and(|s| is_entry(s, source)) {
            let info = Info {
                pos: i,
                count: n.children.len(),
                level,
                parent_title: parent.map(|p| p.title.clone()),
            };
            return Some((n, info));
        }
        if let Some(hit) = find_shown(&n.children, source, level + 1, Some(n)) {
            return Some(hit);
        }
    }
    None
}

/// What property `name` (canonical) of the entry at `source` evaluates to; `expr` is its value
/// expression. A filter the pipeline already evaluated (`where`, `vis`, `checked`, `find`) is
/// read back from the tree; anything else is evaluated once, with the scenario, the entry's
/// `this` when it is shown, and the variables the pipeline gave that entry (the globals and the
/// `$vars` of enclosing menus written before it; globals only when the scope cannot be read).
/// Never executes anything.
pub fn field_value(
    tree: &MenuTree,
    env: &PreviewEnv,
    source: &SourceRef,
    name: &str,
    expr: &SyntaxNode,
) -> FieldValue {
    let shown = find_shown(&tree.root, source, 0, None);
    let evaluated = match &shown {
        Some((n, _)) => Some(&n.evaluated),
        None => tree
            .hidden
            .iter()
            .find(|h| !h.system && is_entry(&h.source, source))
            .map(|h| &h.evaluated)
            .or_else(|| {
                tree.rules
                    .iter()
                    .find(|r| is_entry(&r.source, source))
                    .map(|r| &r.evaluated)
            }),
    };
    if let Some(v) = evaluated.and_then(|e| recorded(e, name)) {
        return v;
    }
    let this: Option<ThisItem> = shown.map(|(n, info)| this_item(n, &info));
    let out = eval_field(expr, &tree.global_vars(env), &tree.loc, env, this);
    if out.side_effect {
        FieldValue::SideEffect
    } else if let Some(r) = out.undetermined {
        FieldValue::CantEvaluate(r)
    } else {
        match out.value {
            Value::Bool(true) => FieldValue::Yes,
            Value::Bool(false) => FieldValue::No,
            v => FieldValue::Text(capped(v.to_text())),
        }
    }
}
