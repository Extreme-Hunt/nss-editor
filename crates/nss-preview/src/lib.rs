//! The simulated context menu: Windows' own items plus the matchers that decide which
//! `modify`/`remove`/`item` blocks apply.

mod matchers;
mod system_items;

pub use matchers::{FindPattern, TypeFilter, in_matches, mode_matches};
pub use system_items::{SysItem, system_items};
