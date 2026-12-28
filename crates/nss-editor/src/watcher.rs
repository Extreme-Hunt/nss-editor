//! File-system watching: the project folder with everything in it, each linked folder (Windows
//! doesn't report changes behind a link), and the folder each linked file really is in. The
//! folders are watched under their listed (not canonicalised) paths, so events come back under
//! project paths; events for a linked file's target are mapped to the link.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use notify::event::{ModifyKind, RenameMode};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher as _};
use nss_model::links::{Known, leads_to_share};
use nss_model::project::key_of;

use crate::workspace::FsChange;

/// More changes at once than that are not told one by one, which would hold up the window: then all
/// files are to be looked at.
const AT_ONCE: usize = 20;

/// What to watch for a project.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WatchDirs {
    root: PathBuf,
    /// When the root was made; `None` when it isn't there. A watch stays with the folder it was set up
    /// for, also after that got another name.
    made: Option<Option<SystemTime>>,
    /// Folders watched with everything below them: the root and the linked ones.
    trees: BTreeSet<PathBuf>,
    /// The folders linked files are in, watched for those files only.
    folders: BTreeSet<PathBuf>,
    /// Real path (as a key) → the project files that link to it.
    links: BTreeMap<OsString, BTreeSet<PathBuf>>,
}

impl WatchDirs {
    /// The folders for the project in `root` with `files`. A file link that leads nowhere at the
    /// moment keeps the target it had in `before`, so the target is noticed when it comes back.
    pub fn of(root: &Path, files: &[PathBuf], before: &WatchDirs) -> WatchDirs {
        let mut out = WatchDirs {
            trees: BTreeSet::from([root.to_path_buf()]),
            root: root.to_path_buf(),
            made: root.metadata().ok().map(|m| m.created().ok()),
            ..WatchDirs::default()
        };
        let mut checked = BTreeSet::new();
        let mut known = Known::default();
        // Any may have become a link to another machine since it was read.
        let mut is_here = |f: &Path| !known.during(|| leads_to_share(Some(root), f));
        let files: Vec<&PathBuf> = files.iter().filter(|f| is_here(f)).collect();
        for file in files {
            for dir in file.ancestors().skip(1).take_while(|d| *d != out.root) {
                if checked.insert(dir.to_path_buf()) && link_target(dir).is_some() {
                    out.trees.insert(dir.to_path_buf());
                }
            }
            if let Some(real) = link_target(file) {
                out.add_link(&real, file);
            }
        }
        for (real, files) in &before.links {
            for file in files.iter().filter(|f| is_here(f) && is_dangling(f)) {
                out.add_link(Path::new(real), file);
            }
        }
        out
    }

    fn add_link(&mut self, real: &Path, file: &Path) {
        if let Some(dir) = real.parent() {
            self.folders.insert(PathBuf::from(key_of(dir)));
        }
        let files = self.links.entry(key_of(real)).or_default();
        files.insert(file.to_path_buf());
    }

    fn all(&self) -> impl Iterator<Item = (&PathBuf, RecursiveMode)> {
        let trees = self.trees.iter().map(|d| (d, RecursiveMode::Recursive));
        trees.chain(
            self.folders
                .iter()
                .map(|d| (d, RecursiveMode::NonRecursive)),
        )
    }

    /// Whether `path` is in a folder of the project that belongs to tooling.
    fn is_tooling(&self, path: &Path) -> bool {
        path.strip_prefix(&self.root).is_ok_and(|rel| {
            rel.iter().any(|c| {
                [".git", ".nss-editor"]
                    .iter()
                    .any(|t| c.eq_ignore_ascii_case(t))
            })
        })
    }
}

/// Where `path` really is, when `path` itself is a link.
fn link_target(path: &Path) -> Option<PathBuf> {
    let real = std::fs::canonicalize(path).ok()?;
    let here = std::fs::canonicalize(path.parent()?).ok()?;
    (key_of(&real) != key_of(&here.join(path.file_name()?))).then_some(real)
}

fn is_dangling(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) && !path.exists()
}

/// The changes nobody has asked for yet: never many, however long that takes.
#[derive(Default)]
struct Pending(Vec<FsChange>);

impl Pending {
    fn add(&mut self, change: FsChange) {
        if self.0 == [FsChange::Rescan] || self.0.contains(&change) {
            return;
        }
        // A look at everything finds the others, too.
        if change == FsChange::Rescan || self.0.len() == AT_ONCE {
            self.0.clear();
            self.0.push(FsChange::Rescan);
        } else {
            self.0.push(change);
        }
    }
}

pub struct Watcher {
    _watcher: RecommendedWatcher,
    pending: Arc<Mutex<Pending>>,
    failed: Vec<(PathBuf, notify::Error)>,
}

fn is_nss(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("nss"))
}

