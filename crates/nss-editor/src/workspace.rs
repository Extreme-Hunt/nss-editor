//! The non-GUI state the app drives every frame: open documents, a debounced
//! refresh of diagnostics and outline, and external-change handling.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use nss_model::diagnostics::{DiagCode, Diagnostic, check_project};
use nss_model::files::remove_stale_temps;
use nss_model::links::{is_folder, leads_to_share};
use nss_model::outline::{ProjectOutline, project_outline};
use nss_model::project::{Encoding, Project, SourceFile, not_there};
use nss_model::{Root, SourceText};

use crate::document::{
    DiskChange, Document, EditKind, History, MoveHalf, TYPING_PAUSE, next_version,
};
use crate::import_places::ImportPlaces;

/// Quiet time after the last edit before diagnostics and outline are recomputed.
pub const REFRESH_DELAY: Duration = Duration::from_millis(150);

/// How long after a file could not be read it is tried again, and how often.
pub const RETRY_DELAY: Duration = Duration::from_secs(1);
const MAX_RETRIES: u8 = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FsChange {
    Modified(PathBuf),
    Created(PathBuf),
    Removed(PathBuf),
    /// Something that may be a folder appeared, left or was renamed.
    Folder(PathBuf),
    /// Changes were lost: every file must be looked at.
    Rescan,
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
    /// Goes on in the file that [`Workspace::moved_to`] says.
    Move,
}

/// [`key_of`](nss_model::project::key_of) as a string, for map keys.
pub(crate) fn norm(p: &Path) -> String {
    nss_model::project::key_of(p).to_string_lossy().into_owned()
}

/// A file or folder that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable {
    pub error: String,
    /// Tries left: another program may only be holding it for a moment.
    retries: u8,
}

impl Unreadable {
    fn new(e: &io::Error) -> Unreadable {
        Unreadable {
            error: e.to_string(),
            // Waiting does not change what a file contains or where a link leads.
            retries: match e.kind() {
                io::ErrorKind::InvalidData | io::ErrorKind::Unsupported => 0,
                _ => MAX_RETRIES,
            },
        }
    }
}

/// A move between two files that is not on disk yet: the file it takes the entry out of must
/// not be saved before the one it puts it into.
struct UnsavedMove {
    into: PathBuf,
    out_of: PathBuf,
}

/// A document whose text changed, with the text before and after.
pub(crate) type TextChange = (PathBuf, String, String);

pub struct Workspace {
    project: Project,
    docs: BTreeMap<PathBuf, Document>,
    /// The document version the project currently holds, per file.
    synced: BTreeMap<PathBuf, u64>,
    diagnostics: Vec<Diagnostic>,
    outline: ProjectOutline,
    reachable: BTreeSet<String>,
    imports: ImportPlaces,
    /// Time of the last edit, while a refresh is owed.
    pending: Option<Instant>,
    refresh_delay: Duration,
    typing_pause: Duration,
    conflicts: Vec<(PathBuf, ConflictKind)>,
    /// Parses of the project's text, made on demand and dropped when it changes.
    parsed: BTreeMap<PathBuf, Root>,
    /// Per file, its last text without parse errors (as of a refresh).
    last_good: BTreeMap<PathBuf, SourceText>,
    /// Files whose current text has parse errors and that have a last good text.
    stale: Vec<PathBuf>,
    /// Counts refreshes: what the preview was built from.
    generation: u64,
    /// The sections that files are imported into, as far as they were asked for since the last
    /// refresh (see `inspector::keys`).
    pub(crate) import_prefixes: BTreeMap<PathBuf, Option<Vec<String>>>,
    /// Documents whose text a reload from disk replaced, with the text before and after, in
    /// order, until the app takes them (see [`Self::take_reloads`]).
    reloads: Vec<TextChange>,
    /// Files and folders that could not be read, as of the last look at each.
    unreadable: BTreeMap<PathBuf, Unreadable>,
    /// When the unreadable ones are tried again.
    retry_at: Option<Instant>,
    /// Bytes on disk that are not text the editor can show and that the user decided to
    /// overwrite.
    overwritable: BTreeMap<PathBuf, Vec<u8>>,
    unsaved_moves: BTreeMap<u64, UnsavedMove>,
    /// Counts files joining and leaving.
    file_set: u64,
    /// The files that were read or written on their own since [`Self::start_look`], by [`norm`].
    looked_at: BTreeMap<String, PathBuf>,
    /// The project folder, or a linked one in it, when it wasn't there at the last look. That says
    /// nothing about its files: they stay open.
    missing: Option<PathBuf>,
    /// Files that are gone, and where the same file joined at the same time: their folder was renamed.
    moved: BTreeMap<PathBuf, PathBuf>,
    /// The documents that went along since the last [`Self::take_moves`].
    moves: Vec<(PathBuf, PathBuf)>,
}

