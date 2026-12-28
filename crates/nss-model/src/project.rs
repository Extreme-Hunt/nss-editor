//! Encoding-preserving source files and the project import graph.

use crate::ast::{AstNode, Import};
use crate::files::replace;
use crate::links::{Known, leads_to_share, refused};
use crate::source_text::SourceText;
use rowan::TextRange;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf, Prefix};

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
    pub text: SourceText,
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
            text: text.into(),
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

    /// Replaces the file (see [`replace`]). A link is followed, never replaced.
    pub fn save(&self) -> io::Result<()> {
        let is_link = std::fs::symlink_metadata(&self.path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        let target = match is_link {
            true => std::fs::canonicalize(&self.path)?,
            false => self.path.clone(),
        };
        replace(&target, &self.encode())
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
    /// Files join and leave with [`Project::insert_file`] and [`Project::remove_file`] only.
    pub files: BTreeMap<PathBuf, SourceFile>,
    /// The path in `files` of each [`key_of`].
    by_key: HashMap<OsString, PathBuf>,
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
            by_key: self.by_key.clone(),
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

/// Says that the folder `dir` of a project is gone.
pub fn not_there(dir: &Path) -> String {
    format!(
        "the folder {} is not there; it was renamed, moved or deleted",
        dir.display()
    )
}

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
fn target_exists(root: &Path, by_key: &HashMap<OsString, PathBuf>, to: &Path) -> bool {
    by_key.contains_key(&key_of(to)) || (!is_unchecked_target(root, to) && to.is_file())
}

fn keys_of(files: &BTreeMap<PathBuf, SourceFile>) -> HashMap<OsString, PathBuf> {
    files.keys().map(|p| (key_of(p), p.clone())).collect()
}

/// Import edges and unresolvable imports of one file's `text`; `exists`
/// decides whether a resolved target is present.
fn edges_of(
    path: &Path,
    text: &SourceText,
    exists: &dyn Fn(&Path) -> bool,
) -> (Vec<ImportEdge>, Vec<(PathBuf, TextRange)>) {
    let ast = text.root();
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

        let by_key = keys_of(&files);
        let shell_key = key_of(&root.join("shell.nss"));
        if !by_key.contains_key(&shell_key) {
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
                let (e, u) = edges_of(path, &sf.text, &|to| target_exists(&root, &by_key, to));
                imports.extend(e);
                unresolved.extend(u);
            }
        });
        Ok(Project {
            root,
            files,
            by_key,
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
            by_key: HashMap::new(),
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
        project.by_key = keys_of(&project.files);
        for edge in &mut project.imports {
            edge.exists = project.by_key.contains_key(&key_of(&edge.to));
        }
        Ok(Some(project))
    }

    /// The stored key of `path` (case-insensitive on Windows).
    fn stored_key(&self, path: &Path) -> Option<&PathBuf> {
        self.by_key.get(&key_of(path))
    }

    pub fn file(&self, path: &Path) -> Option<&SourceFile> {
        // Most ask with the path as it is stored.
        self.files
            .get(path)
            .or_else(|| self.files.get(self.stored_key(path)?))
    }

    /// The file the import `imp` written in `from` means, when the project has it.
    pub fn imported(&self, from: &Path, imp: &Import) -> Option<&SourceFile> {
        self.file(&resolve_import(from.parent()?, &imp.path_literal()?)?)
    }

    /// Replaces a known file's text (keeping its encoding) and re-derives its
    /// import edges. Returns false for an unknown path.
    pub fn set_text(&mut self, path: &Path, text: impl Into<SourceText>) -> bool {
        let Some(key) = self.stored_key(path).cloned() else {
            return false;
        };
        if let Some(sf) = self.files.get_mut(&key) {
            sf.text = text.into();
        }
        self.rederive_edges(&key);
        true
    }

    /// Adds (or replaces) a file and re-derives its import edges.
    pub fn insert_file(&mut self, sf: SourceFile) {
        if let Some(old) = self.stored_key(&sf.path).cloned() {
            self.files.remove(&old);
            self.drop_edges_of(&old);
        }
        let path = sf.path.clone();
        self.by_key.insert(key_of(&path), path.clone());
        self.files.insert(path.clone(), sf);
        self.rederive_edges(&path);
    }

    pub fn remove_file(&mut self, path: &Path) -> Option<SourceFile> {
        let key = self.by_key.remove(&key_of(path))?;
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
        Known::default().during(|| {
            for e in &mut self.imports {
                e.exists = target_exists(&self.root, &self.by_key, &e.to);
            }
        });
    }

    /// Files reachable from `root/shell.nss` through existing edges.
    pub fn reachable(&self) -> BTreeSet<PathBuf> {
        let mut targets: HashMap<&Path, Vec<&Path>> = HashMap::new();
        for e in self.imports.iter().filter(|e| e.exists) {
            targets.entry(&e.from).or_default().push(&e.to);
        }
        let mut out = BTreeSet::new();
        let mut stack: Vec<&PathBuf> = self
            .stored_key(&self.root.join("shell.nss"))
            .into_iter()
            .collect();
        while let Some(f) = stack.pop() {
            if out.contains(f) {
                continue;
            }
            let next = targets.remove(f.as_path()).unwrap_or_default();
            stack.extend(next.into_iter().filter_map(|to| self.stored_key(to)));
            out.insert(f.clone());
        }
        out
    }
}
