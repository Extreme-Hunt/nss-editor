//! Typed views over the syntax tree. Views never mutate the tree.

use crate::aliases::canonical_prop;
use crate::literal::string_value;
use nss_syntax::{SyntaxError, SyntaxKind, SyntaxNode, parse};
use rowan::TextSize;
use std::borrow::Cow;

/// A typed wrapper around a [`SyntaxNode`] of a specific kind.
pub trait AstNode: Sized {
    fn cast(node: SyntaxNode) -> Option<Self>;
    fn syntax(&self) -> &SyntaxNode;
}

macro_rules! ast_node {
    ($name:ident, $kind:ident) => {
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct $name(SyntaxNode);
        impl AstNode for $name {
            fn cast(node: SyntaxNode) -> Option<Self> {
                (node.kind() == SyntaxKind::$kind).then(|| Self(node))
            }
            fn syntax(&self) -> &SyntaxNode {
                &self.0
            }
        }
    };
}

ast_node!(Root, ROOT);
ast_node!(Item, ITEM);
ast_node!(Menu, MENU);
ast_node!(Separator, SEPARATOR);
ast_node!(Modify, MODIFY);
ast_node!(Remove, REMOVE);
ast_node!(Section, SECTION);
ast_node!(Assign, ASSIGN);
ast_node!(VarDecl, VAR_DECL);
ast_node!(ImageDecl, IMAGE_DECL);
ast_node!(Import, IMPORT);

/// Any top-level / body entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Item(Item),
    Menu(Menu),
    Separator(Separator),
    Modify(Modify),
    Remove(Remove),
    Section(Section),
    Assign(Assign),
    VarDecl(VarDecl),
    ImageDecl(ImageDecl),
    Import(Import),
    Error(SyntaxNode),
}

impl Entry {
    pub fn cast(node: SyntaxNode) -> Option<Entry> {
        use SyntaxKind as K;
        Some(match node.kind() {
            K::ITEM => Entry::Item(Item(node)),
            K::MENU => Entry::Menu(Menu(node)),
            K::SEPARATOR => Entry::Separator(Separator(node)),
            K::MODIFY => Entry::Modify(Modify(node)),
            K::REMOVE => Entry::Remove(Remove(node)),
            K::SECTION => Entry::Section(Section(node)),
            K::ASSIGN => Entry::Assign(Assign(node)),
            K::VAR_DECL => Entry::VarDecl(VarDecl(node)),
            K::IMAGE_DECL => Entry::ImageDecl(ImageDecl(node)),
            K::IMPORT => Entry::Import(Import(node)),
            K::ERROR => Entry::Error(node),
            _ => return None,
        })
    }

    pub fn syntax(&self) -> &SyntaxNode {
        match self {
            Entry::Item(n) => n.syntax(),
            Entry::Menu(n) => n.syntax(),
            Entry::Separator(n) => n.syntax(),
            Entry::Modify(n) => n.syntax(),
            Entry::Remove(n) => n.syntax(),
            Entry::Section(n) => n.syntax(),
            Entry::Assign(n) => n.syntax(),
            Entry::VarDecl(n) => n.syntax(),
            Entry::ImageDecl(n) => n.syntax(),
            Entry::Import(n) => n.syntax(),
            Entry::Error(n) => n,
        }
    }

    /// Properties of entries that carry a property list; empty for every other kind.
    pub fn props(&self) -> Vec<Property> {
        match self {
            Entry::Item(n) => n.props(),
            Entry::Menu(n) => n.props(),
            Entry::Separator(n) => n.props(),
            Entry::Modify(n) => n.props(),
            Entry::Remove(n) => n.props(),
            _ => Vec::new(),
        }
    }

    /// The last property whose canonical name matches (see `HasProps::prop`).
    pub fn prop(&self, canonical: &str) -> Option<Property> {
        match self {
            Entry::Item(n) => n.prop(canonical),
            Entry::Menu(n) => n.prop(canonical),
            Entry::Separator(n) => n.prop(canonical),
            Entry::Modify(n) => n.prop(canonical),
            Entry::Remove(n) => n.prop(canonical),
            _ => None,
        }
    }

    pub fn kind_name(&self) -> &'static str {
        match self {
            Entry::Item(_) => "item",
            Entry::Menu(_) => "menu",
            Entry::Separator(_) => "separator",
            Entry::Modify(_) => "modify",
            Entry::Remove(_) => "remove",
            Entry::Section(_) => "section",
            Entry::Assign(_) => "assign",
            Entry::VarDecl(_) => "variable",
            Entry::ImageDecl(_) => "image",
            Entry::Import(_) => "import",
            Entry::Error(_) => "error",
        }
    }
}

