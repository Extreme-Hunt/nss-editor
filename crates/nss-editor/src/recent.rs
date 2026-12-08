//! The recent-projects list, persisted as JSON in the app's config folder.

use std::io;
use std::path::{Path, PathBuf};

const MAX_RECENT: usize = 10;
const FILE_NAME: &str = "recent.json";

/// `%APPDATA%\nss-editor`, or None when `%APPDATA%` is unset.
pub fn config_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("nss-editor"))
}

/// The saved list, most recent first. A missing or corrupt file is an empty list.
pub fn load_recent(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string(dir.join(FILE_NAME))
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<PathBuf>>(&s).ok())
        .unwrap_or_default()
}

fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}

/// Moves `project` to the front (deduplicated case-insensitively), keeps at
/// most 10 entries, saves, and returns the new list.
pub fn push_recent(dir: &Path, project: &Path) -> io::Result<Vec<PathBuf>> {
    let mut list = load_recent(dir);
    list.retain(|p| !same(p, project));
    list.insert(0, project.to_path_buf());
    list.truncate(MAX_RECENT);
    std::fs::create_dir_all(dir)?;
    let json = serde_json::to_string_pretty(&list).map_err(io::Error::other)?;
    std::fs::write(dir.join(FILE_NAME), json)?;
    Ok(list)
}
