//! The Nilesoft Shell install folder: where it is, and what state its entries are in.

mod detect;
mod state;

#[cfg(windows)]
pub use detect::RealReg;
pub use detect::{FakeReg, FoundBy, Install, RegRead, RegRoot, detect, detect_in};
pub use state::{EntryState, active_project, entry_state, is_protected, managed_names};
