//! The link history: the install's link targets as they were before each Apply, newest last,
//! in `link-history.json`, so Switch back can restore any of them.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

const FILE: &str = "link-history.json";
const KEEP: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkSet {
    pub time: String,
    pub install_dir: PathBuf,
    /// Each entry's link target, or None when it was not a link.
    pub links: BTreeMap<String, Option<PathBuf>>,
}

/// Every recorded set, oldest first. Missing or unreadable history reads as empty.
pub fn load(dir: &Path) -> Vec<LinkSet> {
    read(dir).ok().flatten().unwrap_or_default()
}

/// Ok(None) when there is no history file; Err when it exists but cannot be read as history.
fn read(dir: &Path) -> Result<Option<Vec<LinkSet>>, ()> {
    match std::fs::read_to_string(dir.join(FILE)) {
        Ok(text) => serde_json::from_str(&text).map(Some).map_err(|_| ()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(()),
    }
}

/// Appends `set`, keeping the newest 50. An unreadable history file is first moved to
/// `link-history.json.bad` (or `.bad.1`, ... : never onto an earlier one), so it is never
/// overwritten.
pub fn record(dir: &Path, set: LinkSet) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut sets = match read(dir) {
        Ok(sets) => sets.unwrap_or_default(),
        Err(()) => {
            move_aside(dir)?;
            Vec::new()
        }
    };
    sets.push(set);
    let excess = sets.len().saturating_sub(KEEP);
    sets.drain(..excess);
    let json = serde_json::to_string_pretty(&sets).map_err(io::Error::other)?;
    // Written next to the file, then renamed over it, so a crash never leaves half a file.
    let tmp = dir.join(format!("{FILE}.tmp"));
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, dir.join(FILE))
}

fn move_aside(dir: &Path) -> io::Result<()> {
    let backup = (0..1000)
        .map(|n| match n {
            0 => format!("{FILE}.bad"),
            n => format!("{FILE}.bad.{n}"),
        })
        .find(|name| std::fs::symlink_metadata(dir.join(name)).is_err())
        .ok_or_else(|| io::Error::other(format!("too many {FILE} backups")))?;
    std::fs::rename(dir.join(FILE), dir.join(backup))
}
