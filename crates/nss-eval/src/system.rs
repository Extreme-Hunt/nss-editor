//! Read-only queries about the real machine. The evaluator reaches the system only through this
//! trait; tests use a fake.

use crate::value::Value;

pub trait System {
    fn path_exists(&self, p: &str) -> bool;
    fn is_dir(&self, p: &str) -> bool;
    /// `FILE_ATTRIBUTE_*` bits.
    fn attributes(&self, p: &str) -> Option<u32>;
    fn package_path(&self, name: &str) -> Option<String>;
    fn reg_get(&self, key: &str, value: &str) -> Option<Value>;
    fn font_exists(&self, family: &str) -> bool;
    fn env(&self, name: &str) -> Option<String>;
    /// `"desktop"`, `"prog32"`, `"sendto"`, ...
    fn known_folder(&self, name: &str) -> Option<String>;
}

/// A system that knows nothing.
pub struct NoSystem;

impl System for NoSystem {
    fn path_exists(&self, _: &str) -> bool {
        false
    }
    fn is_dir(&self, _: &str) -> bool {
        false
    }
    fn attributes(&self, _: &str) -> Option<u32> {
        None
    }
    fn package_path(&self, _: &str) -> Option<String> {
        None
    }
    fn reg_get(&self, _: &str, _: &str) -> Option<Value> {
        None
    }
    fn font_exists(&self, _: &str) -> bool {
        false
    }
    fn env(&self, _: &str) -> Option<String> {
        None
    }
    fn known_folder(&self, _: &str) -> Option<String> {
        None
    }
}
