//! File-system watching. One non-recursive watch per folder that holds a
//! project file, on the listed (not canonicalised) paths, so events come back
//! under project paths even through junctions.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

use notify::event::{ModifyKind, RenameMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};

use crate::workspace::{FsChange, Workspace};

/// The root plus the parent folder of every project file.
pub fn watch_dirs(ws: &Workspace) -> BTreeSet<PathBuf> {
    let mut dirs: BTreeSet<PathBuf> = ws
        .files()
        .filter_map(|f| f.parent().map(Path::to_path_buf))
        .collect();
    dirs.insert(ws.root().to_path_buf());
    dirs
}

pub struct Watcher {
    _watcher: RecommendedWatcher,
    rx: Receiver<FsChange>,
}

fn is_nss(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("nss"))
}

fn changes_of(event: Event) -> Vec<FsChange> {
    let mut p = event.paths.into_iter();
    let out = match event.kind {
        EventKind::Create(_) => p.map(FsChange::Created).collect(),
        EventKind::Remove(_) => p.map(FsChange::Removed).collect(),
        EventKind::Modify(ModifyKind::Name(RenameMode::From)) => p.map(FsChange::Removed).collect(),
        EventKind::Modify(ModifyKind::Name(RenameMode::To)) => p.map(FsChange::Created).collect(),
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
            let mut v: Vec<FsChange> = p.next().map(FsChange::Removed).into_iter().collect();
            v.extend(p.next().map(FsChange::Created));
            v
        }
        EventKind::Modify(_) => p.map(FsChange::Modified).collect(),
        _ => Vec::new(),
    };
    out.into_iter().filter(|c| is_nss(c.path())).collect()
}

impl Watcher {
    /// `wake` is called (from the watcher thread) for every relevant event, so
    /// the UI can request a repaint.
    pub fn new(
        dirs: &BTreeSet<PathBuf>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> notify::Result<Watcher> {
        let (tx, rx) = channel();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            let Ok(event) = res else { return };
            let changes = changes_of(event);
            if changes.is_empty() {
                return;
            }
            for c in changes {
                let _ = tx.send(c);
            }
            wake();
        })?;
        for d in dirs {
            // A folder that vanished since listing is simply not watched.
            let _ = watcher.watch(d, RecursiveMode::NonRecursive);
        }
        Ok(Watcher {
            _watcher: watcher,
            rx,
        })
    }

    /// Everything received since the last call, without duplicates, in order.
    pub fn poll(&self) -> Vec<FsChange> {
        let mut out: Vec<FsChange> = Vec::new();
        while let Ok(c) = self.rx.try_recv() {
            if !out.contains(&c) {
                out.push(c);
            }
        }
        out
    }
}