/// The folders of the open files, found out once for a look at many files.
#[derive(Default)]
struct Folders {
    /// Each with the one its files are listed under.
    listed: BTreeMap<PathBuf, PathBuf>,
    /// By where they really are, once that is asked for.
    real: Option<BTreeMap<PathBuf, PathBuf>>,
}

/// A project as it was read, to become a [`Workspace`].
pub struct FromDisk(Project);

/// What [`read_files`](nss_model::project::read_files) says.
pub type Files = io::Result<(BTreeMap<PathBuf, SourceFile>, Vec<(PathBuf, io::Error)>)>;

impl Workspace {
    /// Opens the project folder `root`: [`Self::read`] and [`Self::new`] in one.
    pub fn open(root: &Path) -> io::Result<Workspace> {
        Workspace::read(root).map(Workspace::new)
    }

    /// Reads the project folder `root` and removes what a crash during a save left in it. That is
    /// what can take long in opening one, and can be done on another thread.
    pub fn read(root: &Path) -> io::Result<FromDisk> {
        let project = Project::open(root)?;
        let own = root.join(".nss-editor");
        let dirs: BTreeSet<PathBuf> = project
            .files
            .keys()
            // A save writes next to a link's target.
            .filter_map(|f| {
                std::fs::canonicalize(f)
                    .ok()?
                    .parent()
                    .map(Path::to_path_buf)
            })
            .chain(Some(own).filter(|dir| !leads_to_share(Some(root), dir)))
            .collect();
        dirs.iter().for_each(|d| remove_stale_temps(d));
        Ok(FromDisk(project))
    }

