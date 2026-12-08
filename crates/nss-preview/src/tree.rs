//! The simulated menu: what [`crate::build_menu`] returns.

use crate::pipeline::{PreviewEnv, eval_image_decl};
use nss_eval::Value;
use nss_syntax::SyntaxNode;
use rowan::TextRange;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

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
}

#[derive(Debug, Clone, Default)]
pub struct MenuTree {
    pub root: Vec<MenuNode>,
    pub hidden: Vec<Hidden>,
    pub notes: Vec<String>,
    /// `@name = expr` declarations by normalised name, unevaluated. Evaluated lazily when an
    /// `icon.name` is rendered.
    pub image_decls: BTreeMap<String, (PathBuf, SyntaxNode)>,
    /// The top-level `$name = expr` variables (lowercase name, evaluated in file order), which
    /// image declarations can read (`@color3`).
    pub global_vars: Vec<(String, Value)>,
    /// Memo for [`MenuTree::image_decl`]. Declarations such as `@if(theme.islight, ..)` depend on
    /// the build's `PreviewEnv`, so a tree is only valid for the env it was built with (a new tree
    /// is built per env), and so is this memo.
    pub image_memo: RefCell<HashMap<String, Option<Value>>>,
}

impl MenuTree {
    /// The value of the project's `@name` image declaration, evaluated on first use and memoised.
    /// `env` must be the one this tree was built with. `None` for an unknown name, or when the
    /// declaration is undetermined, hits an evaluation cap, or yields nothing.
    pub fn image_decl(&self, name: &str, env: &PreviewEnv) -> Option<Value> {
        let key = name.to_lowercase().replace(' ', "_");
        if let Some(hit) = self.image_memo.borrow().get(&key) {
            return hit.clone();
        }
        let (_, node) = self.image_decls.get(&key)?;
        let value = eval_image_decl(node, &self.global_vars, env);
        self.image_memo.borrow_mut().insert(key, value.clone());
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
        self.root == other.root
            && self.hidden == other.hidden
            && self.notes == other.notes
            && decls(self) == decls(other)
    }
}
