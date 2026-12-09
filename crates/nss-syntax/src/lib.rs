//! Lossless syntax layer for Nilesoft Shell `.nss` files.

mod kind;
pub mod lexer;
mod parser;

pub use kind::{NssLang, SyntaxElement, SyntaxKind, SyntaxNode, SyntaxToken};
pub use parser::{Parse, SyntaxError, is_unterminated, parse, parse_expression, parse_statements};