    pub fn new(FromDisk(project): FromDisk) -> Workspace {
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
            imports: ImportPlaces::default(),
            pending: None,
            refresh_delay: REFRESH_DELAY,
            typing_pause: TYPING_PAUSE,
            conflicts: Vec::new(),
            parsed: BTreeMap::new(),
            last_good: BTreeMap::new(),
            stale: Vec::new(),
            generation: 0,
            import_prefixes: BTreeMap::new(),
            reloads: Vec::new(),
            unreadable: BTreeMap::new(),
            retry_at: None,
            overwritable: BTreeMap::new(),
            unsaved_moves: BTreeMap::new(),
            file_set: 0,
            looked_at: BTreeMap::new(),
            missing: None,
            moved: BTreeMap::new(),
            moves: Vec::new(),
        };
        for (path, e) in std::mem::take(&mut ws.project.errors) {
            ws.note_unreadable(&path, &e);
        }
        ws.refresh();
        ws
    }

    pub fn root(&self) -> &Path {
        &self.project.root
    }

    /// The project as of the last refresh.
    pub fn project(&self) -> &Project {
        &self.project
    }

    /// The project the preview evaluates: [`Self::project`], except that every file that
    /// currently has parse errors is replaced by its last error-free text (see
    /// [`Self::stale_files`]). Borrowed when no file is stale.
    pub fn preview_project(&self) -> Cow<'_, Project> {
        if self.stale.is_empty() {
            return Cow::Borrowed(&self.project);
        }
        let mut project = self.project.clone();
        for path in &self.stale {
            if let Some(text) = self.last_good.get(path) {
                project.set_text(path, text.clone());
            }
        }
        Cow::Owned(project)
    }

    /// The files [`Self::preview_project`] shows from their last good text.
    pub fn stale_files(&self) -> Vec<PathBuf> {
        self.stale.clone()
    }

    /// How many refreshes have run; changes whenever the project text, diagnostics or
    /// outline may have changed.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn files(&self) -> impl Iterator<Item = &Path> {
        self.docs.keys().map(PathBuf::as_path)
    }

    /// Files and folders that could not be read. A file listed here either has no document or
    /// one with the text it had before.
    pub fn unreadable(&self) -> &BTreeMap<PathBuf, Unreadable> {
        &self.unreadable
    }

    /// Changes whenever a file joins or leaves the project.
    pub fn file_set(&self) -> u64 {
        self.file_set
    }

    pub fn is_reachable(&self, path: &Path) -> bool {
        self.reachable.contains(&norm(path))
    }

    /// Which import line switches which file, as of the last refresh.
    pub fn import_places(&self) -> &ImportPlaces {
        &self.imports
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

    /// Refreshes if an edit is pending and has been quiet for `REFRESH_DELAY`. Also tries
    /// unreadable files again.
    pub fn tick(&mut self, now: Instant) -> bool {
        if self.retry_at.is_some_and(|t| now >= t) {
            self.retry_unreadable();
        }
        match self.pending {
            Some(t) if now.saturating_duration_since(t) >= self.refresh_delay => {
                self.refresh();
                true
            }
            _ => false,
        }
    }

    /// Waits `delay` instead of `REFRESH_DELAY` (tests: what needs a refresh to be still owed
    /// must not depend on the machine's speed).
    pub fn set_refresh_delay(&mut self, delay: Duration) {
        self.refresh_delay = delay;
    }

    /// Ends an undo step of typing after `pause` instead of `TYPING_PAUSE`, in every file (tests:
    /// what is one step must not depend on the machine's speed).
    pub fn set_typing_pause(&mut self, pause: Duration) {
        self.typing_pause = pause;
        for doc in self.docs.values_mut() {
            doc.set_typing_pause(pause);
        }
    }

    pub fn refresh_delay(&self) -> Duration {
        self.refresh_delay
    }

    /// Whether a refresh is owed (the UI keeps repainting until `tick` runs it).
    pub fn refresh_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// Whether an unreadable file will be tried again (the UI keeps repainting until then).
    pub fn retry_pending(&self) -> bool {
        self.retry_at.is_some()
    }

    fn retry_unreadable(&mut self) {
        self.retry_at = None;
        for (path, was) in self.unreadable.clone() {
            if was.retries == 0 || is_folder(self.root(), &path) {
                continue;
            }
            self.look_at(&path);
            if let Some(still) = self.unreadable.get_mut(&path) {
                still.retries = still.retries.min(was.retries - 1);
            }
        }
        if self.unreadable.values().all(|u| u.retries == 0) {
            self.retry_at = None;
        }
    }

    /// Copies changed document texts into the project, then recomputes
    /// diagnostics, outline and reachability.
    pub fn refresh(&mut self) {
        for (path, doc) in &self.docs {
            if self.synced.get(path) != Some(&doc.version()) {
                self.project.set_text(path, doc.source().clone());
                self.synced.insert(path.clone(), doc.version());
                self.parsed.remove(path);
            }
        }
        self.diagnostics = check_project(&self.project);
        self.outline = project_outline(&self.project);
        self.reachable = self.project.reachable().iter().map(|p| norm(p)).collect();
        // A folder can't be read either, but has no row.
        let root = self.root();
        let is_file = |f: &&PathBuf| !is_folder(root, f);
        let unreadable = self.unreadable.keys().filter(is_file).cloned();
        self.imports = ImportPlaces::of(&self.project, &self.reachable, unreadable);
        self.track_last_good();
        self.pending = None;
        self.generation += 1;
        self.import_prefixes.clear();
    }

    /// Records each error-free file's text as its last good one, and lists the files with
    /// parse errors that have one.
    fn track_last_good(&mut self) {
        let broken: BTreeSet<&Path> = self
            .diagnostics
            .iter()
            .filter(|d| d.code == DiagCode::Parse)
            .map(|d| d.file.as_path())
            .collect();
        let files = &self.project.files;
        self.last_good.retain(|p, _| files.contains_key(p));
        self.stale.clear();
        for (path, sf) in files {
            if broken.contains(path.as_path()) {
                if self.last_good.contains_key(path) {
                    self.stale.push(path.clone());
                }
            } else if self.last_good.get(path) != Some(&sf.text) {
                self.last_good.insert(path.clone(), sf.text.clone());
            }
        }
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
        let key = self.key(path)?;
        if !self.parsed.contains_key(&key) {
            let root = self.project.file(&key)?.text.root();
            self.parsed.insert(key.clone(), root);
        }
        self.parsed.get(&key).cloned()
    }

    /// A file's text as of the last refresh: the text `parsed`, the
    /// diagnostics and the outline describe.
    pub fn refreshed_text(&self, path: &Path) -> Option<&str> {
        self.project.file(path).map(|sf| sf.text.as_str())
    }

    /// The files saving `path` writes, in order: first the ones an unsaved move put an entry
    /// from it into, so the entry is always in at least one file on disk; `path` itself last.
    pub fn save_order(&self, path: &Path) -> Vec<PathBuf> {
        fn visit(
            ws: &Workspace,
            key: PathBuf,
            seen: &mut BTreeSet<PathBuf>,
            out: &mut Vec<PathBuf>,
        ) {
            if !seen.insert(key.clone()) {
                return;
            }
            for m in ws.unsaved_moves.values().filter(|m| m.out_of == key) {
                if ws.docs.get(&m.into).is_some_and(Document::is_dirty) {
                    visit(ws, m.into.clone(), seen, out);
                }
            }
            out.push(key);
        }
        let mut out = Vec::new();
        if let Some(key) = self.key(path) {
            visit(self, key, &mut BTreeSet::new(), &mut out);
        }
        out
    }

    /// Saves `path` (after the files [`Self::save_order`] puts before it). The disk is read
    /// first: when it no longer holds what the editor last saw there, nothing is written, the
    /// conflict prompt is queued and the save fails. A file without changes is not written.
    pub fn save(&mut self, path: &Path) -> io::Result<()> {
        let mut order = self.save_order(path);
        let key = order
            .pop()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "file is not open"))?;
        for first in order {
            self.save_one(&first).map_err(|e| {
                let name = first.file_name().unwrap_or_default().to_string_lossy();
                io::Error::other(format!(
                    "an entry was moved from it to {name}, which could not be saved first: {e}"
                ))
            })?;
        }
        self.save_one(&key)
    }

    fn save_one(&mut self, key: &Path) -> io::Result<()> {
        self.looked_at.insert(norm(key), key.to_path_buf());
        let conflict = self.conflict(key);
        // Saving now would overwrite an external edit the user hasn't decided on.
        if conflict == Some(ConflictKind::Modified) {
            return Err(io::Error::other("unresolved external change"));
        }
        let refused = |why: &str| Err(io::Error::other(why.to_string()));
        match SourceFile::load_in(self.root(), key) {
            Ok(disk) => {
                if self.take_disk(key, disk) == DiskChange::Conflict {
                    return refused("another program changed it");
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // Else a new folder with one file would be made beside the renamed one.
                if let Some(dir) = self.missing_folder(key) {
                    let why = format!("{}. It can be saved once that is back", not_there(&dir));
                    self.missing = Some(dir);
                    if !self.docs.get(key).is_some_and(Document::is_dirty) {
                        return Ok(());
                    }
                    return refused(&why);
                }
                let knows = conflict.is_some()
                    || self.docs.get(key).is_some_and(|d| d.saved_text().is_none());
                if knows {
                    // Its folder may be gone too.
                    if let Some(dir) = key.parent() {
                        std::fs::create_dir_all(dir)?;
                    }
                } else {
                    self.file_gone(key);
                    if self.docs.contains_key(key) {
                        return refused("another program deleted it");
                    }
                }
            }
            Err(e) if self.may_overwrite(key, &e) => {}
            Err(e) => {
                self.note_unreadable(key, &e);
                if self.docs.get(key).is_some_and(Document::is_dirty) {
                    return refused(&format!("could not check what is on disk: {e}"));
                }
            }
        }
        let Some(doc) = self.docs.get_mut(key).filter(|d| d.is_dirty()) else {
            return Ok(());
        };
        doc.save()?;
        self.conflicts.retain(|(p, _)| norm(p) != norm(key));
        self.unreadable.remove(key);
        self.overwritable.remove(key);
        self.unsaved_moves.retain(|_, m| m.into != key);
        Ok(())
    }

    /// Whether the unreadable content at `key` (`e` says why) is what the user decided to
    /// overwrite.
    fn may_overwrite(&self, key: &Path, e: &io::Error) -> bool {
        e.kind() == io::ErrorKind::InvalidData
            && self
                .overwritable
                .get(key)
                .is_some_and(|kept| std::fs::read(key).is_ok_and(|now| now == *kept))
    }

    /// Links the last steps of `from` and `into`, which moved an entry between them: they are
    /// undone, redone and saved with each other in mind.
    pub(crate) fn link_move(&mut self, from: &Path, into: &Path) {
        let (Some(from), Some(into)) = (self.key(from), self.key(into)) else {
            return;
        };
        let id = next_version();
        for (key, adds) in [(&from, false), (&into, true)] {
            if let Some(doc) = self.docs.get_mut(key) {
                doc.mark_move(MoveHalf { id, adds });
            }
        }
        self.unsaved_moves
            .insert(id, UnsavedMove { into, out_of: from });
    }

    /// Undoes or redoes one step of `path`. A move between two files is undone and redone in
    /// both; when the other file has been edited since, nothing happens and the error says what
    /// to do. Returns every text that changed.
    pub(crate) fn step_history(
        &mut self,
        path: &Path,
        way: History,
    ) -> Result<Vec<TextChange>, String> {
        let Some(key) = self.key(path) else {
            return Ok(Vec::new());
        };
        let mut files = vec![key.clone()];
        if let Some(half) = self.docs.get(&key).and_then(|d| d.next_half(way)) {
            // The step puts the entry into `key` or takes it out.
            let gains = half.adds == (way == History::Redo);
            let verb = if way == History::Undo { "undo" } else { "redo" };
            let mut others = self.docs.iter().filter(|(k, _)| **k != key);
            match others.find(|(_, d)| d.has_move(half.id)) {
                Some((other, doc)) if doc.next_half(way).is_some_and(|h| h.id == half.id) => {
                    let (into, out_of) = match gains {
                        true => (key.clone(), other.clone()),
                        false => (other.clone(), key.clone()),
                    };
                    files.push(other.clone());
                    self.unsaved_moves
                        .insert(half.id, UnsavedMove { into, out_of });
                }
                Some((other, _)) => {
                    let [this, name] =
                        [&key, other].map(|f| f.file_name().unwrap_or_default().to_string_lossy());
                    return Err(format!(
                        "An entry was moved between {this} and {name}; {verb} the later changes in {name} first"
                    ));
                }
                None if gains => {
                    self.unsaved_moves.remove(&half.id);
                }
                None => {
                    return Err(format!(
                        "Can't {verb}: the entry was moved between two files and the other one has changed, so it would be lost"
                    ));
                }
            }
        }
        let mut changes = Vec::new();
        for file in files {
            let Some(doc) = self.docs.get_mut(&file) else {
                continue;
            };
            let old = doc.text().to_string();
            let stepped = match way {
                History::Undo => doc.undo(),
                History::Redo => doc.redo(),
            };
            if stepped {
                changes.push((file, old, doc.text().to_string()));
            }
        }
        Ok(changes)
    }

    /// Puts back `text`, an unsaved text of `path` kept from an earlier session, as an unsaved
    /// edit; nothing is written. `base` is what the disk held then: when it holds something else
    /// now, the conflict prompt is queued. A file that is gone comes back unsaved, in `encoding`.
    /// False when the file can't take it (not in the project, or not readable).
    pub(crate) fn restore(
        &mut self,
        path: &Path,
        text: &str,
        base: Option<&str>,
        encoding: Encoding,
        now: Instant,
    ) -> bool {
        if let Some(key) = self.key(path) {
            let Some(doc) = self.docs.get_mut(&key) else {
                return false;
            };
            let moved_on = doc.saved_text() != base;
            doc.set_text(text.to_string(), EditKind::Other, now);
            if moved_on && doc.is_dirty() {
                self.queue_conflict(&key, ConflictKind::Modified);
            }
        } else {
            let is_nss = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("nss"));
            if !is_nss
                || !path.starts_with(self.root())
                || leads_to_share(Some(self.root()), path)
                || path.symlink_metadata().is_ok()
            {
                return false;
            }
            self.looked_at.insert(norm(path), path.to_path_buf());
            self.insert(SourceFile {
                path: path.to_path_buf(),
                text: text.into(),
                encoding,
            });
            if let Some(doc) = self.docs.get_mut(path) {
                doc.acknowledge_disk(None);
            }
        }
        self.edited(now);
        true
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

    fn conflict(&self, key: &Path) -> Option<ConflictKind> {
        let mut found = self.conflicts.iter().filter(|(p, _)| norm(p) == norm(key));
        found.next().map(|&(_, kind)| kind)
    }

    fn queue_conflict(&mut self, path: &Path, kind: ConflictKind) {
        self.conflicts.retain(|(p, _)| norm(p) != norm(path));
        self.conflicts.push((path.to_path_buf(), kind));
    }

    fn close(&mut self, key: &Path) {
        self.docs.remove(key);
        self.synced.remove(key);
        self.parsed.remove(key);
        self.project.remove_file(key);
        self.conflicts.retain(|(p, _)| norm(p) != norm(key));
        self.unreadable.remove(key);
        self.overwritable.remove(key);
        self.unsaved_moves
            .retain(|_, m| m.into != key && m.out_of != key);
        self.file_set += 1;
        self.pending = Some(Instant::now());
    }

    fn insert(&mut self, sf: SourceFile) {
        let mut doc = Document::from_source(&sf);
        doc.set_typing_pause(self.typing_pause);
        self.synced.insert(sf.path.clone(), doc.version());
        self.docs.insert(sf.path.clone(), doc);
        self.unreadable.remove(&sf.path);
        self.project.insert_file(sf);
        self.file_set += 1;
        self.pending = Some(Instant::now());
    }

    /// Records that `path` could not be read. For a document with unsaved changes, content that
    /// is no text the editor can show is still an external change to decide on.
    fn note_unreadable(&mut self, path: &Path, e: &io::Error) {
        let dirty = self.docs.get(path).is_some_and(Document::is_dirty);
        if dirty && e.kind() == io::ErrorKind::InvalidData && !self.may_overwrite(path, e) {
            self.queue_conflict(path, ConflictKind::Modified);
        }
        let entry = Unreadable::new(e);
        if entry.retries > 0 && !is_folder(self.root(), path) {
            self.retry_at.get_or_insert(Instant::now() + RETRY_DELAY);
        }
        self.unreadable.insert(path.to_path_buf(), entry);
    }

    /// The folder that `file`, which can't be found, is missing with: the project's, or one that a link
    /// in it leads to.
    fn missing_folder(&self, file: &Path) -> Option<PathBuf> {
        let root = self.root();
        if !root.is_dir() {
            return Some(root.to_path_buf());
        }
        let leads_nowhere = |dir: &&Path| {
            let is_link = dir.symlink_metadata().is_ok_and(|m| m.is_symlink());
            is_link && !dir.exists()
        };
        let dirs = file.ancestors().skip(1).take_while(|dir| *dir != root);
        dirs.filter(leads_nowhere).last().map(Path::to_path_buf)
    }

    /// What to say while the folder of open files is not there.
    pub fn missing(&self) -> Option<String> {
        let why = not_there(self.missing.as_deref()?);
        let why = why.replacen("the", "The", 1);
        Some(format!(
            "{why}. Its files stay open here, and can be saved once it is back"
        ))
    }

    /// Where the file of the document `path` is after its folder was renamed, as far as that can be
    /// told: the same file joined when it left.
    pub fn moved_to(&self, path: &Path) -> Option<&Path> {
        let (mine, new) = (self.docs.get(path)?, self.moved.get(path)?);
        let there = self.docs.get(new)?;
        let is_same = !there.is_dirty() && there.saved_text() == mine.saved_text();
        is_same.then_some(new)
    }

    /// The document `old` goes on as the one of the file `new`, with its history.
    fn move_doc(&mut self, old: &Path, new: &Path) {
        let Some(mut doc) = self.docs.remove(old) else {
            return;
        };
        for m in self.unsaved_moves.values_mut() {
            for file in [&mut m.into, &mut m.out_of] {
                if file == old {
                    *file = new.to_path_buf();
                }
            }
        }
        self.close(old);
        doc.moved(new);
        self.docs.insert(new.to_path_buf(), doc);
        // The project has the text of the file.
        self.synced.remove(new);
        self.moved.remove(old);
        self.moves.push((old.to_path_buf(), new.to_path_buf()));
    }

    /// The documents whose file is another one since the last call: (before, now).
    pub(crate) fn take_moves(&mut self) -> Vec<(PathBuf, PathBuf)> {
        std::mem::take(&mut self.moves)
    }

    /// Pairs files that left with the same ones that `joined` at once: same name and content, and no
    /// other could be meant.
    fn pair_moved(&mut self, left: &BTreeSet<PathBuf>, joined: &[PathBuf]) {
        let docs = &self.docs;
        self.moved.retain(|old, _| docs.contains_key(old));
        let is_same = |a: &Path, b: &Path| {
            let text = |f: &Path| docs.get(f).and_then(Document::saved_text);
            a.file_name() == b.file_name() && text(a) == text(b)
        };
        for old in left {
            let mut same = joined.iter().filter(|new| is_same(old, new));
            if let (Some(new), None) = (same.next(), same.next())
                && left.iter().filter(|other| is_same(other, new)).count() == 1
            {
                self.moved.insert(old.clone(), new.clone());
            }
        }
    }

    /// Applies the external-change rules for a document whose file is gone.
    fn file_gone(&mut self, key: &Path) {
        self.unreadable.remove(key);
        if let Some(dir) = self.missing_folder(key) {
            self.missing = Some(dir);
            return;
        }
        let moved_to = self.moved_to(key).map(Path::to_path_buf);
        match self.docs.get(key) {
            // The user knows, and kept their text.
            Some(doc) if doc.saved_text().is_none() => {}
            Some(doc) if doc.is_dirty() => self.queue_conflict(key, ConflictKind::Deleted),
            _ => match moved_to {
                Some(new) => self.move_doc(key, &new),
                None => self.close(key),
            },
        }
    }

    /// Applies the external-change rules for a document whose file now holds `disk`.
    fn take_disk(&mut self, key: &Path, disk: SourceFile) -> DiskChange {
        self.unreadable.remove(key);
        self.overwritable.remove(key);
        self.conflicts
            .retain(|(p, k)| !(norm(p) == norm(key) && *k == ConflictKind::Deleted));
        let Some(doc) = self.docs.get_mut(key) else {
            return DiskChange::Unchanged;
        };
        let old = doc.text().to_string();
        let change = doc.on_disk_change(disk);
        match change {
            DiskChange::Unchanged => {}
            DiskChange::Reloaded => {
                self.reloads
                    .push((key.to_path_buf(), old, doc.text().to_string()));
                self.pending = Some(Instant::now());
            }
            DiskChange::Conflict => self.queue_conflict(key, ConflictKind::Modified),
        }
        change
    }

    /// Reads a document's file from disk and applies the external-change rules.
    fn sync(&mut self, key: &Path) {
        self.looked_at.insert(norm(key), key.to_path_buf());
        match SourceFile::load_in(self.root(), key) {
            Ok(disk) => {
                self.take_disk(key, disk);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => self.file_gone(key),
            Err(e) => self.note_unreadable(key, &e),
        }
    }

    /// The path the project lists `path` under: a folder reached both directly and through a
    /// link is listed once, but changes in it are reported under either path. `folders` is what one
    /// look at the disk has found out so far.
    fn listed(&self, path: &Path, folders: &mut Folders) -> PathBuf {
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            return path.to_path_buf();
        };
        if folders.listed.is_empty() {
            let dirs = self.docs.keys().filter_map(|k| k.parent());
            folders.listed = dirs.map(|d| (d.into(), d.into())).collect();
        }
        if let Some(dir) = folders.listed.get(dir) {
            return dir.join(name);
        }
        let real = |d: &Path| {
            let is_here = !leads_to_share(Some(self.root()), d);
            is_here.then(|| std::fs::canonicalize(d).ok()).flatten()
        };
        let known = folders.real.get_or_insert_with(|| {
            // The first of two that are the same.
            let dirs = folders.listed.keys().rev();
            dirs.filter_map(|d| Some((real(d)?, d.clone()))).collect()
        });
        let same = match real(dir) {
            Some(here) => known.entry(here).or_insert_with(|| dir.into()).clone(),
            None => dir.to_path_buf(),
        };
        folders.listed.insert(dir.into(), same.clone());
        same.join(name)
    }

    /// Every file of the folder is about to be read (on another thread), for
    /// [`Self::take_files`].
    pub fn start_look(&mut self) {
        self.looked_at.clear();
    }

    /// Takes in every file of the project folder as it was read since [`Self::start_look`]: the ones
    /// that changed, joined or left. A file that was read or written on its own meanwhile may have
    /// been read here before or after that: it is read once more. When the folder itself can't be read,
    /// the documents stay as they are.
    pub fn take_files(&mut self, found: Files) {
        let root = self.root().to_path_buf();
        let (files, errors) = match found {
            Ok(found) => found,
            Err(_) if !root.is_dir() => {
                self.missing = Some(root);
                return;
            }
            Err(e) => return self.note_unreadable(&root, &e),
        };
        self.missing = None;
        let looked_at = std::mem::take(&mut self.looked_at);
        let is_known = |path: &Path| looked_at.contains_key(&norm(path));
        self.unreadable.retain(|path, _| is_known(path));
        for (path, e) in errors.iter().filter(|(path, _)| !is_known(path)) {
            self.note_unreadable(path, e);
        }
        let mut missing: BTreeSet<PathBuf> = self.docs.keys().cloned().collect();
        let (mut joined, mut folders) = (Vec::new(), Folders::default());
        for (path, sf) in files {
            let listed = self.listed(&path, &mut folders);
            let key = self.key(&listed);
            if let Some(key) = &key {
                missing.remove(key);
            }
            match key {
                _ if is_known(&listed) => {}
                Some(key) => {
                    self.take_disk(&key, sf);
                }
                None => {
                    joined.push(sf.path.clone());
                    self.insert(sf);
                }
            }
        }
        self.pair_moved(&missing, &joined);
        for key in missing.iter().filter(|key| !is_known(key)) {
            self.sync(key);
        }
        looked_at.values().for_each(|path| self.look_at(path));
    }

    /// Takes in a change the watcher reported. The disk is read again for each, so duplicate,
    /// late or reordered changes are harmless. True, and nothing done, when folders may have
    /// changed: all of the files have to be read again and the watches set up anew.
    pub fn handle_fs_change(&mut self, change: FsChange) -> bool {
        match change {
            FsChange::Rescan => true,
            FsChange::Folder(p)
            | FsChange::Modified(p)
            | FsChange::Created(p)
            | FsChange::Removed(p)
                if is_folder(self.root(), &p) || self.lists_under(&p) =>
            {
                true
            }
            FsChange::Folder(_) => false,
            FsChange::Modified(p) | FsChange::Created(p) | FsChange::Removed(p) => {
                self.look_at(&p);
                false
            }
        }
    }

    /// Takes in the file `path` as it is on disk now.
    fn look_at(&mut self, path: &Path) {
        let listed = |ws: &Self| ws.listed(path, &mut Folders::default());
        let key = self.key(path).or_else(|| self.key(&listed(self)));
        if let Some(key) = key {
            return self.sync(&key);
        }
        self.looked_at.insert(norm(path), path.to_path_buf());
        match SourceFile::load_in(self.root(), path) {
            Ok(sf) => self.insert(sf),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.unreadable.remove(path);
            }
            Err(e) => self.note_unreadable(path, &e),
        }
    }

    /// Whether something the project lists is inside the folder `dir`.
    fn lists_under(&self, dir: &Path) -> bool {
        let mut listed = self.docs.keys().chain(self.unreadable.keys());
        listed.any(|f| f != dir && f.starts_with(dir))
    }

    /// The reloads from disk since the last call: (file, text before, text after), in order.
    /// The app moves what points into the old text (selection, caret) with them.
    pub(crate) fn take_reloads(&mut self) -> Vec<TextChange> {
        std::mem::take(&mut self.reloads)
    }

    /// Settles a queued conflict. `Reload` takes the disk's state (a deleted
    /// file is closed); `KeepMine` keeps the text, which stays dirty against
    /// the disk's state (so a later event for the same disk text is an echo).
    /// When the disk can't be read the conflict stays, except that `KeepMine`
    /// may give up content that is no text the editor can show.
    pub fn resolve(&mut self, path: &Path, r: Resolution) -> io::Result<()> {
        let Some(key) = self.key(path) else {
            return Ok(());
        };
        let Some(kind) = self.conflict(&key) else {
            return Ok(());
        };
        if r == Resolution::Move {
            if let Some(new) = self.moved_to(&key).map(Path::to_path_buf) {
                self.move_doc(&key, &new);
            }
            return Ok(());
        }
        self.looked_at.insert(norm(&key), key.clone());
        if (r, kind) == (Resolution::Reload, ConflictKind::Deleted) {
            self.close(&key);
            return Ok(());
        }
        let disk = match SourceFile::load_in(self.root(), &key) {
            // A file that came back since is a new change to decide on.
            Ok(_) if kind == ConflictKind::Deleted => None,
            Ok(sf) => Some(sf),
            Err(e) if r == Resolution::KeepMine && e.kind() == io::ErrorKind::NotFound => None,
            Err(e) if r == Resolution::KeepMine && e.kind() == io::ErrorKind::InvalidData => {
                self.overwritable.insert(key.clone(), std::fs::read(&key)?);
                None
            }
            Err(e) => return Err(e),
        };
        let Some(doc) = self.docs.get_mut(&key) else {
            return Ok(());
        };
        match (r, disk) {
            (Resolution::Reload, Some(sf)) => {
                let old = doc.text().to_string();
                doc.reload(sf);
                if doc.text() != old {
                    self.reloads
                        .push((key.clone(), old, doc.text().to_string()));
                }
                self.pending = Some(Instant::now());
            }
            (_, disk) => doc.acknowledge_disk(disk),
        }
        self.conflicts.retain(|(p, _)| norm(p) != norm(&key));
        Ok(())
    }
}
