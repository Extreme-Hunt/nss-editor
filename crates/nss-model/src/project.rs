//! Encoding-preserving source files and the project import graph.

use crate::ast::{AstNode, Import, Root};
use rowan::TextRange;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf};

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
    /// target. Symlinks are followed (never replaced). A failing rename (for
    /// example a read-only or locked target) is returned as-is.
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
        let tmp = dir.join(format!(".{name}.{}.nss-tmp", std::process::id()));
        let result = (|| {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)?;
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
    pub exists: bool,
}

#[derive(Debug)]
pub struct Project {
    pub root: PathBuf,
    pub files: BTreeMap<PathBuf, SourceFile>,
    pub imports: Vec<ImportEdge>,
    pub unresolved: Vec<(PathBuf, TextRange)>,
}

/// Comparison key: case-insensitive on Windows (NTFS), exact elsewhere.
fn key_of(p: &Path) -> OsString {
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
fn normalize(p: &Path) -> PathBuf {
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

fn resolve_import(importing_dir: &Path, literal: &str) -> Option<PathBuf> {
    if literal.is_empty() || literal.contains('@') {
        return None;
    }
    let sep = if cfg!(windows) { '/' } else { '\\' };
    let rel = expand_env(literal).replace(sep, std::path::MAIN_SEPARATOR_STR);
    Some(normalize(&importing_dir.join(rel)))
}

fn walk(
    dir: &Path,
    visited: &mut HashSet<PathBuf>,
    files: &mut BTreeMap<PathBuf, SourceFile>,
) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        // `metadata` follows symlinks; dangling links are skipped.
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            let name = entry.file_name();
            if name == ".nss-editor" || name == ".git" {
                continue;
            }
            if visited.insert(std::fs::canonicalize(&path)?) {
                walk(&path, visited, files)?;
            }
        } else if meta.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("nss"))
        {
            let sf = SourceFile::load(&path)?;
            files.insert(path, sf);
        }
    }
    Ok(())
}

impl Project {
    pub fn open(root: &Path) -> io::Result<Project> {
        let root = std::path::absolute(root)?;
        let mut visited = HashSet::new();
        visited.insert(std::fs::canonicalize(&root)?);
        let mut files = BTreeMap::new();
        walk(&root, &mut visited, &mut files)?;

        let lookup: HashSet<OsString> = files.keys().map(|p| key_of(p)).collect();
        if !lookup.contains(&key_of(&root.join("shell.nss"))) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "shell.nss not found in project root",
            ));
        }

        let mut imports = Vec::new();
        let mut unresolved = Vec::new();
        for (path, sf) in &files {
            let (ast, _) = Root::parse(&sf.text);
            let dir = path.parent().unwrap_or(&root);
            for imp in ast.syntax().descendants().filter_map(Import::cast) {
                let range = imp.syntax().text_range();
                match imp.path_literal().and_then(|lit| resolve_import(dir, &lit)) {
                    None => unresolved.push((path.clone(), range)),
                    Some(to) => {
                        let exists = lookup.contains(&key_of(&to)) || to.is_file();
                        imports.push(ImportEdge {
                            from: path.clone(),
                            to,
                            range,
                            partial: imp.is_partial(),
                            lang: imp.is_lang(),
                            exists,
                        });
                    }
                }
            }
        }
        Ok(Project {
            root,
            files,
            imports,
            unresolved,
        })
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
