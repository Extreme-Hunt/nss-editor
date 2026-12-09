//! Finding the install folder. Read only: the registry is read through [`RegRead`], so tests
//! use [`FakeReg`] and never the machine's registry.

use crate::config::Settings;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const CLSID_KEY: &str = r"CLSID\{BAE3934B-8A6A-4BFB-81BD-3FC599A1BAF1}\InprocServer32";
/// The same registration under HKLM only. HKCR merges the user's `Software\Classes` over it, so
/// the elevated helper must not read HKCR.
const CLSID_KEY_HKLM: &str =
    r"SOFTWARE\Classes\CLSID\{BAE3934B-8A6A-4BFB-81BD-3FC599A1BAF1}\InprocServer32";
const SHELL_KEY_HKCU: &str = r"Software\Nilesoft\Shell";
const SHELL_KEY_HKLM: &str = r"SOFTWARE\Nilesoft\Shell";
const DEFAULT_DIR: &str = r"C:\Program Files\Nilesoft Shell";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RegRoot {
    Hkcr,
    Hkcu,
    Hklm,
}

/// How the install folder was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoundBy {
    Registry,
    Default,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Install {
    pub dir: PathBuf,
    pub found_by: FoundBy,
    /// The `config` registry value: the file Shell loads instead of `shell.nss`.
    pub config_override: Option<PathBuf>,
}

/// Reads string values from the registry. An empty `value` is the key's default value.
pub trait RegRead {
    fn string(&self, root: RegRoot, key: &str, value: &str) -> Option<String>;
}

/// The machine's registry, through the evaluator's read-only `reg_get`.
#[cfg(windows)]
pub struct RealReg;

#[cfg(windows)]
impl RegRead for RealReg {
    fn string(&self, root: RegRoot, key: &str, value: &str) -> Option<String> {
        use nss_eval::{System, Value};
        let hive = match root {
            RegRoot::Hkcr => "HKCR",
            RegRoot::Hkcu => "HKCU",
            RegRoot::Hklm => "HKLM",
        };
        match crate::real_system::RealSystem.reg_get(&format!(r"{hive}\{key}"), value)? {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }
}

/// A registry held in memory, for tests. Keys and value names compare case-insensitively.
#[derive(Default)]
pub struct FakeReg(HashMap<(RegRoot, String, String), String>);

impl FakeReg {
    pub fn set(&mut self, root: RegRoot, key: &str, value: &str, data: &str) {
        self.0.insert(
            (root, key.to_lowercase(), value.to_lowercase()),
            data.to_string(),
        );
    }
}

impl RegRead for FakeReg {
    fn string(&self, root: RegRoot, key: &str, value: &str) -> Option<String> {
        self.0
            .get(&(root, key.to_lowercase(), value.to_lowercase()))
            .cloned()
    }
}

fn is_install(dir: &Path) -> bool {
    dir.join("shell.dll").is_file()
}

fn config_override(reg: &dyn RegRead) -> Option<PathBuf> {
    [
        (RegRoot::Hkcu, SHELL_KEY_HKCU),
        (RegRoot::Hklm, SHELL_KEY_HKLM),
    ]
    .into_iter()
    .find_map(|(root, key)| reg.string(root, key, "config").filter(|s| !s.is_empty()))
    .map(PathBuf::from)
    .filter(|p| p.is_absolute())
}

/// The install folder: the manual setting, then the registered `shell.dll`'s folder, then the
/// default location. A folder counts only when it holds `shell.dll`.
pub fn detect(settings: &Settings, reg: &dyn RegRead) -> Option<Install> {
    detect_in(settings, reg, Path::new(DEFAULT_DIR))
}

/// [`detect`] with the default location given, so tests never depend on the machine's.
/// Only absolute folders count: a relative one would depend on the working directory.
pub fn detect_in(settings: &Settings, reg: &dyn RegRead, default_dir: &Path) -> Option<Install> {
    let registered = reg.string(RegRoot::Hkcr, CLSID_KEY, "");
    find(settings.install_dir.clone(), registered, reg, default_dir)
}

/// The install as the elevated `--relink` helper finds it: the `shell.dll` registered under
/// HKLM only (never HKCR or HKCU, which a user-level program can write), then the default
/// location. No settings are read: the user can write those too.
pub fn detect_for_helper(reg: &dyn RegRead) -> Option<Install> {
    detect_for_helper_in(reg, Path::new(DEFAULT_DIR))
}

/// [`detect_for_helper`] with the default location given, for tests.
pub fn detect_for_helper_in(reg: &dyn RegRead, default_dir: &Path) -> Option<Install> {
    let registered = reg.string(RegRoot::Hklm, CLSID_KEY_HKLM, "");
    find(None, registered, reg, default_dir)
}

/// The first absolute candidate holding `shell.dll`: `manual`, the registered dll's folder,
/// then `default_dir`.
fn find(
    manual: Option<PathBuf>,
    registered_dll: Option<String>,
    reg: &dyn RegRead,
    default_dir: &Path,
) -> Option<Install> {
    let registered = registered_dll.and_then(|dll| Path::new(&dll).parent().map(Path::to_path_buf));
    let (dir, found_by) = [
        (manual, FoundBy::Manual),
        (registered, FoundBy::Registry),
        (Some(default_dir.to_path_buf()), FoundBy::Default),
    ]
    .into_iter()
    .filter_map(|(dir, by)| Some((dir?, by)))
    .find(|(dir, _)| dir.is_absolute() && is_install(dir))?;
    Some(Install {
        dir,
        found_by,
        config_override: config_override(reg),
    })
}
