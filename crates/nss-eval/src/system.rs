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
    /// Whether the key exists, or with `value` whether it holds a value of that name, of any type.
    fn reg_exists(&self, key: &str, value: Option<&str>) -> bool {
        self.reg_get(key, value.unwrap_or_default()).is_some()
    }
    /// Whether asking about `p` could leave the machine. Such a path is never queried.
    fn is_remote(&self, p: &str) -> bool {
        is_network_path(p)
    }
    fn font_exists(&self, family: &str) -> bool;
    fn env(&self, name: &str) -> Option<String>;
    /// `"desktop"`, `"prog32"`, `"sendto"`, ...
    fn known_folder(&self, name: &str) -> Option<String>;
    /// The full path of the program a command line names (`"pwsh.exe"`, `"wt"`), found the way
    /// Windows finds it: the `PATH` folders with the `PATHEXT` extensions, then the `App Paths`
    /// registry keys. Read only; `None` when nothing is found.
    fn which(&self, name: &str) -> Option<String>;
    /// The desktop wallpaper's image file (`SPI_GETDESKWALLPAPER`), or `None` when the desktop
    /// shows no image file (a solid colour). Read only; the editor's preview backdrop asks,
    /// the evaluator never does.
    fn desktop_wallpaper(&self) -> Option<String> {
        None
    }
}

/// True for a path that would leave the machine or open a device instead of a local file: UNC
/// shares (`\\host\share`, `//host/share`), device and pipe paths (`\\.\`), `\\?\UNC\` and
/// other `\\?\` forms, and NT paths (`\??\`). Querying one can block for the SMB timeout,
/// connect to a named pipe or send credentials, so nothing that reads the disk accepts it. The
/// only `\\?\` form allowed is a drive-letter path (`\\?\C:\...`).
pub fn is_network_path(p: &str) -> bool {
    let sep = |c: char| c == '\\' || c == '/';
    let mut chars = p.trim_start().chars();
    let (Some(a), Some(b)) = (chars.next(), chars.next()) else {
        return false;
    };
    if !sep(a) {
        return false;
    }
    let rest: String = chars.collect();
    if !sep(b) {
        // `\??\...` reaches the NT namespace directly, `\??\UNC\` included.
        return b == '?' && rest.starts_with("?") && rest[1..].starts_with(sep);
    }
    // `\\?\X:\...` is the only double-separator form that stays on a local drive.
    let mut r = rest.chars();
    let local = matches!(
        (r.next(), r.next(), r.next(), r.next(), r.next()),
        (Some('?'), Some(s), Some(d), Some(':'), Some(t))
            if sep(s) && d.is_ascii_alphabetic() && sep(t)
    );
    !local
}

/// A [`System`] that asks `inner` once per distinct query (method and arguments) and answers
/// repeats from memory. One preview build uses one, so a slow query costs once per build.
pub struct MemoSystem<'a> {
    inner: &'a dyn System,
    memo: RefCell<HashMap<(&'static str, String, String), Memo>>,
}

#[derive(Clone)]
enum Memo {
    Flag(bool),
    Bits(Option<u32>),
    Text(Option<String>),
    Value(Option<Value>),
}

impl<'a> MemoSystem<'a> {
    pub fn new(inner: &'a dyn System) -> Self {
        MemoSystem {
            inner,
            memo: RefCell::new(HashMap::new()),
        }
    }

    fn ask(&self, method: &'static str, a: &str, b: &str, f: impl FnOnce() -> Memo) -> Memo {
        let key = (method, a.to_string(), b.to_string());
        if let Some(hit) = self.memo.borrow().get(&key) {
            return hit.clone();
        }
        let answer = f();
        self.memo.borrow_mut().insert(key, answer.clone());
        answer
    }

    fn flag(&self, method: &'static str, a: &str, f: impl FnOnce() -> bool) -> bool {
        match self.ask(method, a, "", || Memo::Flag(f())) {
            Memo::Flag(b) => b,
            _ => false,
        }
    }

    fn text(
        &self,
        method: &'static str,
        a: &str,
        f: impl FnOnce() -> Option<String>,
    ) -> Option<String> {
        match self.ask(method, a, "", || Memo::Text(f())) {
            Memo::Text(t) => t,
            _ => None,
        }
    }
}

