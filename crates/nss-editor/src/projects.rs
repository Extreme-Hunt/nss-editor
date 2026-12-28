//! Creating, copying and exporting projects, and the window title. No dialogs here: the
//! menu asks for the paths and calls these.
//!
//! A project's files are read through links (a junctioned subfolder is followed) but only
//! real files and folders are ever written, so a copy never points back into its source.

use std::collections::HashSet;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use nss_model::files::is_temp;
use nss_model::links::leads_to_share;
use nss_model::project::relative;
use zip::write::SimpleFileOptions;

use crate::install::state::{is_of_config, is_protected};
use crate::install::{EntryState, entry_state, linked_project, links_to, shown};
use crate::work::Progress;

/// Folders that belong to tooling, not to the project: never copied or exported.
const SKIPPED_NAMES: [&str; 2] = [".nss-editor", ".git"];

/// The file Shell starts with.
pub(crate) const CONFIG: &str = "shell.nss";

const TEMPLATE: &str = "\
settings
{
}

// import 'imports/example.nss'

item(title='Example item' cmd='cmd.exe')
";

/// What a copy or export did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CopyReport {
    /// The files written, relative to the project root.
    pub files: Vec<PathBuf>,
    /// Entries left out (relative to the project root): link cycles, unreadable links and those to
    /// another machine.
    pub skipped: Vec<PathBuf>,
    /// Links whose content comes from outside of the project (relative to its root). What they lead
    /// to is in the copy like everything else.
    pub linked: Vec<PathBuf>,
    /// What [`copy_config`] found that is neither of the config nor one of Shell's programs.
    pub left_out: Vec<String>,
}

fn invalid(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg.into())
}

