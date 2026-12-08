//! Typed, read-only views over the `.nss` syntax tree.

pub mod aliases;
pub mod ast;
pub mod edit;
pub mod edit_entries;
pub mod flatten;

pub use ast::*;
pub use flatten::{FlatAssign, flatten};
