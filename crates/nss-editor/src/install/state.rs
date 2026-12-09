//! What each install entry is right now: a link, a real file or folder, or absent.

use super::Install;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryState {
    Link { target: PathBuf, dir: bool },
    RealFile,
    RealDir,
    Missing,
}

/// The state of `path`, without following it: a dangling link is still a link.
pub fn entry_state(path: &Path) -> EntryState {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return EntryState::Missing;
    };
    let ft = meta.file_type();
    if ft.is_symlink()
        && let Ok(target) = std::fs::read_link(path)
    {
        #[cfg(windows)]
        let dir = std::os::windows::fs::FileTypeExt::is_symlink_dir(&ft);
        #[cfg(not(windows))]
        let dir = std::fs::metadata(path).is_ok_and(|m| m.is_dir());
        return EntryState::Link { target, dir };
    }
    if ft.is_dir() {
        EntryState::RealDir
    } else {
        EntryState::RealFile
    }
}

/// Names Apply never touches: Shell's own files, any program or library, and the editor's
/// and git's folders.
pub fn is_protected(name: &str) -> bool {
    let n = name.to_lowercase();
    matches!(
        n.as_str(),
        "shell.exe" | "shell.dll" | "license" | "readme.txt" | "shell.log" | ".nss-editor" | ".git"
    ) || n.ends_with(".exe")
        || n.ends_with(".dll")
}

/// The install entries a project owns: the four standard names, every other top-level entry
/// of the project, and every link in the install (even one the project lacks). Protected names
/// are never listed. Sorted, without duplicates (names compare case-insensitively).
pub fn managed_names(project_root: &Path, install: &Path) -> Vec<String> {
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    let mut add = |name: String| {
        if !is_protected(&name) {
            names.entry(name.to_lowercase()).or_insert(name);
        }
    };
    for n in ["shell.nss", "imports", "themes", "scripts"] {
        add(n.to_string());
    }
    if let Ok(rd) = std::fs::read_dir(project_root) {
        rd.flatten()
            .for_each(|e| add(e.file_name().to_string_lossy().into_owned()));
    }
    if let Ok(rd) = std::fs::read_dir(install) {
        for e in rd.flatten() {
            if matches!(entry_state(&e.path()), EntryState::Link { .. }) {
                add(e.file_name().to_string_lossy().into_owned());
            }
        }
    }
    names.into_values().collect()
}

/// The project Shell currently loads: the folder of the `config` override, else of the
/// target of the install's `shell.nss` link. None when neither says.
pub fn active_project(install: &Install) -> Option<PathBuf> {
    if let Some(file) = &install.config_override {
        return file.parent().map(Path::to_path_buf);
    }
    match entry_state(&install.dir.join("shell.nss")) {
        EntryState::Link { target, .. } => target.parent().map(Path::to_path_buf),
        _ => None,
    }
}
