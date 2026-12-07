//! Recursive-descent parser producing a lossless rowan tree.

mod entries;
mod expr;
mod props;

use crate::lexer::lex;
use crate::{SyntaxKind, SyntaxNode};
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

/// Parses `.nss` source text. Never fails: problems become `ERROR` nodes.
pub fn parse(text: &str) -> Parse {
    let mut p = Parser::new(text);
    p.builder.start_node(SyntaxKind::ROOT.into());
    entries::entries(&mut p, false);
    p.eat_trivia();
    p.finish_node();
    p.finish()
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

pub(crate) struct Parser<'t> {
    text: &'t str,
    kinds: Vec<SyntaxKind>,
    /// Start byte offset of each token, plus the total length at the end.
    starts: Vec<usize>,
    pos: usize,
    builder: GreenNodeBuilder<'static>,
    errors: Vec<SyntaxError>,
}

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
        }
    }

    fn finish(self) -> Parse {
        Parse {
            green: self.builder.finish(),
            errors: self.errors,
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
