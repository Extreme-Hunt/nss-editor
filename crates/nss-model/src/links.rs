//! Where links lead. A link in a project someone else made can name a file share of theirs: only
//! looking at it would make Windows sign in there, and could stall for as long as the network
//! takes. So the steps of a path are read as links first, which stays on this machine, and one that
//! leads to a share is not followed. Links to local files and folders are, and so are those that
//! stay on the share the project itself is on.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Component, Path, PathBuf, Prefix};

use crate::project::{key_of, normalize};

/// As many links as Windows follows in one path.
const MAX_LINKS: usize = 63;

/// Asks the machine about links and drives; tests answer in its place.
struct Machine<'a> {
    read_link: &'a dyn Fn(&Path) -> Option<PathBuf>,
    /// Whether a drive letter is a mapped share (or unknown).
    is_mapped: &'a dyn Fn(u8) -> bool,
    /// Where a folder really is, links followed; only asked of the one the user opened.
    really: &'a dyn Fn(&Path) -> Option<PathBuf>,
}

const THIS_MACHINE: Machine = Machine {
    read_link: &link_target,
    is_mapped: &is_mapped,
    really: &|p| std::fs::canonicalize(p).ok(),
};

// What [`Known::during`] knows of on this thread, if one is at work.
thread_local! {
    static KNOWN: RefCell<Option<Links>> = RefCell::default();
}

/// The paths asked about, by [`key_of`], and what those that are links lead to.
type Links = HashMap<OsString, Option<PathBuf>>;

/// Remembers which paths are links. Each path is checked from the drive down, so many in the same
/// folders ask about those again and again.
#[derive(Default)]
pub struct Known(Links);

impl Known {
    /// Does `work`, in which [`leads_to_share`] asks once about each path. A link made meanwhile
    /// may go unseen, so this is for one walk of a folder or one build.
    pub fn during<T>(&mut self, work: impl FnOnce() -> T) -> T {
        /// Puts back what was there, also when `work` panics.
        struct Back<'a>(&'a mut Links, Option<Links>);
        impl Drop for Back<'_> {
            fn drop(&mut self) {
                *self.0 = KNOWN.replace(self.1.take()).unwrap_or_default();
            }
        }
        let before = KNOWN.replace(Some(std::mem::take(&mut self.0)));
        let _back = Back(&mut self.0, before);
        work()
    }
}

/// What `path` leads to when it is a link, without following it.
fn link_target(path: &Path) -> Option<PathBuf> {
    let look = || {
        let is_link = |m: std::fs::Metadata| m.file_type().is_symlink();
        let found = std::fs::symlink_metadata(path).is_ok_and(is_link);
        found.then(|| std::fs::read_link(path).ok()).flatten()
    };
    KNOWN.with_borrow_mut(|known| match known {
        Some(known) => known.entry(key_of(path)).or_insert_with(look).clone(),
        None => look(),
    })
}

/// Whether looking at `path` would follow a link to a file share (or device) other than the one
/// `path` names itself. `root` is the folder the user opened, if there is one: the share that is on
/// is theirs too, and so are the links on the way to it.
pub fn leads_to_share(root: Option<&Path>, path: &Path) -> bool {
    follow(root, path, &THIS_MACHINE)
}

/// Whether `path` is on another computer (or a device), by its name or through a link on the way.
pub fn is_elsewhere(path: &Path) -> bool {
    let is_named = |p: PathBuf| place(&p, &THIS_MACHINE) != Place::Local;
    std::path::absolute(path).is_ok_and(is_named) || leads_to_share(None, path)
}

/// Whether `path` is a folder, or a link to a share that says it is one.
pub fn is_folder(root: &Path, path: &Path) -> bool {
    if !leads_to_share(Some(root), path) {
        return path.is_dir();
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt;
        std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink_dir())
    }
    #[cfg(not(windows))]
    false
}

