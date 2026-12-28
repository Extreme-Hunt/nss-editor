//! Recursive-descent parser producing a lossless rowan tree.

mod entries;
mod expr;
mod props;

use crate::lexer::lex;
use crate::{SyntaxKind, SyntaxNode};
use std::cell::Cell;

use rowan::{Checkpoint, GreenNode, GreenNodeBuilder, TextRange, TextSize};

/// A parse error with the byte range it applies to.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SyntaxError {
    pub message: String,
    pub range: TextRange,
}

/// The result of parsing: a lossless tree plus any errors.
#[derive(Clone, Debug)]
pub struct Parse {
    green: GreenNode,
    errors: Vec<SyntaxError>,
}

impl Parse {
    pub fn syntax(&self) -> SyntaxNode {
        SyntaxNode::new_root(self.green.clone())
    }

    pub fn errors(&self) -> &[SyntaxError] {
        &self.errors
    }

    pub fn debug_tree(&self) -> String {
        format!("{:#?}", self.syntax())
    }
}

thread_local! {
    static PARSED_BYTES: Cell<usize> = const { Cell::new(0) };
}

/// How much text [`parse`] was given on this thread so far, for tests: how often a file is parsed
/// again.
pub fn parsed_bytes() -> usize {
    PARSED_BYTES.get()
}

/// Parses `.nss` source text. Never fails: problems become `ERROR` nodes.
pub fn parse(text: &str) -> Parse {
    PARSED_BYTES.set(PARSED_BYTES.get() + text.len());
    let mut p = Parser::new(text);
    p.builder.start_node(SyntaxKind::ROOT.into());
    entries::entries(&mut p, false);
    p.eat_trivia();
    p.finish_node();
    p.finish()
}

/// Parses the text of a standalone expression, as found inside `@(…)` or a string
/// interpolation: one expression with assignment allowed. Leftover tokens become an `ERROR`
/// node plus an error. Lossless; never fails.
pub fn parse_expression(text: &str) -> (SyntaxNode, Vec<SyntaxError>) {
    parse_with(text, expr::standalone)
}

/// Parses the contents of an `@{…}` block as if wrapped in `{ }`: a `ROOT` whose single
/// child is a brace-less `BLOCK_EXPR`. Lossless; never fails.
pub fn parse_statements(text: &str) -> (SyntaxNode, Vec<SyntaxError>) {
    parse_with(text, expr::bare_block)
}

fn parse_with(text: &str, body: impl FnOnce(&mut Parser)) -> (SyntaxNode, Vec<SyntaxError>) {
    let mut p = Parser::new(text);
    p.builder.start_node(SyntaxKind::ROOT.into());
    body(&mut p);
    p.eat_trivia();
    p.finish_node();
    let parse = p.finish();
    (parse.syntax(), parse.errors)
}

/// Whether a comment or string token (its kind and text) is missing its closer.
pub fn is_unterminated(kind: SyntaxKind, text: &str) -> bool {
    unterminated(kind, text).is_some()
}

/// The error message for a comment or string token that is missing its closer.
fn unterminated(kind: SyntaxKind, text: &str) -> Option<&'static str> {
    match kind {
        SyntaxKind::BLOCK_COMMENT if text.len() < 4 || !text.ends_with("*/") => {
            Some("unterminated block comment")
        }
        SyntaxKind::SQ_STRING | SyntaxKind::BT_STRING => {
            let quote = text.chars().next()?;
            (text.len() < 2 || !text.ends_with(quote)).then_some("unterminated string")
        }
        SyntaxKind::DQ_STRING => {
            // A closing quote preceded by an odd number of backslashes is escaped.
            let body = text.strip_suffix('"').unwrap_or(text);
            let escapes = body.len() - body.trim_end_matches('\\').len();
            (text.len() < 2 || !text.ends_with('"') || escapes % 2 == 1)
                .then_some("unterminated string")
        }
        _ => None,
    }
}

fn is_closer(k: SyntaxKind) -> bool {
    matches!(
        k,
        SyntaxKind::R_PAREN | SyntaxKind::R_BRACE | SyntaxKind::R_BRACK
    )
}

pub(crate) struct Parser<'t> {
    text: &'t str,
    kinds: Vec<SyntaxKind>,
    /// Start byte offset of each token, plus the total length at the end.
    starts: Vec<usize>,
    pos: usize,
    builder: GreenNodeBuilder<'static>,
    errors: Vec<SyntaxError>,
    /// Current recursion depth; see `MAX_DEPTH`.
    depth: usize,
    /// Left-operand wraps (chain links) currently open; see `MAX_TREE_DEPTH`.
    wraps: usize,
}

/// Maximum recursion depth the parser follows. Beyond it the remainder is wrapped flat in
/// an `ERROR` node. No real config nests anywhere near this.
pub(crate) const MAX_DEPTH: usize = 128;

