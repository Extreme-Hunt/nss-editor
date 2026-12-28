//! Encoding-preserving source files and the project import graph.

use crate::ast::{AstNode, Import, Root};
use crate::links::{Known, leads_to_share, refused};
use rowan::TextRange;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];
const UTF16LE_BOM: [u8; 2] = [0xFF, 0xFE];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16LeBom,
}

#[derive(Debug, Clone)]
pub struct SourceFile {
    pub path: PathBuf,
    /// Decoded text, BOM stripped.
    pub text: String,
    pub encoding: Encoding,
}

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

impl SourceFile {
    /// [`Self::load`] for a file of the project in `root`, which may be someone else's: one that a
    /// link takes to another machine is not looked at.
    pub fn load_in(root: &Path, path: &Path) -> io::Result<SourceFile> {
        if leads_to_share(Some(root), path) {
            return Err(refused());
        }
        SourceFile::load(path)
    }

    pub fn load(path: &Path) -> io::Result<SourceFile> {
        let bytes = std::fs::read(path)?;
        let (encoding, text) = if let Some(rest) = bytes.strip_prefix(&UTF8_BOM) {
            (Encoding::Utf8Bom, decode_utf8(rest)?)
        } else if let Some(rest) = bytes.strip_prefix(&UTF16LE_BOM) {
            let text = encoding_rs::UTF_16LE
                .decode_without_bom_handling_and_without_replacement(rest)
                .ok_or_else(|| invalid("invalid UTF-16LE data"))?;
            (Encoding::Utf16LeBom, text.into_owned())
        } else if bytes.starts_with(&[0xFE, 0xFF]) {
            return Err(invalid("UTF-16BE is not supported"));
        } else {
            (Encoding::Utf8, decode_utf8(&bytes)?)
        };
        Ok(SourceFile {
            path: path.to_path_buf(),
            text,
            encoding,
        })
    }

    fn encode(&self) -> Vec<u8> {
        match self.encoding {
            Encoding::Utf8 => self.text.as_bytes().to_vec(),
            Encoding::Utf8Bom => {
                let mut out = UTF8_BOM.to_vec();
                out.extend_from_slice(self.text.as_bytes());
                out
            }
            Encoding::Utf16LeBom => {
                let mut out = UTF16LE_BOM.to_vec();
                for u in self.text.encode_utf16() {
                    out.extend_from_slice(&u.to_le_bytes());
                }
                out
            }
        }
    }

