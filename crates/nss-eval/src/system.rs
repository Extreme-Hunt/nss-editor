//! Read-only queries about the real machine. The evaluator reaches the system only through this
//! trait; tests use a fake.

use crate::value::Value;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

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

/// A scripted system for tests. Lookups are case-insensitive and every call is logged as
/// `"<method>:<args>"`, so tests can assert that nothing reached the system.
#[derive(Default)]
pub struct FakeSystem {
    /// Lowercased path to "is a directory".
    paths: HashMap<String, bool>,
    attributes: HashMap<String, u32>,
    packages: HashMap<String, String>,
    regs: HashMap<(String, String), Value>,
    fonts: HashSet<String>,
    env: HashMap<String, String>,
    folders: HashMap<String, String>,
    log: RefCell<Vec<String>>,
}

impl FakeSystem {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_path(mut self, p: &str, is_dir: bool) -> Self {
        self.paths.insert(p.to_lowercase(), is_dir);
        self
    }

    pub fn with_attributes(mut self, p: &str, bits: u32) -> Self {
        self.attributes.insert(p.to_lowercase(), bits);
        self
    }

    pub fn with_package(mut self, name: &str, path: &str) -> Self {
        self.packages.insert(name.to_lowercase(), path.into());
        self
    }

    pub fn with_reg(mut self, key: &str, value: &str, v: Value) -> Self {
        self.regs
            .insert((key.to_lowercase(), value.to_lowercase()), v);
        self
    }

    pub fn with_font(mut self, family: &str) -> Self {
        self.fonts.insert(family.to_lowercase());
        self
    }

    pub fn with_env(mut self, name: &str, value: &str) -> Self {
        self.env.insert(name.to_lowercase(), value.into());
        self
    }

    pub fn with_folder(mut self, name: &str, path: &str) -> Self {
        self.folders.insert(name.to_lowercase(), path.into());
        self
    }

    /// Every call received so far, oldest first.
    pub fn calls(&self) -> Vec<String> {
        self.log.borrow().clone()
    }

    fn record(&self, method: &str, arg: &str) {
        self.log.borrow_mut().push(format!("{method}:{arg}"));
    }
}

impl System for FakeSystem {
    fn path_exists(&self, p: &str) -> bool {
        self.record("path_exists", p);
        self.paths.contains_key(&p.to_lowercase())
    }
    fn is_dir(&self, p: &str) -> bool {
        self.record("is_dir", p);
        self.paths.get(&p.to_lowercase()).copied().unwrap_or(false)
    }
    fn attributes(&self, p: &str) -> Option<u32> {
        self.record("attributes", p);
        self.attributes.get(&p.to_lowercase()).copied()
    }
    fn package_path(&self, name: &str) -> Option<String> {
        self.record("package_path", name);
        self.packages.get(&name.to_lowercase()).cloned()
    }
    fn reg_get(&self, key: &str, value: &str) -> Option<Value> {
        self.record("reg_get", &format!("{key}|{value}"));
        self.regs
            .get(&(key.to_lowercase(), value.to_lowercase()))
            .cloned()
    }
    fn font_exists(&self, family: &str) -> bool {
        self.record("font_exists", family);
        self.fonts.contains(&family.to_lowercase())
    }
    fn env(&self, name: &str) -> Option<String> {
        self.record("env", name);
        self.env.get(&name.to_lowercase()).cloned()
    }
    fn known_folder(&self, name: &str) -> Option<String> {
        self.record("known_folder", name);
        self.folders.get(&name.to_lowercase()).cloned()
    }
}