impl System for MemoSystem<'_> {
    fn path_exists(&self, p: &str) -> bool {
        self.flag("path_exists", p, || self.inner.path_exists(p))
    }
    fn is_dir(&self, p: &str) -> bool {
        self.flag("is_dir", p, || self.inner.is_dir(p))
    }
    fn attributes(&self, p: &str) -> Option<u32> {
        match self.ask("attributes", p, "", || Memo::Bits(self.inner.attributes(p))) {
            Memo::Bits(b) => b,
            _ => None,
        }
    }
    fn package_path(&self, name: &str) -> Option<String> {
        self.text("package_path", name, || self.inner.package_path(name))
    }
    fn reg_get(&self, key: &str, value: &str) -> Option<Value> {
        match self.ask("reg_get", key, value, || {
            Memo::Value(self.inner.reg_get(key, value))
        }) {
            Memo::Value(v) => v,
            _ => None,
        }
    }
    fn reg_exists(&self, key: &str, value: Option<&str>) -> bool {
        let (method, name) = match value {
            Some(v) => ("reg_value", v),
            None => ("reg_key", ""),
        };
        let ask = || Memo::Flag(self.inner.reg_exists(key, value));
        matches!(self.ask(method, key, name, ask), Memo::Flag(true))
    }
    fn is_remote(&self, p: &str) -> bool {
        self.inner.is_remote(p)
    }
    fn font_exists(&self, family: &str) -> bool {
        self.flag("font_exists", family, || self.inner.font_exists(family))
    }
    fn env(&self, name: &str) -> Option<String> {
        self.text("env", name, || self.inner.env(name))
    }
    fn known_folder(&self, name: &str) -> Option<String> {
        self.text("known_folder", name, || self.inner.known_folder(name))
    }
    fn which(&self, name: &str) -> Option<String> {
        self.text("which", name, || self.inner.which(name))
    }
    fn desktop_wallpaper(&self) -> Option<String> {
        self.text("desktop_wallpaper", "", || self.inner.desktop_wallpaper())
    }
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
    fn which(&self, _: &str) -> Option<String> {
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
    reg_keys: HashSet<String>,
    remote_drives: HashSet<char>,
    fonts: HashSet<String>,
    env: HashMap<String, String>,
    folders: HashMap<String, String>,
    programs: HashMap<String, String>,
    wallpaper: Option<String>,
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
        self.reg_keys.insert(key.to_lowercase());
        self.regs
            .insert((key.to_lowercase(), value.to_lowercase()), v);
        self
    }

    /// A key with no values.
    pub fn with_reg_key(mut self, key: &str) -> Self {
        self.reg_keys.insert(key.to_lowercase());
        self
    }

    /// The drive is a mapped network share.
    pub fn with_remote_drive(mut self, letter: char) -> Self {
        self.remote_drives.insert(letter.to_ascii_uppercase());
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

    /// `which(name)` answers `path`.
    pub fn with_program(mut self, name: &str, path: &str) -> Self {
        self.programs.insert(name.to_lowercase(), path.into());
        self
    }

    /// `desktop_wallpaper()` answers `path`.
    pub fn with_wallpaper(mut self, path: &str) -> Self {
        self.wallpaper = Some(path.into());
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
    fn reg_exists(&self, key: &str, value: Option<&str>) -> bool {
        self.record("reg_exists", &format!("{key}|{}", value.unwrap_or("(key)")));
        match value {
            Some(v) => self
                .regs
                .contains_key(&(key.to_lowercase(), v.to_lowercase())),
            None => self.reg_keys.contains(&key.to_lowercase()),
        }
    }
    fn is_remote(&self, p: &str) -> bool {
        let drive = p.chars().next().map(|c| c.to_ascii_uppercase());
        is_network_path(p) || drive.is_some_and(|d| self.remote_drives.contains(&d))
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
    fn which(&self, name: &str) -> Option<String> {
        self.record("which", name);
        self.programs.get(&name.to_lowercase()).cloned()
    }
    fn desktop_wallpaper(&self) -> Option<String> {
        self.record("desktop_wallpaper", "");
        self.wallpaper.clone()
    }
}