/// The error of a file or folder that is not looked at because of [`leads_to_share`].
pub fn refused() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "it is a link to a network folder, which is not followed",
    )
}

/// Where a path is, as far as its first part says.
#[derive(PartialEq, Eq)]
enum Place {
    Local,
    Remote(OsString),
}

fn place(path: &Path, machine: &Machine) -> Place {
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return Place::Local;
    };
    let mapped = |letter: u8| match (machine.is_mapped)(letter) {
        true => Place::Remote(format!("{}:", letter.to_ascii_lowercase() as char).into()),
        false => Place::Local,
    };
    let share = |server: &OsStr, name: &OsStr| {
        let whole = Path::new(server).join(name);
        Place::Remote(whole.to_string_lossy().to_lowercase().into())
    };
    match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => mapped(letter),
        // A drive without a letter, as a folder that a drive is mounted in leads to.
        Prefix::Verbatim(name) if name.to_string_lossy().starts_with("Volume{") => Place::Local,
        Prefix::UNC(server, name) | Prefix::VerbatimUNC(server, name) => share(server, name),
        Prefix::Verbatim(_) | Prefix::DeviceNS(_) => {
            Place::Remote(prefix.as_os_str().to_ascii_lowercase())
        }
    }
}

fn follow(root: Option<&Path>, path: &Path, machine: &Machine) -> bool {
    let Ok(path) = std::path::absolute(path) else {
        return false;
    };
    let root = root.and_then(|r| std::path::absolute(r).ok());
    let root_key = root.as_deref().map(|r| PathBuf::from(key_of(r)));
    let own = place(&path, machine);
    let is_users = |to: &Place| {
        let of_root = || Some(place(root.as_deref()?, machine));
        let really = || Some(place(&(machine.really)(root.as_deref()?)?, machine));
        *to == own || Some(to) == of_root().as_ref() || Some(to) == really().as_ref()
    };
    let mut links = 0;
    let mut readings = vec![path];
    while let Some(path) = readings.pop() {
        // The parts still to go, the next one last.
        let mut rest = parts(&path);
        let mut at = PathBuf::new();
        while let Some(part) = rest.pop() {
            if part == ".." {
                at.pop();
                continue;
            }
            at.push(&part);
            let is_way_to_root = root_key
                .as_ref()
                .is_some_and(|r| r.starts_with(key_of(&at)));
            if at.file_name().is_none() || is_way_to_root {
                continue;
            }
            let Some(target) = (machine.read_link)(&at) else {
                continue;
            };
            links += 1;
            at.pop();
            let mut next = at.join(target);
            let to = place(&next, machine);
            if links > MAX_LINKS || (to != Place::Local && !is_users(&to)) {
                return true;
            }
            next.extend(rest.iter().rev());
            // Windows takes a `..` off as text, other programs follow the link before it first.
            let as_text = normalize(&next);
            if as_text != next {
                readings.push(as_text);
            }
            rest = parts(&next);
            at = PathBuf::new();
        }
    }
    false
}

/// The parts of `path`, the first one last.
fn parts(path: &Path) -> Vec<OsString> {
    let parts = path.components().filter(|c| *c != Component::CurDir);
    parts.rev().map(|c| c.as_os_str().to_owned()).collect()
}

/// `GetDriveTypeW`: what the drive with that letter is. Only looks at what is connected.
#[cfg(windows)]
pub fn drive_type(letter: u8) -> u32 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDriveTypeW(root: *const u16) -> u32;
    }
    let root = [u16::from(letter), u16::from(b':'), u16::from(b'\\'), 0];
    // SAFETY: `root` is a NUL-terminated UTF-16 string that outlives the call; the call only
    // reads it and looks up the drive's type.
    unsafe { GetDriveTypeW(root.as_ptr()) }
}

