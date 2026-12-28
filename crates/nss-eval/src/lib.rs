//! Evaluator for Nilesoft Shell expressions over the `nss-syntax` CST.

mod builtins;
mod ctx;
mod eval;
pub mod ids;
mod interp;
mod names;
mod scenario;
mod store;
mod system;
mod value;

pub use builtins::{call_builtin, css_color_names};
pub use ctx::{ScenarioCtx, ThisItem};
pub use eval::{
    Context, EvalError, Evaluator, MAX_DEPTH, MAX_STEPS, Outcome, TIME_LIMIT, assigned_vars,
    is_fixed,
};
pub use ids::{IdInfo, all_ids, id_info};
pub use interp::expand_env;
pub use names::builtin_names;
pub use scenario::{
    BackOf, DEFAULT_INSTALL_DIR, DriveKind, Keys, Scenario, Target, builtin_scenarios,
};
pub use store::{
    Named, load_scenarios, remove_scenario, same_scenario_name, save_scenario, scenario_named,
};
pub use system::{FakeSystem, MemoSystem, NoSystem, System, is_network_path};
pub use value::{IconRef, Rgba, Value};
