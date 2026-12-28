//! The Nilesoft Shell install folder: where it is, what state its entries are in, and the
//! relink plans that point its links at a project.

mod detect;
mod elevate;
mod exec;
pub mod history;
pub(crate) mod plan;
mod shell_log;
pub(crate) mod state;

#[cfg(windows)]
pub use detect::RealReg;
pub use detect::{
    FakeReg, FoundBy, Install, RegRead, RegRoot, detect, detect_for_helper, detect_for_helper_in,
    detect_in,
};
pub use elevate::{
    Elevate, Elevation, MAX_PLAN_BYTES, PlanFile, RealElevate, plan_hash, relink_helper,
    remove_plan, result_path, write_plan,
};
#[cfg(windows)]
pub use elevate::{run_elevated, start_elevated};
pub use exec::{ExecReport, FakeLinks, FakeNode, LinkOps, RealLinks, execute};
pub(crate) use plan::links_to;
pub use plan::{
    Action, Expect, PLAN_VERSION, PlanError, RelinkPlan, Step, build_plan, build_restore_plan,
    timestamp, validate,
};
pub use shell_log::{MAX_LOG_READ, OLDER_SKIPPED, new_log_lines};
pub use state::{
    EntryState, Live, active_project, can_be_made_again, entry_state, is_linkable, is_protected,
    live, live_with, managed_names, unlinkable_entries,
};
pub(crate) use state::{linked_project, shown};
