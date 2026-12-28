//! What each install entry is right now: a link, a real file or folder, or absent.

use super::Install;
use super::plan::{links_to, wanted_link};
use crate::projects::same_folder;
use nss_model::links::leads_to_share;
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryState {
    Link { target: PathBuf, dir: bool },
    RealFile,
    RealDir,
    Missing,
}

/// As the user reads it: a link by its target, without the `\\?\` prefix `read_link` gives.
impl fmt::Display for EntryState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Link { target, .. } => write!(f, "→ {}", shown(target).display()),
            Self::RealFile => f.write_str("real file"),
            Self::RealDir => f.write_str("real folder"),
            Self::Missing => f.write_str("missing"),
        }
    }
}

/// `path` without the `\\?\` prefix `read_link` gives, for showing (`\\?\UNC\` stays).
pub(crate) fn shown(path: &Path) -> &Path {
    let s = path.as_os_str().to_str().unwrap_or("");
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => Path::new(rest),
        _ => path,
    }
}

/// The state of `path`, without following it: a dangling link is still a link.
pub fn entry_state(path: &Path) -> EntryState {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return EntryState::Missing;
    };
    let ft = meta.file_type();
    if ft.is_symlink() {
        // A link whose target can't be read (an unknown reparse tag) is still a link: Apply
        // must unlink it, never move it to a backup as if it were a real entry.
        let target = std::fs::read_link(path).unwrap_or_default();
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

/// Whether Apply may make an install entry of this name a link (a folder link when `dir`): a
/// file only when it is a `.nss` config, a folder unless it ends in `.local` (which would
/// redirect `shell.exe`'s DLLs). Never a protected name, nor one starting with `.` (a project's
/// tooling, like `.vscode` or `.github`, doesn't belong in the install). Other names
/// (`shell.exe.manifest`, `*.config`, a project's `README.md`) could change how Shell's
/// programs load.
pub fn is_linkable(name: &str, dir: bool) -> bool {
    let n = name.to_ascii_lowercase();
    !is_protected(name)
        && !n.starts_with('.')
        && if dir {
            !n.ends_with(".local")
        } else {
            n.ends_with(".nss")
        }
}

/// The files beside a config that it can use, by their endings: pictures and scripts.
const BESIDE_CONFIG: [&str; 11] = [
    ".ico", ".png", ".svg", ".jpg", ".jpeg", ".bmp", ".ps1", ".cmd", ".bat", ".vbs", ".js",
];

/// Whether an entry of the install of this name is of the config: what Apply would link, and what
/// it leaves there that the config can use. The rest is Shell's own.
pub fn is_of_config(name: &str, dir: bool) -> bool {
    let n = name.to_ascii_lowercase();
    let beside = !dir && !n.starts_with('.') && BESIDE_CONFIG.iter().any(|end| n.ends_with(end));
    is_linkable(name, dir) || beside
}

/// The folder with the config Shell loads now: the install, unless its `config` names another one.
/// The links in it are not followed.
pub fn config_dir(install: &Install) -> &Path {
    let elsewhere = install.config_override.as_deref();
    elsewhere.and_then(Path::parent).unwrap_or(&install.dir)
}

/// Whether the install's entry `name` is a link that the app may make (see [`is_linkable`]). One
/// that isn't is never removed: "Switch back" could not put it back.
pub fn can_be_made_again(name: &str, state: &EntryState) -> bool {
    matches!(state, EntryState::Link { dir, .. } if is_linkable(name, *dir))
}

/// Whether Apply may link the project's entry `e` (see [`is_linkable`]). One that is a link to
/// another machine is not followed to see what it is, and not linked.
fn is_linkable_entry(project_root: &Path, e: &std::fs::DirEntry) -> bool {
    let path = e.path();
    let is_link = e.file_type().is_ok_and(|t| t.is_symlink());
    if is_link && leads_to_share(Some(project_root), &path) {
        return false;
    }
    let dir = std::fs::metadata(&path).is_ok_and(|m| m.is_dir());
    is_linkable(&e.file_name().to_string_lossy(), dir)
}

/// The install entries a project owns: the four standard names, every other linkable
/// top-level entry of the project (see [`is_linkable`]), and every link in the install (even
/// one the project lacks). Protected names are never listed. Sorted, without duplicates (names
/// compare case-insensitively).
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
        for e in rd.flatten() {
            if is_linkable_entry(project_root, &e) {
                add(e.file_name().to_string_lossy().into_owned());
            }
        }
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

/// The project's top-level entries Apply never links (see [`is_linkable`]), sorted: a config
/// that uses one through `@app.dir` works in the project but not from the install. Dot-names
/// (tooling) are left out.
pub fn unlinkable_entries(project_root: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(project_root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (!name.starts_with('.') && !is_linkable_entry(project_root, &e)).then_some(name)
        })
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

/// The project Shell currently loads: the folder of the `config` override, else of the
/// target of the install's `shell.nss` link. None when neither says.
pub fn active_project(install: &Install) -> Option<PathBuf> {
    active_with(install, &entry_state)
}

fn active_with(install: &Install, state: &dyn Fn(&Path) -> EntryState) -> Option<PathBuf> {
    if let Some(file) = &install.config_override {
        return file.parent().map(Path::to_path_buf);
    }
    match state(&install.dir.join("shell.nss")) {
        EntryState::Link { target, .. } => project_of(&install.dir, &target),
        _ => None,
    }
}

/// How a project relates to what Shell loads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Live {
    /// There is no project, or no Shell install was found.
    #[default]
    Unknown,
    /// Shell loads something else.
    No,
    /// Shell loads it. `unlinked`: the entries Apply would still link.
    Yes { unlinked: Vec<String> },
}