    /// Writes a temp file next to the real target, then renames it over the
    /// target. Symlinks are followed (never replaced) and the target's attributes
    /// (hidden, system) are kept; its own access rules and hard links are not. A failing
    /// rename (for example a read-only or locked target) is returned as-is.
    pub fn save(&self) -> io::Result<()> {
        use std::io::Write;
        let is_link = std::fs::symlink_metadata(&self.path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        let target = if is_link {
            std::fs::canonicalize(&self.path)?
        } else {
            self.path.clone()
        };
        let dir = target
            .parent()
            .ok_or_else(|| invalid("path has no parent folder"))?;
        let name = target
            .file_name()
            .ok_or_else(|| invalid("path has no file name"))?
            .to_string_lossy();
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let tmp = dir.join(format!(
            ".{name}.{}.{}.nss-tmp",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let result = (|| {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(windows)]
            if let Ok(meta) = std::fs::metadata(&target) {
                use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
                options.attributes(meta.file_attributes() & KEPT_ATTRIBUTES);
            }
            let mut f = options.open(&tmp)?;
            f.write_all(&self.encode())?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(&tmp, &target)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }
}

/// `FILE_ATTRIBUTE_HIDDEN | SYSTEM | ARCHIVE | NOT_CONTENT_INDEXED`: what a save carries over.
#[cfg(windows)]
const KEPT_ATTRIBUTES: u32 = 0x2 | 0x4 | 0x20 | 0x2000;

/// How old a save's temp file must be to count as left behind by a crash: a save takes
/// moments, and another editor may be in the middle of one.
const STALE_TEMP: Duration = Duration::from_secs(60);

/// Whether `name` is one [`SourceFile::save`] gives its temp file: `.<name>.<pid>.<n>.nss-tmp`.
pub fn is_save_temp(name: &str) -> bool {
    let number =
        |s: Option<&str>| s.is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()));
    let Some(rest) = name
        .strip_prefix('.')
        .and_then(|n| n.strip_suffix(".nss-tmp"))
    else {
        return false;
    };
    let mut parts = rest.rsplitn(3, '.');
    number(parts.next()) && number(parts.next()) && parts.next().is_some_and(|n| !n.is_empty())
}

/// Deletes the temp files a crash during a save left in `dir`. What can't be read or deleted
/// is left alone.
pub fn remove_stale_temps(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let stale = || {
            let meta = entry.metadata().ok()?;
            Some(meta.is_file() && meta.modified().ok()?.elapsed().ok()? > STALE_TEMP)
        };
        if is_save_temp(&entry.file_name().to_string_lossy()) && stale() == Some(true) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn decode_utf8(bytes: &[u8]) -> io::Result<String> {
    String::from_utf8(bytes.to_vec()).map_err(|_| invalid("file is not valid UTF-8"))
}

#[derive(Debug, Clone)]
pub struct ImportEdge {
    pub from: PathBuf,
    pub to: PathBuf,
    pub range: TextRange,
    pub partial: bool,
    pub lang: bool,
    /// False also for a target that is not looked up (see [`is_unchecked_target`]).
    pub exists: bool,
}

#[derive(Debug)]
pub struct Project {
    pub root: PathBuf,
    pub files: BTreeMap<PathBuf, SourceFile>,
    pub imports: Vec<ImportEdge>,
    pub unresolved: Vec<(PathBuf, TextRange)>,
    /// Files / folders that could not be read; skipped from `files`.
    pub errors: Vec<(PathBuf, io::Error)>,
}

impl Clone for Project {
    /// A deep copy. `io::Error` is not `Clone`: each error is copied as its kind and message.
    fn clone(&self) -> Project {
        Project {
            root: self.root.clone(),
            files: self.files.clone(),
            imports: self.imports.clone(),
            unresolved: self.unresolved.clone(),
            errors: self
                .errors
                .iter()
                .map(|(p, e)| (p.clone(), io::Error::new(e.kind(), e.to_string())))
                .collect(),
        }
    }
}

/// The one comparison key for file paths: case-insensitive (full Unicode lowercase) on Windows
/// (NTFS), exact elsewhere. Every place that asks "same file?" uses it.
pub fn key_of(p: &Path) -> OsString {
    if cfg!(windows) {
        p.to_string_lossy().to_lowercase().into()
    } else {
        p.as_os_str().to_owned()
    }
}

/// Replaces `%VAR%` with the environment value; undefined stays as written.
fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) if j > 0 => match std::env::var(&after[..j]) {
                Ok(v) => {
                    out.push_str(&v);
                    rest = &after[j + 1..];
                }
                Err(_) => {
                    out.push('%');
                    rest = after;
                }
            },
            _ => {
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Lexically removes `.` and resolves `..` without touching the filesystem.
pub(crate) fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

pub(crate) fn resolve_import(importing_dir: &Path, literal: &str) -> Option<PathBuf> {
    if literal.is_empty() {
        return None;
    }
    let sep = if cfg!(windows) { '/' } else { '\\' };
    let rel = expand_env(literal).replace(sep, std::path::MAIN_SEPARATOR_STR);
    Some(normalize(&importing_dir.join(rel)))
}

type WalkErrors = Vec<(PathBuf, io::Error)>;

/// `file` as the app names it: by its place in the project, written as in an import
/// (`imports/theme.nss`). One outside of the project keeps its whole path.
pub fn relative(root: &Path, file: &Path) -> String {
    let Ok(rel) = file.strip_prefix(root) else {
        return file.display().to_string();
    };
    let parts = rel.components().map(|c| c.as_os_str().to_string_lossy());
    parts.collect::<Vec<_>>().join("/")
}

/// Every `.nss` file under the project folder `root` (links followed, but to no other machine; each
/// folder once), and what could not be read. Fails only when `root` itself can't be read.
pub fn read_files(root: &Path) -> io::Result<(BTreeMap<PathBuf, SourceFile>, WalkErrors)> {
    std::fs::read_dir(root)?;
    let mut visited = HashSet::from([std::fs::canonicalize(root)?]);
    let (mut files, mut errors) = (BTreeMap::new(), Vec::new());
    Known::default().during(|| walk(root, root, &mut visited, &mut files, &mut errors));
    Ok((files, errors))
}

/// Collects `*.nss` files; per-entry failures are recorded and skipped.
fn walk(
    root: &Path,
    dir: &Path,
    visited: &mut HashSet<PathBuf>,
    files: &mut BTreeMap<PathBuf, SourceFile>,
    errors: &mut WalkErrors,
) {
    let entries = match std::fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) => {
            errors.push((dir.to_path_buf(), e));
            return;
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                errors.push((dir.to_path_buf(), e));
                continue;
            }
        };
        let path = entry.path();
        let is_link = entry.file_type().is_ok_and(|t| t.is_symlink());
        if is_link && leads_to_share(Some(root), &path) {
            errors.push((path, refused()));
            continue;
        }
        // `metadata` follows symlinks; dangling links are skipped.
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            let name = entry.file_name();
            if name == ".nss-editor" || name == ".git" {
                continue;
            }
            match std::fs::canonicalize(&path) {
                Ok(c) => {
                    if visited.insert(c) {
                        walk(root, &path, visited, files, errors);
                    }
                }
                Err(e) => errors.push((path, e)),
            }
        } else if meta.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("nss"))
        {
            match SourceFile::load(&path) {
                Ok(sf) => {
                    files.insert(path, sf);
                }
                Err(e) => errors.push((path, e)),
            }
        }
    }
}