/// The deepest entry with `start <= offset <= end` (end inclusive), so a caret just after an
/// entry still selects it. Where one sibling ends at `offset` and the next starts there, the
/// one starting at `offset` wins.
pub fn entry_at(root: &Root, offset: TextSize) -> Option<Entry> {
    let mut found = None;
    let mut node = root.0.clone();
    loop {
        let mut candidates = Vec::new();
        collect_entries(&node, &mut candidates);
        let hit = candidates
            .into_iter()
            .filter(|e| e.syntax().text_range().contains_inclusive(offset))
            .max_by_key(|e| e.syntax().text_range().start() == offset);
        let Some(hit) = hit else { return found };
        node = hit.syntax().clone();
        found = Some(hit);
    }
}

/// The entries directly below `node`, looking through non-entry nodes (bodies, blocks, values).
fn collect_entries(node: &SyntaxNode, out: &mut Vec<Entry>) {
    for child in node.children() {
        match Entry::cast(child.clone()) {
            Some(e) => out.push(e),
            None => collect_entries(&child, out),
        }
    }
}

fn entries_of(node: &SyntaxNode) -> Vec<Entry> {
    node.children().filter_map(Entry::cast).collect()
}

fn child_of_kind(node: &SyntaxNode, kind: SyntaxKind) -> Option<SyntaxNode> {
    node.children().find(|c| c.kind() == kind)
}

/// First child node that is an expression (anything other than the key / name
/// structure). ERROR nodes are not values; they stay reachable via `syntax()`.
fn expr_child(node: &SyntaxNode) -> Option<SyntaxNode> {
    node.children().find(|c| {
        !matches!(
            c.kind(),
            SyntaxKind::KEY_PATH
                | SyntaxKind::IMAGE_NAMES
                | SyntaxKind::PROP_NAME
                | SyntaxKind::ERROR
        )
    })
}

impl Root {
    pub fn parse(text: &str) -> (Root, Vec<SyntaxError>) {
        let p = parse(text);
        (Root(p.syntax()), p.errors().to_vec())
    }

    pub fn entries(&self) -> impl Iterator<Item = Entry> {
        self.0.children().filter_map(Entry::cast)
    }
}

/// Entries that carry a `( property* )` list.
pub trait HasProps: AstNode {
    fn props(&self) -> Vec<Property> {
        child_of_kind(self.syntax(), SyntaxKind::PROP_LIST)
            .map(|l| l.children().filter_map(Property::cast).collect())
            .unwrap_or_default()
    }

    /// The last property whose canonical name matches (duplicates overwrite).
    fn prop(&self, canonical: &str) -> Option<Property> {
        let want = canonical_prop(canonical);
        self.props()
            .into_iter()
            .rev()
            .find(|p| p.canonical() == want)
    }
}

impl HasProps for Item {}
impl HasProps for Menu {}
impl HasProps for Separator {}
impl HasProps for Modify {}
impl HasProps for Remove {}

impl Menu {
    pub fn body(&self) -> Vec<Entry> {
        child_of_kind(&self.0, SyntaxKind::MENU_BODY)
            .map(|b| entries_of(&b))
            .unwrap_or_default()
    }
}

impl Item {
    /// Body properties split on commas; empty groups are dropped. Empty when
    /// there is no body.
    pub fn command_groups(&self) -> Vec<Vec<Property>> {
        let Some(body) = child_of_kind(&self.0, SyntaxKind::ITEM_BODY) else {
            return Vec::new();
        };
        let mut groups = vec![Vec::new()];
        for el in body.children_with_tokens() {
            match el.kind() {
                SyntaxKind::COMMA => groups.push(Vec::new()),
                SyntaxKind::PROPERTY => {
                    if let Some(p) = el.into_node().and_then(Property::cast) {
                        groups.last_mut().unwrap().push(p);
                    }
                }
                _ => {}
            }
        }
        groups.retain(|g| !g.is_empty());
        groups
    }
}

/// A `name[=value]` property.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property(SyntaxNode);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PropValue {
    Bare,
    Expr(SyntaxNode),
    Block(SyntaxNode),
}

impl AstNode for Property {
    fn cast(node: SyntaxNode) -> Option<Self> {
        (node.kind() == SyntaxKind::PROPERTY).then(|| Self(node))
    }
    fn syntax(&self) -> &SyntaxNode {
        &self.0
    }
}

