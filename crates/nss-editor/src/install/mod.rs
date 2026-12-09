//! The Nilesoft Shell install folder: where it is, what state its entries are in, and the
//! relink plans that point its links at a project.

mod detect;
mod exec;
pub mod history;
mod plan;
mod state;

#[cfg(windows)]
pub use detect::RealReg;
pub use detect::{FakeReg, FoundBy, Install, RegRead, RegRoot, detect, detect_in};
pub use exec::{ExecReport, FakeLinks, FakeNode, LinkOps, RealLinks, execute};
pub use plan::{
    Action, Expect, PLAN_VERSION, PlanError, RelinkPlan, Step, build_plan, timestamp, validate,
};
pub use state::{EntryState, active_project, entry_state, is_protected, managed_names};
