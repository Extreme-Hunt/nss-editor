//! Lossless syntax layer for Nilesoft Shell `.nss` files.

mod kind;
pub mod lexer;

pub use kind::{NssLang, SyntaxElement, SyntaxKind, SyntaxNode, SyntaxToken};