/// Maximum tree depth: recursion levels plus chain links (`a||b||…`, `f()()…`, `a.b.c…`),
/// each of which nests the left operand one level deeper. Chains are iterative in the
/// parser but rowan drops, debug-prints and walks trees recursively, so the tree depth is
/// bounded too; past it the rest of a chain is wrapped flat in an `ERROR` node. Larger than
/// `MAX_DEPTH` so long generated chains (e.g. a `where` over hundreds of extensions) parse.
pub(crate) const MAX_TREE_DEPTH: usize = 1024;

impl<'t> Parser<'t> {
    fn new(text: &'t str) -> Self {
        let tokens = lex(text);
        let mut starts = Vec::with_capacity(tokens.len() + 1);
        let mut at = 0usize;
        for t in &tokens {
            starts.push(at);
            at += usize::from(t.len);
        }
        starts.push(at);
        Parser {
            text,
            kinds: tokens.iter().map(|t| t.kind).collect(),
            starts,
            pos: 0,
            builder: GreenNodeBuilder::new(),
            errors: Vec::new(),
            depth: 0,
            wraps: 0,
        }
    }

    fn finish(self) -> Parse {
        let mut errors = self.errors;
        // Unterminated-token errors are recorded when emitted, so order by position.
        errors.sort_by_key(|e| e.range.start());
        Parse {
            green: self.builder.finish(),
            errors,
        }
    }

    /// Enters one nesting level. Returns `false` (and enters nothing) at the limit.
    pub(crate) fn enter(&mut self) -> bool {
        if self.depth >= MAX_DEPTH || !self.can_wrap() {
            return false;
        }
        self.depth += 1;
        true
    }

    pub(crate) fn leave(&mut self) {
        self.depth -= 1;
    }

    /// True while one more level of tree depth is within `MAX_TREE_DEPTH`.
    pub(crate) fn can_wrap(&self) -> bool {
        self.depth + self.wraps < MAX_TREE_DEPTH
    }

    /// Wraps the chain so far (from `cp`) in a `kind` node, then runs `link` inside it.
    /// Callers must have checked `can_wrap`; the link stays open until `unwrap_chain`.
    pub(crate) fn wrap_chain(
        &mut self,
        cp: Checkpoint,
        kind: SyntaxKind,
        link: impl FnOnce(&mut Self),
    ) {
        self.start_node_at(cp, kind);
        link(self);
        self.finish_node();
        self.wraps += 1;
    }

    /// Returns `n` chain links to the budget when a chain ends.
    pub(crate) fn unwrap_chain(&mut self, n: usize) {
        self.wraps -= n;
    }

    /// The chain from `cp` is too deep: reports it and wraps the chain plus the rest of the
    /// input (up to an unmatched closer or EOF) flat in one `ERROR` node.
    pub(crate) fn chain_too_deep(&mut self, cp: Checkpoint) {
        self.error("nesting too deep");
        self.start_node_at(cp, SyntaxKind::ERROR);
        self.skip_balanced(false);
        self.finish_node();
    }

    /// Reports excessive nesting and wraps the remainder in one `ERROR` node, consuming
    /// tokens iteratively. With `group`, the current token is an opener and only its
    /// balanced group is consumed; otherwise everything up to an unmatched closer or EOF.
    /// Returns `None` (consuming nothing) when at a closer or end of input.
    pub(crate) fn skip_deep(&mut self, group: bool) -> Option<SyntaxKind> {
        self.error("nesting too deep");
        if self.current().is_none_or(is_closer) {
            return None;
        }
        self.start_node(SyntaxKind::ERROR);
        self.skip_balanced(group);
        self.finish_node();
        Some(SyntaxKind::ERROR)
    }

    /// Bumps tokens with a bracket counter; see `skip_deep`.
    pub(crate) fn skip_balanced(&mut self, group: bool) {
        let mut open = 0usize;
        while let Some(k) = self.current() {
            if is_closer(k) {
                if open == 0 {
                    break;
                }
                open -= 1;
                self.bump();
                if open == 0 && group {
                    break;
                }
                continue;
            }
            if matches!(
                k,
                SyntaxKind::L_PAREN | SyntaxKind::L_BRACE | SyntaxKind::L_BRACK
            ) {
                open += 1;
            }
            self.bump();
        }
    }

    /// Index of the first significant token at or after `pos`.
    fn sig_index(&self) -> usize {
        let mut i = self.pos;
        while i < self.kinds.len() && self.kinds[i].is_trivia() {
            i += 1;
        }
        i
    }

    fn emit(&mut self, i: usize) {
        let s = &self.text[self.starts[i]..self.starts[i + 1]];
        if let Some(message) = unterminated(self.kinds[i], s) {
            let range = TextRange::new(
                TextSize::try_from(self.starts[i]).expect("offset fits u32"),
                TextSize::try_from(self.starts[i + 1]).expect("offset fits u32"),
            );
            self.errors.push(SyntaxError {
                message: message.to_string(),
                range,
            });
        }
        self.builder.token(self.kinds[i].into(), s);
    }