fn is_mapped(letter: u8) -> bool {
    #[cfg(windows)]
    {
        const DRIVE_UNKNOWN: u32 = 0;
        const DRIVE_REMOTE: u32 = 4;
        matches!(drive_type(letter), DRIVE_UNKNOWN | DRIVE_REMOTE)
    }
    #[cfg(not(windows))]
    {
        let _ = letter;
        false
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// The answer for `path` in the project `C:\p` with these links; `Z:` is a mapped share.
    fn leads(links: &[(&str, &str)], root: &str, path: &str) -> bool {
        let read_link = |p: &Path| {
            let is_it = |(from, _): &&(&str, &str)| key_of(Path::new(from)) == key_of(p);
            Some(PathBuf::from(links.iter().find(is_it)?.1))
        };
        let machine = Machine {
            read_link: &read_link,
            is_mapped: &|letter| letter.eq_ignore_ascii_case(&b'z'),
            really: &|p| {
                Some(PathBuf::from(
                    p.to_str()?.replace(r"C:\docs", r"\\?\UNC\nas\docs"),
                ))
            },
        };
        follow(Some(Path::new(root)), Path::new(path), &machine)
    }

    #[test]
    fn links_to_a_share_are_told() {
        for target in [
            r"\\server\share",
            r"\\server\share\a\b",
            r"\\?\UNC\server\share\a",
            r"\\.\pipe\x",
            r"\\?\GLOBALROOT\Device\Mup\server\share",
            r"Z:\a",
            "//server/share/a",
        ] {
            let links = [(r"C:\p\imports", target)];
            assert!(leads(&links, r"C:\p", r"C:\p\imports"), "{target}");
            assert!(leads(&links, r"C:\p", r"C:\p\imports\a.nss"), "{target}");
            assert!(leads(&links, r"C:\p", r"C:\P\Imports\a.nss"), "{target}");
            assert!(
                leads(&links, r"C:\p", r"C:\p\x\..\imports\a.nss"),
                "{target}"
            );
            assert!(!leads(&links, r"C:\p", r"C:\p\other\a.nss"), "{target}");
            // By way of a local one.
            for way in [
                r"C:\p\imports\x",
                r"imports\x",
                r".\x\..\imports",
                r"\p\imports",
            ] {
                let links = [links[0], (r"C:\p\a.nss", way)];
                assert!(leads(&links, r"C:\p", r"C:\p\a.nss"), "{way} to {target}");
            }
            let outside = [(r"C:\p\a.nss", r"D:\there\a.nss"), (r"D:\there", target)];
            assert!(leads(&outside, r"C:\p", r"C:\p\a.nss"), "{target}");
        }
    }

    #[test]
    fn links_on_this_machine_are_followed() {
        for target in [
            r"D:\menus\imports",
            r"..\menus",
            r"\menus",
            r"\\?\C:\menus",
            r"\\?\Volume{0b1c}\menus",
        ] {
            let links = [(r"C:\p\imports", target)];
            assert!(!leads(&links, r"C:\p", r"C:\p\imports\a.nss"), "{target}");
        }
        assert!(!leads(&[], r"C:\p", r"C:\p\a.nss"));
    }

    #[test]
    fn a_project_on_a_share_stays_usable() {
        let own = [
            (r"\\nas\menus\p\imports", r"\\NAS\menus\common"),
            (r"\\nas\menus\p\themes", r"..\themes"),
            (r"\\nas\menus\p\bad", r"\\server\share"),
            (r"\\nas\menus\p\here", r"C:\menus"),
        ];
        let root = r"\\nas\menus\p";
        for (name, refused) in [
            ("imports", false),
            ("themes", false),
            ("bad", true),
            ("here", false),
        ] {
            let path = format!(r"{root}\{name}\a.nss");
            assert_eq!(leads(&own, root, &path), refused, "{name}");
        }
        assert!(!leads(&[(r"Z:\p\a", r"z:\b")], r"Z:\p", r"Z:\p\a"));
        // The way to the project is the user's own, wherever it leads.
        let home = [(r"C:\docs", r"\\nas\docs")];
        assert!(!leads(&home, r"C:\docs\p", r"C:\docs\p\a.nss"));
        assert!(leads(&home, r"C:\p", r"C:\docs\p\a.nss"));
        let beside = [
            home[0],
            (r"C:\docs\p\a", r"\\nas\docs\a"),
            (r"C:\docs\p\b", r"\\nas\b"),
        ];
        assert!(!leads(&beside, r"C:\docs\p", r"C:\docs\p\a"));
        assert!(leads(&beside, r"C:\docs\p", r"C:\docs\p\b"));
    }

    /// A `..` after a link leads elsewhere when the link is followed first than when the path is
    /// read as text, as Windows does.
    #[test]
    fn a_step_back_after_a_link_is_read_both_ways() {
        let share = (r"C:\p\bar", r"\\server\share");
        let foo = (r"C:\p\foo", r"D:\there\deep");
        for way in [
            r"foo\..\bar\a.nss",
            r"C:\p\foo\..\bar\a.nss",
            r"x\..\foo\..\bar\a.nss",
        ] {
            let links = [share, foo, (r"C:\p\evil.nss", way)];
            assert!(leads(&links, r"C:\p", r"C:\p\evil.nss"), "{way}");
        }
        // Only when the link is followed first.
        let links = [
            foo,
            (r"D:\there\bar", share.1),
            (r"C:\p\evil.nss", r"foo\..\bar\a.nss"),
        ];
        assert!(leads(&links, r"C:\p", r"C:\p\evil.nss"));
        // The step back is in the target of a link on the way.
        let links = [
            share,
            foo,
            (r"C:\p\way", r"foo\.."),
            (r"C:\p\a", r"way\bar"),
        ];
        assert!(leads(&links, r"C:\p", r"C:\p\a"));
        let links = [foo, (r"C:\p\good.nss", r"foo\..\bar\a.nss")];
        assert!(!leads(&links, r"C:\p", r"C:\p\good.nss"));
    }

    /// Two ways to read each of many links would be more than can be tried.
    #[test]
    fn many_steps_back_are_soon_read() {
        let links: Vec<(String, String)> = (0..60)
            .map(|i| (format!(r"C:\p\l{i}"), format!(r"d{i}\..\l{}", i + 1)))
            .collect();
        let links: Vec<_> = links.iter().map(|(a, b)| (&**a, &**b)).collect();
        let started = std::time::Instant::now();
        leads(&links, r"C:\p", r"C:\p\l0");
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }

    #[test]
    fn a_circle_of_links_ends() {
        let links = [(r"C:\p\a", r"C:\p\b"), (r"C:\p\b", r"C:\p\a")];
        assert!(leads(&links, r"C:\p", r"C:\p\a"));
    }

    #[test]
    fn what_is_known_is_asked_once_and_not_kept_for_others() {
        let td = tempfile::tempdir().unwrap();
        let sub = td.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let mut known = Known::default();
        let asked = |known: &Known| known.0.len();
        known.during(|| leads_to_share(None, &sub.join("a.nss")));
        let once = asked(&known);
        assert!(once > 1);
        known.during(|| {
            leads_to_share(None, &sub.join("A.nss"));
            leads_to_share(None, &sub.join("b.nss"));
            // One within another has its own, and gives the first back.
            Known::default().during(|| leads_to_share(None, &sub.join("c.nss")));
            leads_to_share(None, &sub.join("b.nss"));
        });
        assert_eq!(asked(&known), once + 1);
        leads_to_share(None, &sub.join("d.nss"));
        assert_eq!(asked(&known), once + 1);
        let panics = std::panic::AssertUnwindSafe(|| known.during(|| panic!("on purpose")));
        assert!(std::panic::catch_unwind(panics).is_err());
        assert_eq!(asked(&known), once + 1);
        assert!(KNOWN.with_borrow(Option::is_none));
    }
}
