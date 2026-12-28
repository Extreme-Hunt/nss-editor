//! Replacing a file so that neither a crash nor a power cut leaves half of one: the project's
//! files and the editor's own are saved this way.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// `FILE_ATTRIBUTE_HIDDEN | SYSTEM | ARCHIVE | NOT_CONTENT_INDEXED`: what [`replace`] carries over.
#[cfg(windows)]
const KEPT_ATTRIBUTES: u32 = 0x2 | 0x4 | 0x20 | 0x2000;

/// How old a temp file must be to count as left behind by a crash: a write takes moments, and
/// another editor may be in the middle of one.
const STALE_TEMP: Duration = Duration::from_secs(60);

fn invalid(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, msg.to_string())
}

/// Puts `bytes` in the place of `target`: written to a temp file next to it and flushed to the
/// disk, then renamed over it. The target's attributes (hidden, system) are kept; its own access
/// rules and hard links are not. After a failure (for example a read-only or locked target) it is
/// as it was. Its folder has to be there.
pub fn replace(target: &Path, bytes: &[u8]) -> io::Result<()> {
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
        if let Ok(meta) = std::fs::metadata(target) {
            use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
            options.attributes(meta.file_attributes() & KEPT_ATTRIBUTES);
        }
        let mut f = options.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, target)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Whether `name` is one [`replace`] gives its temp file: `.<name>.<pid>.<n>.nss-tmp`.
pub fn is_temp(name: &str) -> bool {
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

/// Deletes the temp files a crash during a write left in `dir`. What can't be read or deleted
/// is left alone.
pub fn remove_stale_temps(dir: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let stale = || {
            let meta = entry.metadata().ok()?;
            Some(meta.is_file() && meta.modified().ok()?.elapsed().ok()? > STALE_TEMP)
        };
        if is_temp(&entry.file_name().to_string_lossy()) && stale() == Some(true) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Renames the damaged file `path` to its name with `.bad` (or `.bad.1`, …: never onto an earlier
/// one), so that a new one can be written without losing what is in it. Its new path.
pub fn move_aside(path: &Path) -> io::Result<PathBuf> {
    let to = (0..1000)
        .map(|n| match n {
            0 => path.with_added_extension("bad"),
            n => path.with_added_extension(format!("bad.{n}")),
        })
        .find(|to| std::fs::symlink_metadata(to).is_err())
        .ok_or_else(|| {
            io::Error::other(format!("there are too many copies of {}", path.display()))
        })?;
    std::fs::rename(path, &to)?;
    Ok(to)
}
