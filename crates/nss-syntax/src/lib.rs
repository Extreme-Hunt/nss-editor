//! Lossless syntax layer for Nilesoft Shell `.nss` files.

mod brackets;
mod kind;
pub mod lexer;
mod parser;

pub use brackets::matching_bracket;
pub use kind::{NssLang, SyntaxKind, SyntaxNode, SyntaxToken};
pub use parser::{
    Parse, SyntaxError, is_unterminated, parse, parse_expression, parse_statements, parsed_bytes,
};
