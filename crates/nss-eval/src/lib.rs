//! Evaluator for Nilesoft Shell expressions over the `nss-syntax` CST.

mod eval;
mod value;

pub use eval::{Context, EvalError, Evaluator, MAX_DEPTH, MAX_STEPS, Outcome, TIME_LIMIT};
pub use value::{IconRef, Rgba, Value};