/// The changes an event stands for, under project paths.
fn changes_of(event: Event, dirs: &WatchDirs) -> Vec<FsChange> {
    use FsChange::{Created, Modified, Removed};
    // Windows lost events (too many at once): anything may have changed.
    if event.need_rescan() {
        return vec![FsChange::Rescan];
    }
    let mut kinds: Vec<fn(PathBuf) -> FsChange> = match event.kind {
        EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(RenameMode::To)) => vec![Created],
        EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
            vec![Removed]
        }
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => vec![Removed, Created],
        EventKind::Modify(_) => vec![Modified],
        _ => return Vec::new(),
    };
    let last = kinds[kinds.len() - 1];
    kinds.resize(event.paths.len().max(kinds.len()), last);
    let mut out = Vec::new();
    for (path, change) in event.paths.into_iter().zip(kinds) {
        let named = !matches!(change(PathBuf::new()), Modified(_));
        // A watched folder itself: its watch is dead.
        if named && dirs.all().any(|(d, _)| key_of(d) == key_of(&path)) {
            out.push(FsChange::Rescan);
            continue;
        }
        for file in dirs.links.get(&key_of(&path)).into_iter().flatten() {
            out.push(change(file.clone()));
        }
        if !dirs.trees.iter().any(|d| path.starts_with(d)) || dirs.is_tooling(&path) {
            continue;
        }
        if is_nss(&path) {
            out.push(change(path));
        } else if named {
            out.push(FsChange::Folder(path));
        }
    }
    out
}

impl Watcher {
    /// `wake` is called (from the watcher thread) for every relevant event, so
    /// the UI can request a repaint.
    pub fn new(
        dirs: &WatchDirs,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> notify::Result<Watcher> {
        let pending = Arc::new(Mutex::new(Pending::default()));
        let adds = pending.clone();
        let known = dirs.clone();
        let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
            // After an error a watch may be dead and events lost.
            let changes = res.map_or_else(|_| vec![FsChange::Rescan], |e| changes_of(e, &known));
            if changes.is_empty() {
                return;
            }
            let mut pending = adds.lock().unwrap_or_else(PoisonError::into_inner);
            changes.into_iter().for_each(|change| pending.add(change));
            drop(pending);
            wake();
        })?;
        let mut failed = Vec::new();
        for (dir, mode) in dirs.all() {
            if let Err(e) = watcher.watch(dir, mode) {
                failed.push((dir.clone(), e));
            }
        }
        Ok(Watcher {
            _watcher: watcher,
            pending,
            failed,
        })
    }

    /// The folders that could not be watched: changes in them go unseen.
    pub fn failed(&self) -> &[(PathBuf, notify::Error)] {
        &self.failed
    }

    /// Everything received since the last call, without duplicates, in order; only `Rescan` when that
    /// is a lot.
    pub fn poll(&self) -> Vec<FsChange> {
        let mut pending = self.pending.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut pending.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{CreateKind, Flag};

    #[test]
    fn events_become_changes_under_project_paths() {
        let root = PathBuf::from("/p");
        let link = root.join("link.nss");
        let real = PathBuf::from("/dots/real.nss");
        let dirs = WatchDirs {
            root: root.clone(),
            made: None,
            trees: BTreeSet::from([root.clone()]),
            folders: BTreeSet::from([PathBuf::from("/dots")]),
            links: BTreeMap::from([(key_of(&real), BTreeSet::from([link.clone()]))]),
        };
        let created = |p: &Path| {
            let e = Event::new(EventKind::Create(CreateKind::Any)).add_path(p.to_path_buf());
            changes_of(e, &dirs)
        };
        assert_eq!(created(&real), [FsChange::Created(link)]);
        assert_eq!(created(Path::new("/dots/other.nss")), []);
        assert_eq!(created(&root.join(".git").join("x.nss")), []);
        let sub = root.join("sub");
        assert_eq!(created(&sub), [FsChange::Folder(sub)]);
        let lost = Event::new(EventKind::Other).set_flag(Flag::Rescan);
        assert_eq!(changes_of(lost, &dirs), [FsChange::Rescan]);
    }

    /// The folder of a link's target is watched under its real path, as `canonicalize` spells
    /// it. (No link is made: that needs a privilege.)
    #[test]
    fn a_change_of_a_link_target_is_reported_for_the_link() {
        let td = tempfile::tempdir().unwrap();
        let dots = td.path().join("Dots");
        std::fs::create_dir(&dots).unwrap();
        let real = dots.join("Shell.nss");
        std::fs::write(&real, "1").unwrap();
        let link = td.path().join("proj").join("shell.nss");
        let mut dirs = WatchDirs::default();
        dirs.add_link(&std::fs::canonicalize(&real).unwrap(), &link);
        let w = Watcher::new(&dirs, || {}).unwrap();
        assert!(w.failed().is_empty(), "{:?}", w.failed());
        std::fs::write(&real, "2").unwrap();
        let mut seen = Vec::new();
        for _ in 0..100 {
            seen.extend(w.poll());
            if seen.contains(&FsChange::Modified(link.clone())) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("not reported: {seen:?}");
    }
}
