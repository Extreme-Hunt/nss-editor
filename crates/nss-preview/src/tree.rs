//! The simulated menu: what [`crate::build_menu`] returns.

use crate::pipeline::{GlobalDecl, PreviewEnv, eval_global_vars, eval_image_decl};
use nss_eval::{Rgba, Value};
use nss_syntax::SyntaxNode;
use rowan::TextRange;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// A place in the user's files.
#[derive(Debug, Clone, PartialEq, Eq)]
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

#[derive(Debug, Clone, PartialEq)]
pub struct MenuNode {
    pub kind: NodeKind,
    /// After evaluation; `&` is kept for rendering.
    pub title: String,
    pub keys: Option<String>,
    /// The raw evaluated image value; icon mapping happens at render time.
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
    /// The `modify` rules that changed this node.
    pub modified_by: Vec<SourceRef>,
    pub sys_id: Option<String>,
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

fn same_file(a: &Path, b: &Path) -> bool {
    a == b || nss_model::project::key_of(a) == nss_model::project::key_of(b)
}

fn is_entry(s: &SourceRef, source: &SourceRef) -> bool {
    same_file(&s.file, &source.file) && s.range.start() == source.range.start()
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
        .find(|h| h.sys_id.is_none() && is_entry(&h.source, source))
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
        h.sys_id.is_none()
            && same_file(&h.source.file, &source.file)
            && h.source.range.contains_inclusive(source.range.start())
    })?;
    Some(Explain {
        shown: false,
        rule: false,
        reasons: vec![format!("inside hidden menu '{}'", menu.title)],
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

    /// The value of the project's `@name` image declaration, evaluated on first use and memoised
    /// per `env` (`theme_dark` and `image_colors`; the memo is dropped when they change).
    /// `None` for an unknown name, or when the declaration is undetermined, hits an evaluation
    /// cap, or yields nothing.
    pub fn image_decl(&self, name: &str, env: &PreviewEnv) -> Option<Value> {
        let key = name.to_lowercase().replace(' ', "_");
        let (_, node) = self.image_decls.get(&key)?;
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
        if let Some(hit) = memo.values.get(&key) {
            return hit.clone();
        }
        let vars = memo
            .vars
            .get_or_insert_with(|| eval_global_vars(&self.global_decls, &self.loc, env));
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
    }
}
