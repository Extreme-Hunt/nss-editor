//! The recovery copy: the texts with unsaved changes, written to the app's data folder shortly
//! after each edit and deleted once everything is saved or discarded. A crash, a power cut or
//! Windows signing the user out (which winit doesn't announce) leaves it behind, and the next
//! start offers it. It is only ever written between frames, when no edit is half done, and
//! never from a panic; so it can lack the last second of typing, but is never inconsistent.

use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nss_model::files::{move_aside, remove_stale_temps};
use nss_model::project::Encoding;
use serde::{Deserialize, Serialize};

use crate::config::{read_json, write_json};
use crate::workspace::Workspace;

/// How long after an edit the copy is written.
pub const DELAY: Duration = Duration::from_secs(1);
/// How long after a failed write it is tried again.
const RETRY: Duration = Duration::from_secs(30);

/// How long a damaged copy stays: someone may still get a text out of it by hand.
const KEEP_DAMAGED: Duration = Duration::from_secs(30 * 24 * 3600);
/// How old a file nobody uses must be to count as left over: another editor may be about to use it.
const LEFT_OVER: Duration = Duration::from_secs(24 * 3600);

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
    /// For a file that is gone by then. Earlier versions kept none.
    #[serde(with = "EncodingDef", default = "utf8")]
    pub encoding: Encoding,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Encoding")]
enum EncodingDef {
    Utf8,
    Utf8Bom,
    Utf16LeBom,
}

fn utf8() -> Encoding {
    Encoding::Utf8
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
                encoding: doc.encoding(),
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
    /// file each is in, and what is to be said of those that can't be read. One that belongs to a
    /// running editor is not left behind.
    pub fn left_behind(&self) -> (Vec<(PathBuf, Kept)>, Vec<String>) {
        let (mut out, mut unreadable) = (Vec::new(), Vec::new());
        for file in files_in(&self.dir, "json").filter(|p| !is_in_use(p)) {
            match read_json::<Kept>(&file) {
                Ok(Some(kept)) if !kept.files.is_empty() => out.push((file, kept)),
                Ok(_) => {}
                Err(e) => unreadable.push(format!(
                    "Unsaved changes of an earlier session can't be read: {e}. They are in {}",
                    set_aside(&file, &e).display()
                )),
            }
        }
        out.sort_by_key(|(_, kept)| std::cmp::Reverse(kept.time));
        (out, unreadable)
    }

    /// Deletes what ended sessions left and nobody needs: locks without a copy, half-written
    /// files, and damaged copies after a month.
    pub fn tidy(&self) {
        remove_stale_temps(&self.dir);
        // An earlier version named them so.
        for file in files_in(&self.dir, "tmp") {
            remove_older(&file, LEFT_OVER);
        }
        for lock in files_in(&self.dir, "lock") {
            if !lock.with_extension("json").exists() && !is_in_use(&lock) {
                remove_older(&lock, LEFT_OVER);
            }
        }
        for file in std::fs::read_dir(&self.dir).into_iter().flatten().flatten() {
            if file.file_name().to_string_lossy().contains(".json.bad") {
                remove_older(&file.path(), KEEP_DAMAGED);
            }
        }
    }
}

/// Where the copy in `file` is from now on: a damaged one gets another name, so that it is only
/// spoken of once.
fn set_aside(file: &Path, why: &io::Error) -> PathBuf {
    if why.kind() != io::ErrorKind::InvalidData {
        return file.to_path_buf();
    }
    let _ = std::fs::remove_file(file.with_extension("lock"));
    let Ok(kept) = move_aside(file) else {
        return file.to_path_buf();
    };
    // The time it is kept counts from now.
    let _ = File::options()
        .write(true)
        .open(&kept)
        .and_then(|f| f.set_modified(SystemTime::now()));
    kept
}

/// The files with the extension `extension` in `dir`.
fn files_in(dir: &Path, extension: &str) -> impl Iterator<Item = PathBuf> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let paths = entries.map(|e| e.path());
    paths.filter(move |p| p.extension().is_some_and(|e| e == extension))
}

/// Deletes the plans of Apply in the data folder that nobody waits for any more. One is deleted
/// after it ran; a crash meanwhile leaves it.
pub fn remove_old_plans(data_dir: &Path) {
    for file in files_in(&data_dir.join("plans"), "json") {
        remove_older(&file, LEFT_OVER);
    }
}

/// Deletes `file` when it was last written longer than `age` ago.
fn remove_older(file: &Path, age: Duration) {
    let written = std::fs::metadata(file).and_then(|m| m.modified());
    if written.is_ok_and(|at| at.elapsed().is_ok_and(|e| e > age)) {
        let _ = std::fs::remove_file(file);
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
