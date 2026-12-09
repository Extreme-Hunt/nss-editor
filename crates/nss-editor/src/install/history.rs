//! The link history: the install's link targets as they were before each Apply, newest last,
//! in `link-history.json`, so Switch back can restore any of them.

use super::{Expect, RelinkPlan, timestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const FILE: &str = "link-history.json";
const KEEP: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkSet {
    pub time: String,
    pub install_dir: PathBuf,
    /// Each entry's link target, or None when it was not a link.
    pub links: BTreeMap<String, Option<PathBuf>>,
}

impl LinkSet {
    /// The links `plan` found (its `Expect`s): the set recorded before running it.
    pub fn before(plan: &RelinkPlan, now: SystemTime) -> LinkSet {
        LinkSet {
            time: timestamp(now),
            install_dir: plan.install_dir.clone(),
            links: plan
                .steps
                .iter()
                .map(|s| {
                    let target = match &s.expect {
                        Expect::Link(t) => Some(t.clone()),
                        _ => None,
                    };
                    (s.name.clone(), target)
                })
                .collect(),
        }
    }
}

enum Read {
    Sets(Vec<LinkSet>),
    /// The file exists but is not history.
    Malformed,
}

/// Every recorded set, oldest first. Missing, unreadable or malformed history reads as empty.
pub fn load(dir: &Path) -> Vec<LinkSet> {
    match read(dir) {
        Ok(Read::Sets(sets)) => sets,
        _ => Vec::new(),
    }
}

/// A missing file is no history; a file that cannot be opened (in use, say) is an error.
fn read(dir: &Path) -> io::Result<Read> {
    match std::fs::read_to_string(dir.join(FILE)) {
        Ok(text) => Ok(serde_json::from_str(&text).map_or(Read::Malformed, Read::Sets)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Read::Sets(Vec::new())),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Ok(Read::Malformed),
        Err(e) => Err(e),
    }
}

/// Appends `set`, keeping the newest 50. A malformed history file is first moved to
/// `link-history.json.bad` (or `.bad.1`, ... : never onto an earlier one), so it is never
/// overwritten. A file that cannot be read is left alone, and nothing is recorded.
pub fn record(dir: &Path, set: LinkSet) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut sets = match read(dir)? {
        Read::Sets(sets) => sets,
        Read::Malformed => {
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