pub fn live(install: Option<&Install>, project_root: Option<&Path>) -> Live {
    live_with(install, project_root, &entry_state)
}

/// [`live`], with `state` telling what each entry of the install is.
pub fn live_with(
    install: Option<&Install>,
    project_root: Option<&Path>,
    state: &dyn Fn(&Path) -> EntryState,
) -> Live {
    let (Some(install), Some(root)) = (install, project_root) else {
        return Live::Unknown;
    };
    // Shell's own folder with its own files: there is nothing to link.
    if install.config_override.is_none()
        && state(&install.dir.join("shell.nss")) == EntryState::RealFile
        && same_folder(&install.dir, root)
    {
        return Live::Yes {
            unlinked: Vec::new(),
        };
    }
    if !active_with(install, state).is_some_and(|active| same_folder(&active, root)) {
        return Live::No;
    }
    let mut unlinked = Vec::new();
    // With an override Shell reads the project itself, not through the links.
    if install.config_override.is_none() {
        unlinked = managed_names(root, &install.dir);
        unlinked.retain(|name| {
            wanted_link(root, name).is_some_and(|(target, dir)| {
                !links_to(&install.dir, &state(&install.dir.join(name)), &target, dir)
            })
        });
    }
    Live::Yes { unlinked }
}

/// The folder of the file a link at `link_dir` points to. `read_link` returns a relative
/// target as stored, relative to the folder holding the link.
fn project_of(link_dir: &Path, target: &Path) -> Option<PathBuf> {
    link_dir
        .join(target)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn verbatim_prefixes_are_not_shown() {
        assert_eq!(shown(Path::new(r"\\?\C:\p")), Path::new(r"C:\p"));
        assert_eq!(shown(Path::new(r"C:\p")), Path::new(r"C:\p"));
        assert_eq!(
            shown(Path::new(r"\\?\UNC\srv\share")),
            Path::new(r"\\?\UNC\srv\share")
        );
    }

    #[test]
    fn relative_link_targets_resolve_against_the_install() {
        let inst = Path::new(r"C:\inst");
        assert_eq!(
            project_of(inst, Path::new(r"..\proj\shell.nss")),
            Some(PathBuf::from(r"C:\inst\..\proj"))
        );
        // A bare name lives next to the link.
        assert_eq!(
            project_of(inst, Path::new("shell.nss")),
            Some(PathBuf::from(r"C:\inst"))
        );
        // An absolute target is taken as is.
        assert_eq!(
            project_of(inst, Path::new(r"D:\p\shell.nss")),
            Some(PathBuf::from(r"D:\p"))
        );
    }
}