impl Property {
    /// The name as written, e.g. `cmd-line`.
    pub fn name_text(&self) -> String {
        child_of_kind(&self.0, SyntaxKind::PROP_NAME)
            .map(|n| {
                n.children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .filter(|t| !t.kind().is_trivia())
                    .map(|t| t.text().to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn canonical(&self) -> Cow<'static, str> {
        canonical_prop(&self.name_text())
    }

    /// True iff an `=` or `:` token is present. Distinguishes a truly bare
    /// property (`admin`) from a broken one with no value (`title=`), both of
    /// which report `PropValue::Bare` from `value()`.
    pub fn has_assign(&self) -> bool {
        self.0
            .children_with_tokens()
            .any(|e| matches!(e.kind(), SyntaxKind::EQ | SyntaxKind::COLON))
    }

    pub fn value(&self) -> PropValue {
        match expr_child(&self.0) {
            None => PropValue::Bare,
            Some(n) if n.kind() == SyntaxKind::BLOCK_EXPR => PropValue::Block(n),
            Some(n) => PropValue::Expr(n),
        }
    }

    /// Source text of the value, or `None` for a bare property.
    pub fn value_text(&self) -> Option<String> {
        match self.value() {
            PropValue::Bare => None,
            PropValue::Expr(n) | PropValue::Block(n) => Some(n.text().to_string()),
        }
    }
}

/// Key path pieces, lowercased. Split on `.` only; `-` stays in its piece.
fn key_pieces(path: &SyntaxNode) -> Vec<String> {
    let mut pieces = vec![String::new()];
    for t in path.children_with_tokens().filter_map(|e| e.into_token()) {
        match t.kind() {
            SyntaxKind::DOT => pieces.push(String::new()),
            k if k.is_trivia() => {}
            _ => pieces
                .last_mut()
                .unwrap()
                .push_str(&t.text().to_lowercase()),
        }
    }
    pieces.retain(|p| !p.is_empty());
    pieces
}

fn key_of(node: &SyntaxNode) -> Vec<String> {
    child_of_kind(node, SyntaxKind::KEY_PATH)
        .map(|k| key_pieces(&k))
        .unwrap_or_default()
}

impl Section {
    pub fn key(&self) -> Vec<String> {
        key_of(&self.0)
    }

    pub fn children(&self) -> Vec<Entry> {
        child_of_kind(&self.0, SyntaxKind::BLOCK)
            .map(|b| entries_of(&b))
            .unwrap_or_default()
    }
}

impl Assign {
    pub fn key(&self) -> Vec<String> {
        key_of(&self.0)
    }

    pub fn value(&self) -> Option<SyntaxNode> {
        expr_child(&self.0)
    }
}

impl VarDecl {
    pub fn name(&self) -> String {
        self.0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .find(|t| t.kind() == SyntaxKind::IDENT)
            .map(|t| t.text().to_string())
            .unwrap_or_default()
    }

    pub fn value(&self) -> Option<SyntaxNode> {
        expr_child(&self.0)
    }
}

impl ImageDecl {
    /// Names with quotes stripped, lowercased, spaces replaced by `_`.
    pub fn names(&self) -> Vec<String> {
        let Some(names) = child_of_kind(&self.0, SyntaxKind::IMAGE_NAMES) else {
            return Vec::new();
        };
        names
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter_map(|t| match t.kind() {
                SyntaxKind::IDENT => Some(t.text().to_string()),
                SyntaxKind::DQ_STRING | SyntaxKind::SQ_STRING => string_value(t.text()),
                _ => None,
            })
            .map(|n| n.to_lowercase().replace(' ', "_"))
            .collect()
    }

    pub fn value(&self) -> Option<SyntaxNode> {
        expr_child(&self.0)
    }
}

impl Import {
    pub fn is_lang(&self) -> bool {
        self.0
            .children_with_tokens()
            .filter_map(|e| e.into_token())
            .filter(|t| t.kind() == SyntaxKind::IDENT)
            .nth(1)
            .is_some_and(|t| {
                t.text().eq_ignore_ascii_case("lang") || t.text().eq_ignore_ascii_case("loc")
            })
    }

    /// Content of a plain string-literal path (see `string_value`). `None` for any other
    /// expression, including interpolated strings.
    pub fn path_literal(&self) -> Option<String> {
        let lit = child_of_kind(&self.0, SyntaxKind::LITERAL)?;
        string_value(lit.first_token()?.text())
    }

    /// True when the import sits inside a `BLOCK` or `MENU_BODY`.
    pub fn is_partial(&self) -> bool {
        self.0
            .parent()
            .is_some_and(|p| matches!(p.kind(), SyntaxKind::BLOCK | SyntaxKind::MENU_BODY))
    }
}