/// The network share (or device) `p` starts with, if it does: a path that is not on a drive
/// letter.
fn share_of(p: &Path) -> Option<Prefix<'_>> {
    match p.components().next() {
        Some(Component::Prefix(c)) => match c.kind() {
            Prefix::Disk(_) | Prefix::VerbatimDisk(_) => None,
            share => Some(share),
        },
        _ => None,
    }
}

/// Whether the import target `to` is on a network share (or device) other than the project's
/// own, or a link leads there. Looking there could freeze the window and would contact a server the
/// project's author chose, so it is never done.
pub fn is_unchecked_target(root: &Path, to: &Path) -> bool {
    share_of(to).is_some_and(|share| share_of(root) != Some(share))
        || leads_to_share(Some(root), to)
}

/// An import target exists if it is a project file or a file on disk (see
/// [`is_unchecked_target`] for the ones not looked up).
fn target_exists(root: &Path, lookup: &HashSet<OsString>, to: &Path) -> bool {
    lookup.contains(&key_of(to)) || (!is_unchecked_target(root, to) && to.is_file())
}

/// Import edges and unresolvable imports of one file's `text`; `exists`
/// decides whether a resolved target is present.
fn edges_of(
    path: &Path,
    text: &str,
    exists: &dyn Fn(&Path) -> bool,
) -> (Vec<ImportEdge>, Vec<(PathBuf, TextRange)>) {
    let (ast, _) = Root::parse(text);
    let dir = path.parent().unwrap_or(Path::new(""));
    let mut edges = Vec::new();
    let mut unresolved = Vec::new();
    for imp in ast.syntax().descendants().filter_map(Import::cast) {
        let range = imp.syntax().text_range();
        match imp.path_literal().and_then(|lit| resolve_import(dir, &lit)) {
            None => unresolved.push((path.to_path_buf(), range)),
            Some(to) => edges.push(ImportEdge {
                from: path.to_path_buf(),
                exists: exists(&to),
                to,
                range,
                partial: imp.is_partial(),
                lang: imp.is_lang(),
            }),
        }
    }
    (edges, unresolved)
}

