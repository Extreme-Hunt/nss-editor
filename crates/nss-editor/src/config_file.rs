//! The config of an install whose registry value `config` names a file elsewhere: that file with what
//! it reaches. What else stands beside it can be all of a user's documents, so nothing is taken only
//! for being there.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io;
use std::path::{Component, Path, PathBuf};

use nss_model::links::leads_to_share;
use nss_model::literal::string_value;
use nss_model::project::{SourceFile, key_of};
use nss_model::schema::{ValueKind, prop_spec, section_keys};
use nss_model::{Assign, AstNode, ImageDecl, Import, PropValue, Property, Root, Section};
use nss_syntax::{SyntaxKind, SyntaxNode};

use crate::install::shown;
use crate::projects::{CONFIG, CopyReport, Listing, leads_out, require_empty, write_copy};
use crate::work::Progress;

/// Copies the config `file` to `dest` as its `shell.nss`, with the files it names by a relative path,
/// and what those that are `.nss` name in turn. Refused when an import would mean another file there,
/// and when a file outside the folder of the config is needed.
pub fn copy_config_file(file: &Path, dest: &Path, progress: &Progress) -> io::Result<CopyReport> {
    require_empty(dest)?;
    let of_config = |e: io::Error| {
        let file = shown(file).display();
        let why = format!("the config value in the registry names {file}, which {e}");
        io::Error::new(e.kind(), why)
    };
    let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else {
        return Err(of_config(refused("is no file")));
    };
    let listing = Reached::by(dir, name.as_ref(), progress).map_err(of_config)?;
    progress.expect(listing.report.files.len());
    write_copy(dir, dest, listing, progress)
}

fn refused(why: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, why.into())
}

/// The files found so far in the folder of the config, by the key of their place in it: names on
/// Windows are the same in any case.
struct Reached<'a> {
    dir: &'a Path,
    config: &'a Path,
    files: BTreeMap<OsString, PathBuf>,
    listing: Listing,
}

impl Reached<'_> {
    fn by(dir: &Path, config: &Path, progress: &Progress) -> io::Result<Listing> {
        let source = SourceFile::load_in(dir, &dir.join(config)).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => io::Error::new(e.kind(), "is not there"),
            kind => io::Error::new(kind, format!("can't be read: {e}")),
        })?;
        let mut found = Reached {
            dir,
            config,
            files: BTreeMap::new(),
            listing: Listing::default(),
        };
        let mut next = vec![(PathBuf::new(), source)];
        while let Some((folder, source)) = next.pop() {
            for name in names_in(&source) {
                progress.go_on()?;
                let Some(file) = found.add(&folder, &name)? else {
                    continue;
                };
                // One that can't be read is copied all the same: the project then says so.
                if file
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("nss"))
                    && let Ok(source) = SourceFile::load_in(dir, &dir.join(&file))
                {
                    next.push((file.parent().unwrap_or(Path::new("")).into(), source));
                }
            }
        }
        Ok(found.into_listing())
    }

    /// Adds the file that `name` means in a file of `folder`: it is one from there, or from the folder
    /// of the config. `None` when there is none, or it is known.
    fn add(&mut self, folder: &Path, named: &Named) -> io::Result<Option<PathBuf>> {
        let name = &named.path;
        for from in [folder, Path::new("")] {
            let Some(rel) = below(from, name) else {
                // Not followed when it leads to another machine, also not to see whether it is there.
                let out = self.dir.join(from).join(name);
                if from == folder && !leads_to_share(Some(self.dir), &out) && out.is_file() {
                    let why = format!("needs {name}, a file outside of its folder");
                    return Err(refused(why));
                }
                continue;
            };
            let full = self.dir.join(&rel);
            if leads_to_share(Some(self.dir), &full) {
                self.listing.report.skipped.push(rel);
                return Ok(None);
            }
            if !full.is_file() {
                continue;
            }
            let (key, config) = (key_of(&rel), key_of(self.config));
            let is_renamed = config != key_of(Path::new(CONFIG));
            if is_renamed && (key == config || key == key_of(Path::new(CONFIG))) {
                if !named.is_import {
                    return Ok(None);
                }
                let why = format!(
                    "can't become the {CONFIG} of a project: {name} is named in an import, too"
                );
                return Err(refused(why));
            }
            if key == config || self.files.contains_key(&key) {
                return Ok(None);
            }
            self.files.insert(key, rel.clone());
            return Ok(Some(rel));
        }
        Ok(None)
    }

    fn into_listing(self) -> Listing {
        let Reached {
            dir,
            config,
            files,
            mut listing,
        } = self;
        let mut dirs = BTreeMap::new();
        for file in files.values() {
            // From the top one down, without the folder of the config itself.
            let mut above: Vec<_> = file.ancestors().collect();
            above.pop();
            above.reverse();
            let links_out = above.iter().find(|part| leads_out(dir, part));
            if let Some(link) = links_out
                && !listing.report.linked.iter().any(|l| l == link)
            {
                listing.report.linked.push(link.to_path_buf());
            }
            above.pop();
            dirs.extend(above.iter().map(|d| (key_of(d), d.to_path_buf())));
        }
        // By their keys a folder comes before what is in it.
        listing.dirs = dirs.into_values().collect();
        listing.report.files = files.into_values().chain([CONFIG.into()]).collect();
        listing.report.files.sort();
        listing.config = Some(config.into());
        listing.is_writable = true;
        listing
    }
}