/// The title for the window: the project folder's name, `(active)` when Shell loads this
/// project, `•` when a file has unsaved changes.
pub fn window_title(root: Option<&Path>, active: bool, dirty: bool) -> String {
    let Some(root) = root else {
        return "NSS Editor".to_string();
    };
    let name = root.file_name().map_or_else(
        || root.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    let mut title = format!("NSS Editor — {name}");
    if active {
        title.push_str(" (active)");
    }
    if dirty {
        title.push_str(" •");
    }
    title
}

/// Whether two paths are the same folder, compared after `canonicalize` (as given when
/// one cannot be resolved).
pub fn same_folder(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Writes the template project into `dest` (created when missing); `dest` must be empty. What it
/// made, to be taken away when the project isn't wanted after all; it is when this fails.
pub fn new_project(dest: &Path) -> io::Result<Made> {
    require_empty(dest)?;
    let mut made = Made::default();
    let result = made.template(dest);
    if let Err(e) = result {
        made.take_away();
        return Err(e);
    }
    Ok(made)
}

/// Copies every file under `src` (but not the temp files of unfinished saves) into `dest` as
/// real files and folders. When it fails or is stopped, what it wrote is taken away again.
pub fn copy_project(src: &Path, dest: &Path, progress: &Progress) -> io::Result<CopyReport> {
    let src = real(src)?;
    check_destination(&src, dest)?;
    let listing = list(&src, progress)?;
    write_copy(&src, dest, listing, progress)
}

/// Copies the config in Shell's folder `src` into `dest`, to be a project of its own: `shell.nss`
/// and what stands beside it for it, but no program of Shell's. `src` is only read. Links there
/// become real files, so what is in a project it was linked to is in the copy.
pub fn copy_config(src: &Path, dest: &Path, progress: &Progress) -> io::Result<CopyReport> {
    let src = real(src)?;
    check_destination(&src, dest)?;
    let mut listing = Listing::default();
    let mut entries: Vec<_> = fs::read_dir(&src)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    let mut ancestors = HashSet::from([src.clone()]);
    for entry in entries {
        let name = entry.file_name();
        let text = name.to_string_lossy();
        // Not one of its links is followed to another machine, also not to see what it is.
        let is_share = entry.file_type()?.is_symlink() && leads_to_share(Some(&src), &entry.path());
        let is_dir = !is_share && entry.path().is_dir();
        if !is_share && !is_of_config(&text, is_dir) {
            if !is_protected(&text) && !is_temp(&text) {
                listing.report.left_out.push(text.into_owned());
            }
            continue;
        }
        add_entry(
            &src,
            name.into(),
            &entry,
            &mut ancestors,
            &mut listing,
            progress,
        )?;
    }
    let is_config = |file: &PathBuf| file.as_os_str().eq_ignore_ascii_case(CONFIG);
    if !listing.report.files.iter().any(is_config) {
        let why = format!("{} has no {CONFIG} that can be read", shown(&src).display());
        return Err(io::Error::new(io::ErrorKind::NotFound, why));
    }
    leave_out_applied(&src, &mut listing.report.linked, &entry_state);
    listing.is_writable = true;
    progress.expect(listing.report.files.len());
    write_copy(&src, dest, listing, progress)
}

/// Takes the links that Apply made out of `linked`, those in the install folder `src`: they all lead to
/// one project, which is no news. Any other link is.
fn leave_out_applied(src: &Path, linked: &mut Vec<PathBuf>, state: &dyn Fn(&Path) -> EntryState) {
    let Some(project) = linked_project(src, state) else {
        return;
    };
    linked.retain(|rel| {
        let now = state(&src.join(rel));
        let is_dir = matches!(now, EntryState::Link { dir: true, .. });
        rel.components().count() > 1 || !links_to(src, &now, &project.join(rel), is_dir)
    });
}

/// Copies the backup `src`, of entries of the install, as a project the user can edit. The backup
/// itself keeps the permissions its entries had in the install, normally read-only for the user; a
/// copy made here, not as administrator, takes the folder's.
pub fn copy_backup(src: &Path, dest: &Path, progress: &Progress) -> io::Result<CopyReport> {
    let src = real(src)?;
    check_destination(&src, dest)?;
    let mut listing = list(&src, progress)?;
    listing.is_writable = true;
    write_copy(&src, dest, listing, progress)
}

/// The folder `src` to copy, by its real path.
fn real(src: &Path) -> io::Result<PathBuf> {
    let named = |e: io::Error| io::Error::new(e.kind(), format!("{}: {e}", src.display()));
    src.canonicalize().map_err(named)
}

/// `e` with the name of the file or folder `rel` it is about, as the project has it.
fn about(rel: &Path) -> impl Fn(io::Error) -> io::Error {
    let name = relative(Path::new(""), rel);
    move |e| match name.is_empty() {
        // The folder that is copied, which the user has just chosen.
        true => e,
        false => io::Error::new(e.kind(), format!("{name}: {e}")),
    }
}

/// Copies what is listed; when that fails or is stopped, what it wrote is taken away again.
pub(crate) fn write_copy(
    src: &Path,
    dest: &Path,
    listing: Listing,
    progress: &Progress,
) -> io::Result<CopyReport> {
    let mut made = Made::default();
    let result = made.copy_of(src, dest, &listing, progress);
    if result.is_err() {
        made.take_away();
    }
    result.map(|()| listing.report)
}

/// The files and folders made so far.
#[derive(Default)]
pub struct Made {
    files: Vec<PathBuf>,
    dirs: Vec<PathBuf>,
}

impl Made {
    /// Makes `dest` and what is missing on the way there.
    fn folder(&mut self, dest: &Path) -> io::Result<()> {
        let missing = dest.ancestors().take_while(|dir| !dir.exists());
        let missing: Vec<_> = missing.map(Path::to_path_buf).collect();
        for dir in missing.into_iter().rev() {
            fs::create_dir(&dir)?;
            self.dirs.push(dir);
        }
        Ok(())
    }

    fn template(&mut self, dest: &Path) -> io::Result<()> {
        self.folder(&dest.join("imports"))?;
        self.folder(&dest.join("themes"))?;
        let file = dest.join("shell.nss");
        let mut shell = fs::File::create_new(&file)?;
        self.files.push(file);
        shell.write_all(TEMPLATE.as_bytes())
    }

    fn copy_of(
        &mut self,
        src: &Path,
        dest: &Path,
        listing: &Listing,
        progress: &Progress,
    ) -> io::Result<()> {
        self.folder(dest)?;
        for dir in &listing.dirs {
            let to = dest.join(dir);
            fs::create_dir(&to).map_err(about(dir))?;
            self.dirs.push(to);
        }
        for file in &listing.report.files {
            progress.go_on()?;
            let to = dest.join(file);
            // It was empty: another program's file is neither written over nor taken away.
            if to.exists() {
                return Err(invalid(format!("{} is there already", to.display())));
            }
            self.files.push(to.clone());
            let from = match &listing.config {
                Some(config) if file == Path::new(CONFIG) => config,
                _ => file,
            };
            // `fs::copy` reads through a link and writes a regular file.
            fs::copy(src.join(from), &to).map_err(about(from))?;
            if listing.is_writable {
                clear_read_only(&to).map_err(about(file))?;
            }
            progress.step();
        }
        progress.finish()
    }

    /// Deletes them, but no folder that holds something else.
    pub(crate) fn take_away(self) {
        for file in &self.files {
            // It keeps a file from being deleted.
            let _ = clear_read_only(file);
            let _ = fs::remove_file(file);
        }
        for dir in self.dirs.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
    }
}

/// The read-only attribute is copied along with a file.
fn clear_read_only(file: &Path) -> io::Result<()> {
    let mut permissions = fs::metadata(file)?.permissions();
    if permissions.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(file, permissions)?;
    }
    Ok(())
}

/// The same file set as [`copy_project`], deflated into a zip with `/` separated paths. It is
/// written beside `zip_path` and renamed at the end: when it fails or is stopped, an earlier zip
/// stays as it was.
pub fn export_zip(src: &Path, zip_path: &Path, progress: &Progress) -> io::Result<CopyReport> {
    let src = real(src)?;
    if resolve_future(zip_path)?.starts_with(&src) {
        return Err(invalid("the zip would be inside the project"));
    }
    let listing = list(&src, progress)?;
    // One that was cancelled may not have deleted its own yet.
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let part = zip_path.with_added_extension(format!(
        "{}.{}.part",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let result = write_zip(&src, &listing.report.files, &part, progress)
        .and_then(|()| progress.finish())
        .and_then(|()| fs::rename(&part, zip_path));
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result.map(|()| listing.report)
}

fn write_zip(src: &Path, files: &[PathBuf], to: &Path, progress: &Progress) -> io::Result<()> {
    let mut zip = zip::ZipWriter::new(fs::File::create(to)?);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for file in files {
        progress.go_on()?;
        let name: Vec<_> = file
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect();
        zip.start_file(name.join("/"), options)
            .map_err(io::Error::other)
            .map_err(about(file))?;
        zip.write_all(&fs::read(src.join(file)).map_err(about(file))?)?;
        progress.step();
    }
    zip.finish().map_err(io::Error::other)?.sync_all()
}

pub(crate) fn require_empty(dest: &Path) -> io::Result<()> {
    match fs::read_dir(dest) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                return Err(invalid(format!("{} is not empty", dest.display())));
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// `dest` must be empty and neither the source, inside it, nor contain it. Compared after
/// resolving every link on the way, so a linked folder on the path to `dest` that leads into
/// `src` is caught as "inside".
fn check_destination(src: &Path, dest: &Path) -> io::Result<()> {
    require_empty(dest)?;
    let dest = resolve_future(dest)?;
    if dest == src {
        return Err(invalid("the destination is the folder that is copied"));
    }
    if dest.starts_with(src) {
        return Err(invalid(
            "the destination is inside the folder that is copied",
        ));
    }
    if src.starts_with(&dest) {
        return Err(invalid(
            "the folder that is copied is inside the destination",
        ));
    }
    Ok(())
}

/// `path` made absolute with its deepest existing part canonicalized, so a path that does not
/// exist yet still resolves through the links above it.
fn resolve_future(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    let mut rest = Vec::new();
    let mut base = path.as_path();
    loop {
        match base.canonicalize() {
            Ok(mut resolved) => {
                resolved.extend(rest.iter().rev());
                return Ok(resolved);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let (Some(parent), Some(name)) = (base.parent(), base.file_name()) else {
                    return Err(e);
                };
                rest.push(name.to_os_string());
                base = parent;
            }
            Err(e) => return Err(e),
        }
    }
}

#[derive(Default)]
pub(crate) struct Listing {
    pub dirs: Vec<PathBuf>,
    pub report: CopyReport,
    /// The file that becomes `shell.nss`, when it has another name.
    pub config: Option<PathBuf>,
    /// The copy is to be edited, whatever the files are now.
    pub is_writable: bool,
}

/// Whether `rel` is a link in `root` to somewhere else.
pub(crate) fn leads_out(root: &Path, rel: &Path) -> bool {
    let (full, real) = (root.join(rel), root.canonicalize());
    let is_link = fs::symlink_metadata(&full).is_ok_and(|m| m.is_symlink());
    is_link && !matches!((full.canonicalize(), real), (Ok(to), Ok(root)) if to.starts_with(&root))
}

/// Every folder and file under `src` (canonical), links followed.
fn list(src: &Path, progress: &Progress) -> io::Result<Listing> {
    let mut listing = Listing::default();
    let mut ancestors = HashSet::from([src.to_path_buf()]);
    walk(src, Path::new(""), &mut ancestors, &mut listing, progress)?;
    progress.expect(listing.report.files.len());
    Ok(listing)
}

fn walk(
    root: &Path,
    rel: &Path,
    ancestors: &mut HashSet<PathBuf>,
    out: &mut Listing,
    progress: &Progress,
) -> io::Result<()> {
    progress.go_on()?;
    let entries = fs::read_dir(root.join(rel)).and_then(|entries| entries.collect());
    let mut entries: Vec<_> = entries.map_err(about(rel))?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name();
        if SKIPPED_NAMES.iter().any(|s| name.eq_ignore_ascii_case(s))
            || is_temp(&name.to_string_lossy())
        {
            continue;
        }
        add_entry(root, rel.join(&name), &entry, ancestors, out, progress)?;
    }
    Ok(())
}

/// Lists the file or folder `entry`, which is at `rel` in `root`, with all that is in it.
fn add_entry(
    root: &Path,
    rel: PathBuf,
    entry: &fs::DirEntry,
    ancestors: &mut HashSet<PathBuf>,
    out: &mut Listing,
    progress: &Progress,
) -> io::Result<()> {
    let full = root.join(&rel);
    let is_link = entry.file_type().map_err(about(&rel))?.is_symlink();
    if is_link && leads_to_share(Some(root), &full) {
        out.report.skipped.push(rel);
        return Ok(());
    }
    // `metadata` follows links; a broken one cannot be read, so it is left out.
    let Ok(meta) = fs::metadata(&full) else {
        out.report.skipped.push(rel);
        return Ok(());
    };
    if meta.is_dir() {
        let Ok(real) = full.canonicalize() else {
            out.report.skipped.push(rel);
            return Ok(());
        };
        // A folder that resolves to one we are already inside is a cycle, and so is one
        // that holds the whole project (a link to a parent of it).
        if root.starts_with(&real) || !ancestors.insert(real.clone()) {
            out.report.skipped.push(rel);
            return Ok(());
        }
        if is_link && !real.starts_with(root) {
            out.report.linked.push(rel.clone());
        }
        out.dirs.push(rel.clone());
        walk(root, &rel, ancestors, out, progress)?;
        ancestors.remove(&real);
    } else if meta.is_file() {
        if is_link && !full.canonicalize().is_ok_and(|real| real.starts_with(root)) {
            out.report.linked.push(rel.clone());
        }
        out.report.files.push(rel);
    } else {
        out.report.skipped.push(rel);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_links_that_apply_did_not_make_are_news() {
        let td = tempfile::tempdir().unwrap();
        let (install, project) = (td.path().join("Shell"), td.path().join("project"));
        let other = td.path().join("other");
        for dir in [&install, &project, &other] {
            fs::create_dir(dir).unwrap();
        }
        let link = |target: PathBuf, dir| EntryState::Link { target, dir };
        let state = |path: &Path| match path.file_name().unwrap().to_str().unwrap() {
            "shell.nss" => link(project.join("shell.nss"), false),
            "imports" => link(project.join("imports"), true),
            "themes" => link(other.join("themes"), true),
            "x" => link(project.join("x"), true),
            _ => EntryState::Missing,
        };
        let all = ["imports", "imports/x", "shell.nss", "themes"].map(PathBuf::from);
        let mut linked = all.to_vec();
        leave_out_applied(&install, &mut linked, &state);
        assert_eq!(linked, ["imports/x", "themes"].map(PathBuf::from));
        // The shell.nss of the install is its own: Apply made none of them.
        let mut linked = all.to_vec();
        leave_out_applied(&install, &mut linked, &|_| EntryState::RealFile);
        assert_eq!(linked, all);
    }
}
