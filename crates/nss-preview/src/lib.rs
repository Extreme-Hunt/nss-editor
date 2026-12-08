//! The simulated context menu: Windows' own items, the matchers that decide which
//! `modify`/`remove`/`item` blocks apply, and the pipeline that builds the menu tree.

mod matchers;
mod pipeline;
mod system_items;
mod theme;
mod tree;

pub use matchers::{FindPattern, TypeFilter, in_matches, mode_matches};
pub use pipeline::{PreviewEnv, build_menu};
pub use system_items::{SysItem, system_items};
pub use theme::{
    Border, Metrics, ResolvedTheme, SeparatorStyle, Shadow, Sides, StateColors, TipColors,
    TipStyle, View, metrics, resolve_theme,
};
pub use tree::{Hidden, MenuNode, MenuTree, NodeKind, SourceRef, VisState};