/// A relative path that a config names.
struct Named {
    path: String,
    /// By an import: the file is a part of the menu.
    is_import: bool,
}

/// The files `source` names by a relative path, where a file can be named: its imports, images and
/// commands. One that is put together when Shell runs it can't be known.
fn names_in(source: &SourceFile) -> Vec<Named> {
    let (root, _) = Root::parse(&source.text);
    let mut names = Vec::new();
    for node in root.syntax().descendants() {
        let import = Import::cast(node.clone());
        let is_import = import.is_some();
        let paths = match import {
            Some(import) => import.path_literal().into_iter().collect(),
            None => paths_of(node),
        };
        let paths = paths.into_iter().filter(|path| can_be_relative(path));
        names.extend(paths.map(|path| Named { path, is_import }));
    }
    names
}

/// The texts in the value of `node` that can be the path of a file.
fn paths_of(node: SyntaxNode) -> Vec<String> {
    if let Some(prop) = Property::cast(node.clone()) {
        let PropValue::Expr(value) = prop.value() else {
            return Vec::new();
        };
        let name = prop.canonical();
        return if prop_spec(&name).is_some_and(|spec| spec.value == ValueKind::Image) {
            texts_in(&value)
        } else if (name == "cmd" || name.starts_with("cmd-")) && value.kind() == SyntaxKind::LITERAL
        {
            // A text inside a function call can be anything.
            texts_in(&value)
        } else {
            Vec::new()
        };
    }
    let value = match ImageDecl::cast(node.clone()) {
        Some(image) => image.value(),
        None => Assign::cast(node).filter(is_image).and_then(|a| a.value()),
    };
    value.map(|value| texts_in(&value)).unwrap_or_default()
}

fn texts_in(value: &SyntaxNode) -> Vec<String> {
    let tokens = value.descendants_with_tokens();
    tokens
        .filter_map(|t| string_value(t.into_token()?.text()))
        .collect()
}

/// Whether `assign` sets a picture of the theme. In an imported file the outer sections of its key can
/// be those around the import.
fn is_image(assign: &Assign) -> bool {
    let sections = assign.syntax().ancestors().filter_map(Section::cast);
    let mut sections: Vec<_> = sections.map(|section| section.key()).collect();
    sections.reverse();
    let mut key = sections.concat();
    key.extend(assign.key());
    if key.first().is_some_and(|first| first == "theme") {
        key.remove(0);
    }
    let mut images = section_keys("theme")
        .iter()
        .filter(|spec| spec.value == ValueKind::Image);
    images.any(|spec| {
        let known: Vec<_> = spec.path.split('.').collect();
        !key.is_empty() && known.ends_with(&key.iter().map(String::as_str).collect::<Vec<_>>())
    })
}

fn can_be_relative(text: &str) -> bool {
    let path = Path::new(text);
    // Windows drops a space or dot at the end of a name, so that would be another name of a file.
    let is_exact = |part: &str| matches!(part, "." | "..") || !part.ends_with([' ', '.']);
    !text.contains([':', '%', '*', '?', '"', '<', '>', '|', '\n'])
        && !path.has_root()
        && path.file_name().is_some()
        && text.split(['/', '\\']).all(is_exact)
}

/// The place `name` means in `folder`, both below the same folder. `None` when it leads out of that.
fn below(folder: &Path, name: &str) -> Option<PathBuf> {
    let mut out = folder.to_path_buf();
    for part in Path::new(name).components() {
        match part {
            Component::Normal(part) => out.push(part),
            Component::ParentDir if out.pop() => {}
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(out)
}