    /// Emits pending trivia into the currently open node.
    pub(crate) fn eat_trivia(&mut self) {
        while self.pos < self.kinds.len() && self.kinds[self.pos].is_trivia() {
            self.emit(self.pos);
            self.pos += 1;
        }
    }

    /// Index of the next raw token, for progress assertions.
    pub(crate) fn position(&self) -> usize {
        self.pos
    }

    /// The next significant token kind, or `None` at end of input.
    pub(crate) fn current(&self) -> Option<SyntaxKind> {
        self.nth(0)
    }

    /// The `n`th significant token ahead (0 = current).
    pub(crate) fn nth(&self, n: usize) -> Option<SyntaxKind> {
        self.kinds[self.pos..]
            .iter()
            .copied()
            .filter(|k| !k.is_trivia())
            .nth(n)
    }

    pub(crate) fn at(&self, kind: SyntaxKind) -> bool {
        self.current() == Some(kind)
    }

    /// Text of the current significant token (empty at end of input).
    pub(crate) fn current_text(&self) -> &'t str {
        let i = self.sig_index();
        if i < self.kinds.len() {
            &self.text[self.starts[i]..self.starts[i + 1]]
        } else {
            ""
        }
    }

    /// True when the current token is an `IDENT` equal to `kw`, ignoring ASCII case.
    pub(crate) fn at_ident(&self, kw: &str) -> bool {
        self.at(SyntaxKind::IDENT) && self.current_text().eq_ignore_ascii_case(kw)
    }

    /// True when only spaces or tabs precede the current token on its line.
    fn at_line_start(&self) -> bool {
        let i = self.sig_index();
        let start = self.starts[i.min(self.kinds.len())];
        self.text[..start]
            .bytes()
            .rev()
            .take_while(|&b| b != b'\n')
            .all(|b| b == b' ' || b == b'\t')
    }

    /// True at a line-leading entry keyword followed by `(`, e.g. `item(`. Used to end an
    /// unclosed property list while the user is still typing it.
    pub(crate) fn at_entry_start(&self) -> bool {
        self.at(SyntaxKind::IDENT)
            && entries::ENTRY_KEYWORDS
                .iter()
                .any(|(kw, _)| self.at_ident(kw))
            && self.nth(1) == Some(SyntaxKind::L_PAREN)
            && self.at_line_start()
    }

    /// True when no trivia separates the previous token from the current one.
    pub(crate) fn adjacent(&self) -> bool {
        let i = self.sig_index();
        i > 0 && i < self.kinds.len() && !self.kinds[i - 1].is_trivia()
    }

    /// True when the current token is `sep` (adjacent to the previous token) and
    /// is directly followed, without trivia, by an `IDENT`.
    pub(crate) fn at_joined_ident(&self, sep: &[SyntaxKind]) -> bool {
        let i = self.sig_index();
        self.adjacent()
            && sep.contains(&self.kinds[i])
            && self.kinds.get(i + 1) == Some(&SyntaxKind::IDENT)
    }

    /// Consumes pending trivia and the current token. No-op at end of input.
    pub(crate) fn bump(&mut self) {
        self.eat_trivia();
        if self.pos < self.kinds.len() {
            self.emit(self.pos);
            self.pos += 1;
        }
    }

    /// Opens a node. Pending trivia is flushed first so it stays outside the node.
    pub(crate) fn start_node(&mut self, kind: SyntaxKind) {
        self.eat_trivia();
        self.builder.start_node(kind.into());
    }

    pub(crate) fn finish_node(&mut self) {
        self.builder.finish_node();
    }

    /// A position to later wrap with `start_node_at`. Pending trivia is flushed first.
    pub(crate) fn checkpoint(&mut self) -> Checkpoint {
        self.eat_trivia();
        self.builder.checkpoint()
    }

    pub(crate) fn start_node_at(&mut self, cp: Checkpoint, kind: SyntaxKind) {
        self.builder.start_node_at(cp, kind.into());
    }

    fn current_range(&self) -> TextRange {
        let i = self.sig_index();
        let (s, e) = if i < self.kinds.len() {
            (self.starts[i], self.starts[i + 1])
        } else {
            (self.text.len(), self.text.len())
        };
        TextRange::new(
            TextSize::try_from(s).expect("offset fits u32"),
            TextSize::try_from(e).expect("offset fits u32"),
        )
    }

    /// Records an error at the current token.
    pub(crate) fn error(&mut self, msg: &str) {
        let range = self.current_range();
        self.errors.push(SyntaxError {
            message: msg.to_string(),
            range,
        });
    }

    /// Records an error and wraps the current token in a single-token `ERROR` node.
    pub(crate) fn error_bump(&mut self, msg: &str) {
        self.error(msg);
        self.start_node(SyntaxKind::ERROR);
        self.bump();
        self.finish_node();
    }
}
