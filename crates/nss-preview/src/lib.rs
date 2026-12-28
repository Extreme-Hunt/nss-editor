//! The simulated context menu: Windows' own items, the matchers that decide which
//! `modify`/`remove`/`item` blocks apply, and the pipeline that builds the menu tree.

pub mod columns;
mod conditions;
mod drop;
mod drop_check;
mod drop_edits;
mod icons;
mod key_values;
mod layout;
mod matchers;
mod pipeline;
pub mod places;
mod rule_plan;
mod system_items;
mod theme;
mod tree;

pub use drop::{
    Dragged, DropPlan, DropTarget, Placement, RuleAt, RuleChange, RuleFilter, RuleItem,
    capitalised, describe, line_of, plan_drop,
};
pub use drop_edits::{DropEdits, drop_edits, inserted_entry_start};
pub use icons::{IconSource, SvgText, icon_source, substitute_svg_colors};
pub use key_values::{KeySource, KeyValue, key_values, target_file};
pub use layout::{
    CHEVRON_W, DrawList, FontSpec, MIN_PANEL_WIDTH, NodePath, PRect, Panel, Row, SUBMENU_OVERLAP,
    TEXT_GAP, TextMeasure, layout_with_icons, shown_title,
};
pub use matchers::{FindPattern, TypeFilter, in_matches, mode_matches};
pub use pipeline::{BUILD_BUDGET, PreviewEnv, build_menu, build_menu_with_budget, fixed_variables};
pub use rule_plan::{Wish, plan_rule, rule_files, rule_reach, why_it_stays_hidden};
pub use system_items::{SysItem, system_items};
pub use theme::{
    Border, Gradient, GradientShape, Metrics, ResolvedTheme, SeparatorStyle, Shadow, Sides,
    StateColors, THEME_BUDGET, TipColors, TipStyle, View, metrics, resolve_theme,
    resolve_theme_with_budget,
};
pub use tree::{
    Explain, FieldValue, Hidden, Idle, MenuNode, MenuTree, NodeKind, ONLY_REAL, RuleLog, SourceRef,
    SysOrigin, VisState, explain, field_value,
};
