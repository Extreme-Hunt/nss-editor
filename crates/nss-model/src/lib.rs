//! Typed, read-only views over the `.nss` syntax tree.

mod about;
pub mod aliases;
pub mod ast;
pub mod complete;
pub mod conditions;
pub mod diagnostics;
pub mod edit;
pub mod edit_entries;
pub mod files;
pub mod flatten;
pub mod form;
pub mod format;
pub mod image_raw;
pub mod imports;
pub mod keys;
pub mod links;
pub mod literal;
pub mod locate;
pub mod outline;
pub mod project;
pub mod rule_text;
pub mod schema;
pub mod section_edit;
mod source_text;
pub mod templates;

pub use ast::*;
pub use edit::map_range;
pub use flatten::{FlatAssign, ProjectAssign, flatten, flatten_project, walk_entries};
pub use literal::{LiteralValue, literal_value, string_value};
pub use locate::{container_holding, entry_at, entry_starting_at};
pub use source_text::SourceText;
