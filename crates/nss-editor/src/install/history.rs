//! The link history: the install's entries as they were before each Apply (link targets, and
//! where real entries were moved), newest last, in `link-history.json`, so Switch back can
//! restore any of them.

use super::plan::{absolute_target, is_timestamp, same_dir};
use super::{Action, EntryState, Expect, RelinkPlan, Step, entry_state, is_linkable, timestamp};
use nss_model::links::is_elsewhere;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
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
    /// Those of them that were links to a folder. None in sets recorded before this was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folders: Option<BTreeSet<String>>,
    /// The entries that were real files or folders, each with the name of the folder in
    /// `backups` this run moves it to (None when it stays). None in sets recorded before this
    /// was kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub real: Option<BTreeMap<String, Option<String>>>,
}

impl LinkSet {
    /// What `plan` found (its `Expect`s): the set recorded before running it.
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
            folders: Some(
                plan.steps
                    .iter()
                    .filter(|s| {
                        let now = entry_state(&plan.install_dir.join(&s.name));
                        matches!(now, EntryState::Link { dir: true, .. })
                    })
                    .map(|s| s.name.clone())
                    .collect(),
            ),
            real: Some(
                plan.steps
                    .iter()
                    .filter(|s| matches!(s.expect, Expect::RealFile | Expect::RealDir))
                    .map(|s| {
                        let moves = matches!(s.action, Action::Link { .. });
                        let backup = plan.backup_dir.file_name().filter(|_| moves);
                        (
                            s.name.clone(),
                            backup.map(|b| b.to_string_lossy().into_owned()),
                        )
                    })
                    .collect(),
            ),
        }
    }

    /// Whether the link `name` was one to a folder. Where the set doesn't say, by its name: a link
    /// to a file is always to a `.nss`.
    pub(super) fn is_folder(&self, name: &str) -> bool {
        match &self.folders {
            Some(folders) => folders.contains(name),
            None => is_linkable(name, true) && !is_linkable(name, false),
        }
    }

    /// Whether this set recorded every link that `plan` makes, in the same install.
    pub(super) fn has_links_of(&self, plan: &RelinkPlan) -> bool {
        let inst = &plan.install_dir;
        let recorded = |s: &Step| match &s.action {
            Action::Link { target, .. } => {
                let was = self.links.get(&s.name).and_then(Option::as_ref);
                was.is_some_and(|was| absolute_target(inst, was) == *target)
            }
            _ => true,
        };
        plan.steps.iter().all(recorded)
            // The file is the user's: an install folder it names is only looked at when it is here.
            && !is_elsewhere(&self.install_dir)
            && same_dir(&self.install_dir, inst)
    }

    /// The backup of `name`, an entry this set recorded as real: the name of the folder in
    /// `data_dir\backups` and whether the entry is a folder. A run that was cancelled, or a real
    /// entry that was put back since, leaves it to a later run to move it, so the first folder
    /// from the recorded one on (their names are times) that holds it counts. A set that
    /// doesn't say what was real only has the backup of its own run.
    pub(crate) fn backup_of(&self, name: &str, data_dir: &Path) -> Option<(String, bool)> {
        let backups = data_dir.join("backups");
        let holds = |folder: &str| match entry_state(&backups.join(folder).join(name)) {
            EntryState::RealFile => Some((folder.to_string(), false)),
            EntryState::RealDir => Some((folder.to_string(), true)),
            _ => None,
        };
        let Some(real) = &self.real else {
            return holds(&self.time);
        };
        let first = real.get(name)?.as_ref().unwrap_or(&self.time);
        let mut folders: Vec<String> = std::fs::read_dir(&backups)
            .ok()?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|f| is_timestamp(f) && f >= first)
            .collect();
        folders.sort();
        folders.iter().find_map(|f| holds(f))
    }

    /// Whether `other` recorded the same install in the same state.
    fn same_state(&self, other: &LinkSet) -> bool {
        let real = |s: &LinkSet| -> Option<Vec<String>> {
            Some(s.real.as_ref()?.keys().cloned().collect())
        };
        self.install_dir == other.install_dir
            && self.links == other.links
            && real(self) == real(other)
    }

    /// Whether the run this set was recorded for left something in its own backup folder.
    fn has_backup(&self, data_dir: &Path) -> bool {
        self.real.iter().flatten().any(|(name, backup)| {
            backup.as_ref().is_some_and(|b| {
                let moved = data_dir.join("backups").join(b).join(name);
                entry_state(&moved) != EntryState::Missing
            })
        })
    }
}

/// The history file in the data folder `dir`.
pub fn path(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// Every recorded set, oldest first. A missing file is no history; a file that is damaged is
/// an error of kind `InvalidData`, and one that cannot be opened (in use, say) of another kind.
pub fn load(dir: &Path) -> io::Result<Vec<LinkSet>> {
    match std::fs::read_to_string(path(dir)) {
        Ok(text) => parse(&text),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

pub(super) fn parse(text: &str) -> io::Result<Vec<LinkSet>> {
    serde_json::from_str(text)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("it is damaged: {e}")))
}

/// Appends `set`, keeping the newest 50, and `restoring`, the set that is about to be put back: the
/// helper looks it up. When the install's newest set recorded the same state
/// and its run moved nothing (it was cancelled or refused), `set` replaces it, so retries don't
/// push older sets out. A damaged history file is first moved to `link-history.json.bad` (or
/// `.bad.1`, ... : never onto an earlier one), so it is never overwritten; its new path is
/// returned. A file that cannot be read is left alone, and nothing is recorded.
pub fn record(
    dir: &Path,
    set: LinkSet,
    restoring: Option<&LinkSet>,
) -> io::Result<Option<PathBuf>> {
    std::fs::create_dir_all(dir)?;
    let (mut sets, moved) = match load(dir) {
        Ok(sets) => (sets, None),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => (Vec::new(), Some(move_aside(dir)?)),
        Err(e) => return Err(e),
    };
    if let Some(i) = sets.iter().rposition(|s| s.install_dir == set.install_dir)
        && sets[i].same_state(&set)
        && !sets[i].has_backup(dir)
    {
        sets.remove(i);
    }
    sets.push(set);
    while sets.len() > KEEP {
        let oldest = sets.iter().position(|s| Some(s) != restoring);
        sets.remove(oldest.unwrap_or(0));
    }
    let json = serde_json::to_string_pretty(&sets).map_err(io::Error::other)?;
    // Written next to the file and flushed to disk, then renamed over it, so neither a crash nor
    // a power loss leaves half a file.
    let tmp = dir.join(format!("{FILE}.tmp"));
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(json.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&tmp, path(dir))?;
    Ok(moved)
}

fn move_aside(dir: &Path) -> io::Result<PathBuf> {
    let backup = (0..1000)
        .map(|n| match n {
            0 => format!("{FILE}.bad"),
            n => format!("{FILE}.bad.{n}"),
        })
        .find(|name| std::fs::symlink_metadata(dir.join(name)).is_err())
        .ok_or_else(|| io::Error::other(format!("too many {FILE} backups")))?;
    let to = dir.join(backup);
    std::fs::rename(path(dir), &to)?;
    Ok(to)
}