impl Project {
    /// Opens a project. Per-file / per-folder failures are recorded in
    /// `errors` and skipped; only an unreadable root or a missing / broken
    /// `shell.nss` fails the whole open.
    pub fn open(root: &Path) -> io::Result<Project> {
        let root = std::path::absolute(root)?;
        let (files, mut errors) = read_files(&root)?;

        let lookup: HashSet<OsString> = files.keys().map(|p| key_of(p)).collect();
        let shell_key = key_of(&root.join("shell.nss"));
        if !lookup.contains(&shell_key) {
            if let Some(i) = errors.iter().position(|(p, _)| key_of(p) == shell_key) {
                return Err(errors.swap_remove(i).1);
            }
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "shell.nss not found in project root",
            ));
        }

        let mut imports = Vec::new();
        let mut unresolved = Vec::new();
        Known::default().during(|| {
            for (path, sf) in &files {
                let (e, u) = edges_of(path, &sf.text, &|to| target_exists(&root, &lookup, to));
                imports.extend(e);
                unresolved.extend(u);
            }
        });
        Ok(Project {
            root,
            files,
            imports,
            unresolved,
            errors,
        })
    }

    /// The project with only the files that its `shell.nss` reaches by imports. The rest of the
    /// folder is not looked at, however large it is, and what is imported from outside of it is
    /// not read (it is no file of the project). `None` when `stop` says so between two files.
    pub fn open_reached(root: &Path, stop: &dyn Fn() -> bool) -> io::Result<Option<Project>> {
        let root = std::path::absolute(root)?;
        let shell = root.join("shell.nss");
        let mut project = Project {
            files: BTreeMap::from([(shell.clone(), SourceFile::load_in(&root, &shell)?)]),
            imports: Vec::new(),
            unresolved: Vec::new(),
            errors: Vec::new(),
            root,
        };
        let inside = key_of(&project.root);
        let is_ours = |path: &Path| {
            let is_nss = |e: &std::ffi::OsStr| e.eq_ignore_ascii_case("nss");
            Path::new(&key_of(path)).starts_with(&inside) && path.extension().is_some_and(is_nss)
        };
        let mut looked_at = HashSet::from([key_of(&shell)]);
        let mut next = vec![shell];
        while let Some(path) = next.pop() {
            if stop() {
                return Ok(None);
            }
            let text = &project.files[&path].text;
            let (edges, unresolved) = edges_of(&path, text, &|_| false);
            for to in edges.iter().map(|e| &e.to).filter(|to| is_ours(to)) {
                if !looked_at.insert(key_of(to)) {
                    continue;
                }
                match SourceFile::load_in(&project.root, to) {
                    Ok(file) => {
                        project.files.insert(to.clone(), file);
                        next.push(to.clone());
                    }
                    // Its edge says that it isn't there.
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => project.errors.push((to.clone(), e)),
                }
            }
            project.imports.extend(edges);
            project.unresolved.extend(unresolved);
        }
        let read: HashSet<OsString> = project.files.keys().map(|p| key_of(p)).collect();
        for edge in &mut project.imports {
            edge.exists = read.contains(&key_of(&edge.to));
        }
        Ok(Some(project))
    }

    /// The stored key of `path` (case-insensitive on Windows).
    fn stored_key(&self, path: &Path) -> Option<PathBuf> {
        let k = key_of(path);
        self.files.keys().find(|p| key_of(p) == k).cloned()
    }

    pub fn file(&self, path: &Path) -> Option<&SourceFile> {
        self.stored_key(path).and_then(|k| self.files.get(&k))
    }

    /// Replaces a known file's text (keeping its encoding) and re-derives its
    /// import edges. Returns false for an unknown path.
    pub fn set_text(&mut self, path: &Path, text: String) -> bool {
        let Some(key) = self.stored_key(path) else {
            return false;
        };
        if let Some(sf) = self.files.get_mut(&key) {
            sf.text = text;
        }
        self.rederive_edges(&key);
        true
    }

    /// Adds (or replaces) a file and re-derives its import edges.
    pub fn insert_file(&mut self, sf: SourceFile) {
        if let Some(old) = self.stored_key(&sf.path) {
            self.files.remove(&old);
            self.drop_edges_of(&old);
        }
        let path = sf.path.clone();
        self.files.insert(path.clone(), sf);
        self.rederive_edges(&path);
    }

    pub fn remove_file(&mut self, path: &Path) -> Option<SourceFile> {
        let key = self.stored_key(path)?;
        let sf = self.files.remove(&key);
        self.drop_edges_of(&key);
        self.refresh_exists();
        sf
    }

    fn drop_edges_of(&mut self, key: &Path) {
        self.imports.retain(|e| e.from != key);
        self.unresolved.retain(|(f, _)| f != key);
    }

    /// Replaces the edges of the file stored at `key`, then refreshes `exists`
    /// everywhere (the file set may have changed).
    fn rederive_edges(&mut self, key: &Path) {
        self.drop_edges_of(key);
        if let Some(sf) = self.files.get(key) {
            let (e, u) = edges_of(key, &sf.text, &|_| false);
            self.imports.extend(e);
            self.unresolved.extend(u);
        }
        self.refresh_exists();
    }

    fn refresh_exists(&mut self) {
        let lookup: HashSet<OsString> = self.files.keys().map(|p| key_of(p)).collect();
        Known::default().during(|| {
            for e in &mut self.imports {
                e.exists = target_exists(&self.root, &lookup, &e.to);
            }
        });
    }

    /// Files reachable from `root/shell.nss` through existing edges.
    pub fn reachable(&self) -> BTreeSet<PathBuf> {
        let by_key: BTreeMap<OsString, &PathBuf> =
            self.files.keys().map(|p| (key_of(p), p)).collect();
        let mut out = BTreeSet::new();
        let mut seen: HashSet<OsString> = HashSet::new();
        let Some(start) = by_key.get(&key_of(&self.root.join("shell.nss"))) else {
            return out;
        };
        let mut stack = vec![(*start).clone()];
        while let Some(f) = stack.pop() {
            if !seen.insert(key_of(&f)) {
                continue;
            }
            for e in self.imports.iter().filter(|e| e.exists && e.from == f) {
                if let Some(t) = by_key.get(&key_of(&e.to)) {
                    stack.push((*t).clone());
                }
            }
            out.insert(f);
        }
        out
    }
}
