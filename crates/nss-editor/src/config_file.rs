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
use nss_model::{Root, ast::AstNode};

use crate::install::shown;
use crate::projects::{CONFIG, CopyReport, Listing, leads_out, require_empty, write_copy};
use crate::work::Progress;

/// Copies the config `file` to `dest` as its `shell.nss`, with the files it names by a relative path,
/// and what those that are `.nss` name in turn. Refused when a name would mean another file there, or
/// none.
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
    fn add(&mut self, folder: &Path, name: &str) -> io::Result<Option<PathBuf>> {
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
                let why = format!(
                    "can't become the {CONFIG} of a project: {name} is named in the config, too"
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

/// The texts in `source` that can name a file by a relative path. One that is put together when Shell
/// runs it can't be known.
fn names_in(source: &SourceFile) -> Vec<String> {
    let (root, _) = Root::parse(&source.text);
    let tokens = root.syntax().descendants_with_tokens();
    let texts = tokens.filter_map(|t| string_value(t.into_token()?.text()));
    let can_be = |text: &String| {
        let path = Path::new(text);
        !text.is_empty()
            && !text.contains([':', '%', '*', '?', '"', '<', '>', '|', '\n'])
            && !path.has_root()
            && path.file_name().is_some()
    };
    texts.filter(can_be).collect()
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
