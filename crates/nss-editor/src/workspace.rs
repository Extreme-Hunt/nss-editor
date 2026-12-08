//! The non-GUI state the app drives every frame: open documents, a debounced
//! refresh of diagnostics and outline, and external-change handling.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use nss_model::Root;
use nss_model::diagnostics::{Diagnostic, check_project};
use nss_model::outline::{OutlineNode, ProjectOutline, file_outline, project_outline};
use nss_model::project::{Project, SourceFile};

use crate::document::{DiskChange, Document};

/// Quiet time after the last edit before diagnostics and outline are recomputed.
pub const REFRESH_DELAY: Duration = Duration::from_millis(150);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsChange {
    Modified(PathBuf),
    Created(PathBuf),
    Removed(PathBuf),
}

impl FsChange {
    pub fn path(&self) -> &Path {
        match self {
            FsChange::Modified(p) | FsChange::Created(p) | FsChange::Removed(p) => p,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictKind {
    Modified,
    Deleted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    Reload,
    KeepMine,
}

/// Comparison key: Windows paths are case-insensitive.
fn norm(p: &Path) -> String {
    let s = p.to_string_lossy();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s.into_owned()
    }
}

/// One file's parse and outline, cached until its project text changes.
struct Parsed {
    root: Root,
    outline: Vec<OutlineNode>,
}

pub struct Workspace {
    project: Project,
    docs: BTreeMap<PathBuf, Document>,
    /// The document version the project currently holds, per file.
    synced: BTreeMap<PathBuf, u64>,
    diagnostics: Vec<Diagnostic>,
    outline: ProjectOutline,
    reachable: BTreeSet<String>,
    /// Time of the last edit, while a refresh is owed.
    pending: Option<Instant>,
    conflicts: Vec<(PathBuf, ConflictKind)>,
    /// Disk text the user chose to ignore (`KeepMine`), per file.
    acked: BTreeMap<PathBuf, String>,
    /// Parses of the project's text, made on demand and dropped when it changes.
    parsed: BTreeMap<PathBuf, Parsed>,
}

impl Workspace {
    pub fn open(root: &Path) -> io::Result<Workspace> {
        let project = Project::open(root)?;
        let docs: BTreeMap<PathBuf, Document> = project
            .files
            .iter()
            .map(|(p, sf)| (p.clone(), Document::from_source(sf)))
            .collect();
        let synced = docs.iter().map(|(p, d)| (p.clone(), d.version())).collect();
        let outline = project_outline(&project);
        let mut ws = Workspace {
            project,
            docs,
            synced,
            diagnostics: Vec::new(),
            outline,
            reachable: BTreeSet::new(),
            pending: None,
            conflicts: Vec::new(),
            acked: BTreeMap::new(),
            parsed: BTreeMap::new(),
        };
        ws.refresh();
        Ok(ws)
    }

    pub fn root(&self) -> &Path {
        &self.project.root
    }

    pub fn files(&self) -> impl Iterator<Item = &Path> {
        self.docs.keys().map(PathBuf::as_path)
    }

    pub fn is_reachable(&self, path: &Path) -> bool {
        self.reachable.contains(&norm(path))
    }

    fn key(&self, path: &Path) -> Option<PathBuf> {
        if self.docs.contains_key(path) {
            return Some(path.to_path_buf());
        }
        let n = norm(path);
        self.docs.keys().find(|k| norm(k) == n).cloned()
    }

    pub fn doc(&self, path: &Path) -> Option<&Document> {
        self.key(path).and_then(|k| self.docs.get(&k))
    }

    pub fn doc_mut(&mut self, path: &Path) -> Option<&mut Document> {
        let k = self.key(path)?;
        self.docs.get_mut(&k)
    }

    /// Call after any document text change.
    pub fn edited(&mut self, now: Instant) {
        self.pending = Some(now);
    }

    /// Refreshes if an edit is pending and has been quiet for `REFRESH_DELAY`.
    pub fn tick(&mut self, now: Instant) -> bool {
        match self.pending {
            Some(t) if now.saturating_duration_since(t) >= REFRESH_DELAY => {
                self.refresh();
                true
            }
            _ => false,
        }
    }

    /// Whether a refresh is owed (the UI keeps repainting until `tick` runs it).
    pub fn refresh_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Copies changed document texts into the project, then recomputes
    /// diagnostics, outline and reachability.
    pub fn refresh(&mut self) {
        for (path, doc) in &self.docs {
            if self.synced.get(path) != Some(&doc.version()) {
                self.project.set_text(path, doc.text().to_string());
                self.synced.insert(path.clone(), doc.version());
                self.parsed.remove(path);
            }
        }
        self.diagnostics = check_project(&self.project);
        self.outline = project_outline(&self.project);
        self.reachable = self.project.reachable().iter().map(|p| norm(p)).collect();
        self.pending = None;
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub fn outline(&self) -> &ProjectOutline {
        &self.outline
    }

    /// The parse of a file's text as of the last refresh: the text the
    /// diagnostics and outline describe. It equals the document's text
    /// unless `refresh_pending()`.
    pub fn parsed(&mut self, path: &Path) -> Option<Root> {
        self.parsed_entry(path).map(|p| p.root.clone())
    }

    /// A file's text as of the last refresh: the text `parsed`, the
    /// diagnostics and the outline describe.
    pub fn refreshed_text(&self, path: &Path) -> Option<&str> {
        self.project.file(path).map(|sf| sf.text.as_str())
    }

    /// `file_outline` of the same text as `parsed`.
    pub fn file_outline(&mut self, path: &Path) -> Option<&[OutlineNode]> {
        self.parsed_entry(path).map(|p| p.outline.as_slice())
    }

    fn parsed_entry(&mut self, path: &Path) -> Option<&Parsed> {
        let key = self.key(path)?;
        if !self.parsed.contains_key(&key) {
            let root = Root::parse(&self.project.file(&key)?.text).0;
            let outline = file_outline(&key, &root);
            self.parsed.insert(key.clone(), Parsed { root, outline });
        }
        self.parsed.get(&key)
    }

    pub fn save(&mut self, path: &Path) -> io::Result<()> {
        let key = self
            .key(path)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "file is not open"))?;
        // Saving now would overwrite an external edit the user hasn't decided on.
        if self
            .conflicts
            .iter()
            .any(|(p, k)| norm(p) == norm(&key) && *k == ConflictKind::Modified)
        {
            return Err(io::Error::other("unresolved external change"));
        }
        if let Some(doc) = self.docs.get_mut(&key) {
            doc.save()?;
        }
        self.acked.remove(&key);
        self.conflicts.retain(|(p, _)| norm(p) != norm(&key));
        Ok(())
    }

    /// Saves every dirty file; returns the ones that failed or were refused.
    pub fn save_all(&mut self) -> Vec<(PathBuf, io::Error)> {
        self.dirty_files()
            .into_iter()
            .filter_map(|p| self.save(&p).err().map(|e| (p, e)))
            .collect()
    }

    pub fn dirty_files(&self) -> Vec<PathBuf> {
        self.docs
            .iter()
            .filter(|(_, d)| d.is_dirty())
            .map(|(p, _)| p.clone())
            .collect()
    }

    pub fn conflicts(&self) -> &[(PathBuf, ConflictKind)] {
        &self.conflicts
    }

    fn queue_conflict(&mut self, path: &Path, kind: ConflictKind) {
        self.conflicts.retain(|(p, _)| norm(p) != norm(path));
        self.conflicts.push((path.to_path_buf(), kind));
    }

    fn close(&mut self, key: &Path) {
        self.docs.remove(key);
        self.synced.remove(key);
        self.acked.remove(key);
        self.parsed.remove(key);
        self.project.remove_file(key);
        self.conflicts.retain(|(p, _)| norm(p) != norm(key));
        self.pending = Some(Instant::now());
    }

    /// Reads the file from disk and applies the external-change rules. An
    /// unreadable file is ignored; the next event retries.
    pub fn handle_fs_change(&mut self, change: FsChange) {
        let path = change.path().to_path_buf();
        // A rename-over (our own atomic save) can look like a removal.
        let gone = matches!(change, FsChange::Removed(_)) && !path.exists();
        let Some(key) = self.key(&path) else {
            if !gone && let Ok(sf) = SourceFile::load(&path) {
                self.synced.insert(path.clone(), 0);
                self.docs.insert(path.clone(), Document::from_source(&sf));
                self.project.insert_file(sf);
                self.pending = Some(Instant::now());
            }
            return;
        };
        if gone {
            if self.docs[&key].is_dirty() {
                self.queue_conflict(&key, ConflictKind::Deleted);
            } else {
                self.close(&key);
            }
            return;
        }
        let Ok(sf) = SourceFile::load(&key) else {
            return;
        };
        self.conflicts
            .retain(|(p, k)| !(norm(p) == norm(&key) && *k == ConflictKind::Deleted));
        // The user already chose to keep their text over exactly this disk text.
        if self.acked.get(&key) == Some(&sf.text) {
            return;
        }
        self.acked.remove(&key);
        let Some(doc) = self.docs.get_mut(&key) else {
            return;
        };
        match doc.on_disk_change(sf.text) {
            DiskChange::Unchanged => {}
            DiskChange::Reloaded => self.pending = Some(Instant::now()),
            DiskChange::Conflict => self.queue_conflict(&key, ConflictKind::Modified),
        }
    }

    /// Settles a queued conflict. `Reload` takes the disk's state (a deleted
    /// file is closed); `KeepMine` keeps the text, which stays dirty.
    pub fn resolve(&mut self, path: &Path, r: Resolution) {
        let Some(key) = self.key(path) else {
            return;
        };
        let Some(&(_, kind)) = self.conflicts.iter().find(|(p, _)| norm(p) == norm(&key)) else {
            return;
        };
        match (r, kind) {
            (Resolution::KeepMine, kind) => {
                if kind == ConflictKind::Modified
                    && let Ok(sf) = SourceFile::load(&key)
                {
                    self.acked.insert(key.clone(), sf.text);
                }
                self.conflicts.retain(|(p, _)| norm(p) != norm(&key));
            }
            (Resolution::Reload, ConflictKind::Deleted) => self.close(&key),
            (Resolution::Reload, ConflictKind::Modified) => {
                let Ok(sf) = SourceFile::load(&key) else {
                    return;
                };
                if let Some(doc) = self.docs.get_mut(&key) {
                    doc.reload(sf.text);
                }
                self.acked.remove(&key);
                self.conflicts.retain(|(p, _)| norm(p) != norm(&key));
                self.pending = Some(Instant::now());
            }
        }
    }
}
