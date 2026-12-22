//! The recovery copy: the texts with unsaved changes, written to the app's data folder shortly
//! after each edit and deleted once everything is saved or discarded. A crash, a power cut or
//! Windows signing the user out (which winit doesn't announce) leaves it behind, and the next
//! start offers it. It is only ever written between frames, when no edit is half done, and
//! never from a panic; so it can lack the last second of typing, but is never inconsistent.

use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::write_json;
use crate::workspace::Workspace;

/// How long after an edit the copy is written.
pub const DELAY: Duration = Duration::from_secs(1);
/// How long after a failed write it is tried again.
const RETRY: Duration = Duration::from_secs(30);

/// What a copy holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// Seconds since 1970.
    pub time: u64,
    /// The project folder.
    pub root: PathBuf,
    pub files: Vec<KeptFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptFile {
    pub path: PathBuf,
    pub text: String,
    /// What the file on disk held; `None` when it was gone.
    pub base: Option<String>,
}

/// This session's copy, `<data dir>\recovery\<session>.json`. While it exists the session holds
/// a lock on `<session>.lock`, which the system releases when the process ends, however it ends.
pub struct Recovery {
    dir: PathBuf,
    session: String,
    lock: Option<File>,
    /// The documents (and their versions) in the copy on disk.
    written: Vec<(PathBuf, u64)>,
    due: Option<Instant>,
}

impl Recovery {
    pub fn new(data_dir: &Path) -> Recovery {
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        Recovery {
            dir: data_dir.join("recovery"),
            session: format!("{}-{}", std::process::id(), started.as_nanos()),
            lock: None,
            written: Vec::new(),
            due: None,
        }
    }

    fn copy(&self) -> PathBuf {
        self.dir.join(format!("{}.json", self.session))
    }

    /// Whether a write is owed (the UI keeps repainting until `tick` does it).
    pub fn pending(&self) -> bool {
        self.due.is_some()
    }

    /// Call at the end of every frame: writes the copy `DELAY` after the unsaved texts first
    /// differ from it, and deletes it once there are none.
    pub fn tick(&mut self, ws: Option<&Workspace>, now: Instant) -> io::Result<()> {
        let dirty = dirty_versions(ws);
        if dirty.is_empty() {
            self.clear();
        } else if dirty == self.written {
            self.due = None;
        } else if now >= *self.due.get_or_insert(now + DELAY) {
            return self.write(ws, now);
        }
        Ok(())
    }

    /// Writes the copy of `ws`'s unsaved texts now.
    pub fn write(&mut self, ws: Option<&Workspace>, now: Instant) -> io::Result<()> {
        let result = self.try_write(ws);
        self.due = match result {
            Ok(()) => None,
            Err(_) => Some(now + RETRY),
        };
        result
    }

    fn try_write(&mut self, ws: Option<&Workspace>) -> io::Result<()> {
        let Some(ws) = ws else { return Ok(()) };
        // Locked first: a copy without its lock looks left behind.
        if self.lock.is_none() {
            std::fs::create_dir_all(&self.dir)?;
            let file = File::create(self.copy().with_extension("lock"))?;
            file.try_lock().map_err(io::Error::from)?;
            self.lock = Some(file);
        }
        let files = ws.dirty_files().into_iter().filter_map(|path| {
            let doc = ws.doc(&path)?;
            Some(KeptFile {
                text: doc.text().to_string(),
                base: doc.saved_text().map(str::to_string),
                path,
            })
        });
        let kept = Kept {
            time: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            root: ws.root().to_path_buf(),
            files: files.collect(),
        };
        write_json(&self.copy(), &kept)?;
        self.written = dirty_versions(Some(ws));
        Ok(())
    }

    /// Deletes this session's copy: nothing is unsaved, or the user chose to discard it.
    pub fn clear(&mut self) {
        self.due = None;
        self.written.clear();
        if self.lock.take().is_some() {
            discard(&self.copy());
        }
    }

    /// The copies of sessions that ended without saving or discarding, newest first, with the
    /// file each is in. One that belongs to a running editor is not left behind.
    pub fn left_behind(&self) -> Vec<(PathBuf, Kept)> {
        let entries = std::fs::read_dir(&self.dir).into_iter().flatten().flatten();
        let mut out: Vec<(PathBuf, Kept)> = entries
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json") && !is_in_use(p))
            .filter_map(|p| {
                let kept: Kept = serde_json::from_str(&std::fs::read_to_string(&p).ok()?).ok()?;
                (!kept.files.is_empty()).then_some((p, kept))
            })
            .collect();
        out.sort_by_key(|(_, kept)| std::cmp::Reverse(kept.time));
        out
    }
}

/// Deletes the copy in `file` and its lock.
pub fn discard(file: &Path) {
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_file(file.with_extension("lock"));
}

/// Whether a running editor holds the lock of the copy in `file`.
fn is_in_use(file: &Path) -> bool {
    File::open(file.with_extension("lock"))
        .is_ok_and(|lock| matches!(lock.try_lock(), Err(TryLockError::WouldBlock)))
}

fn dirty_versions(ws: Option<&Workspace>) -> Vec<(PathBuf, u64)> {
    let Some(ws) = ws else { return Vec::new() };
    ws.dirty_files()
        .into_iter()
        .filter_map(|p| ws.doc(&p).map(|d| d.version()).map(|v| (p, v)))
        .collect()
}
