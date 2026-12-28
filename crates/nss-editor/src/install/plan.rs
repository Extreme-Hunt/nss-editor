//! The relink plan: what Apply will do to each install entry, as JSON the elevated helper can
//! read, and the rules both instances check before anything changes.

use super::history::LinkSet;
use super::state::shown;
use super::{
    EntryState, Install, can_be_made_again, entry_state, is_linkable, is_protected, managed_names,
};
use nss_model::links::{drive_type, is_elsewhere, leads_to_share, refused};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const PLAN_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelinkPlan {
    pub version: u32,
    pub install_dir: PathBuf,
    pub backup_dir: PathBuf,
    pub steps: Vec<Step>,
    /// Whether it puts back links that the history recorded, whatever has become of a target on
    /// another computer. The helper looks up in the history that they were there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub restore: bool,
}

impl RelinkPlan {
    /// Whether running it would change anything.
    pub fn changes_anything(&self) -> bool {
        self.steps.iter().any(|s| s.action != Action::Keep)
    }

    /// Where `step` moves a real entry back from, when it does: `<backups>\<backup>\<name>`,
    /// `<backups>` being the folder that holds `backup_dir`. The plan names only the folder in
    /// it, so it can't point the helper anywhere else.
    pub fn put_back_from(&self, step: &Step) -> Option<PathBuf> {
        match &step.action {
            Action::PutBack { backup, .. } => {
                Some(self.backup_dir.parent()?.join(backup).join(&step.name))
            }
            _ => None,
        }
    }

    /// Whether any real install entry moves to the backup folder.
    pub fn moves_real_entries(&self) -> bool {
        self.steps.iter().any(|s| {
            matches!(s.action, Action::Link { .. })
                && matches!(s.expect, Expect::RealFile | Expect::RealDir)
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub name: String,
    pub expect: Expect,
    pub action: Action,
}

/// The state of the entry when the plan was built. The executor refuses the plan when any
/// entry no longer matches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Expect {
    Link(PathBuf),
    RealFile,
    RealDir,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Action {
    /// Make the entry a link to `target`, a directory link when `dir`.
    Link {
        target: PathBuf,
        dir: bool,
    },
    /// Remove the entry, which must be a link.
    Unlink,
    /// Move the real entry (a folder when `dir`) an earlier run moved to the backup folder
    /// named `backup` back into the install, replacing a link or nothing: never a real entry.
    PutBack {
        backup: String,
        dir: bool,
    },
    Keep,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    Version(u32),
    InstallDir(String),
    BadName(String),
    Protected(String),
    Duplicate(String),
    /// A link target that is not absolute or does not exist: (name, why).
    Target(String, String),
    BackupDir(String),
    /// The project (first) is on a drive that is a share, whose path there is the second, if known.
    MappedDrive(PathBuf, Option<PathBuf>),
    /// An unlink of an entry that is not a link.
    NotALink(String),
    /// A link Apply never makes: a file that is no `.nss`, or a `.local` folder.
    NotLinkable(String),
    /// A real entry that can't be moved back from its backup: (name, why).
    PutBack(String, String),
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Version(v) => write!(f, "plan version {v} is not {PLAN_VERSION}"),
            Self::InstallDir(why) => write!(f, "install folder: {why}"),
            Self::BadName(n) => write!(f, "{n:?} is not a plain entry name"),
            Self::Protected(n) => write!(f, "{n} is never touched"),
            Self::Duplicate(n) => write!(f, "{n} appears twice"),
            Self::Target(n, why) => write!(f, "{n}: link target {why}"),
            Self::MappedDrive(project, share) => {
                let drive = project.display();
                write!(
                    f,
                    "{drive} is on a network drive of yours, which the administrator doesn't see. "
                )?;
                match share {
                    Some(share) => write!(f, "Open the project as {} instead", share.display()),
                    None => f.write_str(r"Open the project by its \\server\share path instead"),
                }
            }
            Self::BackupDir(why) => write!(f, "backup folder: {why}"),
            Self::NotALink(n) => write!(f, "{n} can only be removed when it is a link"),
            Self::NotLinkable(n) => write!(f, "{n} is never made a link"),
            Self::PutBack(n, why) => write!(f, "{n} can't be moved back: {why}"),
        }
    }
}

impl std::error::Error for PlanError {}

/// As the user reads it (see [`EntryState`]'s).
impl fmt::Display for Expect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = match self {
            Self::Link(target) => EntryState::Link {
                target: target.clone(),
                dir: false,
            },
            Self::RealFile => EntryState::RealFile,
            Self::RealDir => EntryState::RealDir,
            Self::Missing => EntryState::Missing,
        };
        state.fmt(f)
    }
}

impl Expect {
    pub fn of(state: &EntryState) -> Self {
        match state {
            EntryState::Link { target, .. } => Self::Link(target.clone()),
            EntryState::RealFile => Self::RealFile,
            EntryState::RealDir => Self::RealDir,
            EntryState::Missing => Self::Missing,
        }
    }

    pub fn matches(&self, state: &EntryState) -> bool {
        *self == Self::of(state)
    }
}

/// What the install's `name` links to once `project_root` is applied: its target, and whether
/// that is a folder. None when the project lacks it, or has a folder or other file of that name
/// that Apply may not link.
pub(super) fn wanted_link(project_root: &Path, name: &str) -> Option<(PathBuf, bool)> {
    let target = project_root.join(name);
    let dir = match entry_state(&target) {
        EntryState::Missing => return None,
        EntryState::RealDir => true,
        EntryState::RealFile => false,
        EntryState::Link { dir, .. } => dir,
    };
    is_linkable(name, dir).then_some((target, dir))
}

/// The plan that makes `project_root` the live config: each managed name the project has
/// becomes a link into it (one that already is, is kept), each name in `remove` (links only)
/// is removed, the rest is kept.
/// Real entries go to `data_dir\backups\<YYYYMMDD-HHMMSS>` (UTC).
pub fn build_plan(
    install: &Install,
    project_root: &Path,
    remove: &BTreeSet<String>,
    now: SystemTime,
    data_dir: &Path,
) -> Result<RelinkPlan, PlanError> {
    on_shared_letter(project_root, &drive_type, &share_of)?;
    let names = managed_names(project_root, &install.dir);
    let mut steps = Vec::with_capacity(names.len());
    for name in &names {
        let state = entry_state(&install.dir.join(name));
        let action = if remove.iter().any(|r| r.eq_ignore_ascii_case(name)) {
            if !matches!(state, EntryState::Link { .. }) {
                return Err(PlanError::NotALink(name.clone()));
            }
            Action::Unlink
        } else {
            match wanted_link(project_root, name) {
                Some((target, dir)) if !links_to(&install.dir, &state, &target, dir) => {
                    Action::Link { target, dir }
                }
                _ => Action::Keep,
            }
        };
        steps.push(Step {
            name: name.clone(),
            expect: Expect::of(&state),
            action,
        });
    }
    // Every name to remove must have become a step: anything else is no link of the install.
    if let Some(r) = remove
        .iter()
        .find(|r| !names.iter().any(|n| n.eq_ignore_ascii_case(r)))
    {
        return Err(PlanError::NotALink(r.clone()));
    }
    let plan = RelinkPlan {
        version: PLAN_VERSION,
        install_dir: install.dir.clone(),
        backup_dir: data_dir.join("backups").join(timestamp(now)),
        steps,
        restore: false,
    };
    validate(&plan)?;
    Ok(plan)
}

/// Refuses a `project` on a drive letter that stands for a share: the letters are the user's, and the
/// links are made, and checked, by the administrator.
fn on_shared_letter(
    project: &Path,
    drive_type: &dyn Fn(u8) -> u32,
    share_of: &dyn Fn(u8) -> Option<PathBuf>,
) -> Result<(), PlanError> {
    use std::path::Prefix;
    const DRIVE_REMOTE: u32 = 4;
    let mut parts = project.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return Ok(());
    };
    match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)
            if drive_type(letter) == DRIVE_REMOTE =>
        {
            let below: PathBuf = parts.filter(|p| *p != Component::RootDir).collect();
            let share = share_of(letter).map(|share| share.join(below));
            Err(PlanError::MappedDrive(shown(project).into(), share))
        }
        _ => Ok(()),
    }
}

/// The share, as `\\server\share`, that the drive `letter` stands for.
fn share_of(letter: u8) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::NetworkManagement::WNet::WNetGetConnectionW;
        let drive = [u16::from(letter), u16::from(b':'), 0];
        let mut share = [0u16; 1024];
        let mut length = share.len() as u32;
        // SAFETY: a NUL-terminated name, and a buffer of the length that is passed.
        let failed = unsafe { WNetGetConnectionW(drive.as_ptr(), share.as_mut_ptr(), &mut length) };
        let end = share.iter().position(|c| *c == 0)?;
        (failed == 0 && end > 0).then(|| std::ffi::OsString::from_wide(&share[..end]).into())
    }
    #[cfg(not(windows))]
    {
        let _ = letter;
        None
    }
}

/// Whether an install entry in `state` is a link (of the kind `dir`) to `target`, the folders
/// compared after resolving both: a relative target or another spelling still counts. The last
/// name is not resolved, so a link to what `target` itself links to doesn't.
pub(crate) fn links_to(install_dir: &Path, state: &EntryState, target: &Path, dir: bool) -> bool {
    let EntryState::Link { target: t, dir: d } = state else {
        return false;
    };
    let now = install_dir.join(t);
    let same_name = match (now.file_name(), target.file_name()) {
        (Some(a), Some(b)) => {
            a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
        }
        _ => false,
    };
    *d == dir
        && same_name
        && now
            .parent()
            .zip(target.parent())
            .is_some_and(|(a, b)| same_dir(a, b))
}

/// The plan that puts back what `set`, a history entry of this install, recorded: each recorded
/// target becomes a link to it again (an entry already linking there is kept); each entry that
/// was real then, and isn't now, is moved back from the backup that holds it (see
/// [`LinkSet::backup_of`]); and each other entry that was no link then (or that the set doesn't
/// name) loses its link now, if the app can make that again. Other entries are kept, so a real entry
/// is never replaced by an older one. Real entries a link replaces go to `data_dir\backups\<YYYYMMDD-HHMMSS>` (UTC), as
/// with [`build_plan`].
pub fn build_restore_plan(
    install: &Install,
    set: &LinkSet,
    now: SystemTime,
    data_dir: &Path,
) -> Result<RelinkPlan, PlanError> {
    if !same_dir(&set.install_dir, &install.dir) {
        return Err(PlanError::InstallDir(format!(
            "the links were recorded for {}, not {}",
            set.install_dir.display(),
            install.dir.display()
        )));
    }
    // By lower-cased name, so the steps come out sorted like `build_plan`'s.
    let mut wanted: BTreeMap<String, (&str, Option<&PathBuf>)> = BTreeMap::new();
    for (name, target) in &set.links {
        if wanted
            .insert(name.to_lowercase(), (name, target.as_ref()))
            .is_some()
        {
            return Err(PlanError::Duplicate(name.clone()));
        }
    }
    // A link made since then: it was no link when the set was recorded.
    let links_now: Vec<String> = std::fs::read_dir(&install.dir)
        .map_err(|e| {
            PlanError::InstallDir(format!("{} cannot be read: {e}", install.dir.display()))
        })?
        .flatten()
        .filter(|e| matches!(entry_state(&e.path()), EntryState::Link { .. }))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| !is_protected(name))
        .collect();
    for name in &links_now {
        wanted.entry(name.to_lowercase()).or_insert((name, None));
    }
    let mut steps = Vec::with_capacity(wanted.len());
    for (name, recorded) in wanted.into_values() {
        let state = entry_state(&install.dir.join(name));
        let action = match recorded {
            // Already a link to exactly the recorded target: nothing to make (and no new link,
            // so a name Apply would never link, like `README.md`, doesn't refuse the set).
            Some(recorded) if matches!(&state, EntryState::Link { target, .. } if target == recorded) => {
                Action::Keep
            }
            Some(recorded) => {
                let target = absolute_target(&install.dir, recorded);
                // Not looked at: it may be gone, and was live all the same.
                if is_elsewhere(&target) {
                    let dir = set.is_folder(name);
                    steps.push(Step {
                        name: name.to_string(),
                        expect: Expect::of(&state),
                        action: Action::Link { target, dir },
                    });
                    continue;
                }
                let dir = match entry_state(&target) {
                    EntryState::Missing => {
                        return Err(PlanError::Target(
                            name.to_string(),
                            format!("{} does not exist", target.display()),
                        ));
                    }
                    EntryState::RealDir => true,
                    EntryState::RealFile => false,
                    EntryState::Link { dir, .. } => dir,
                };
                if links_to(&install.dir, &state, &target, dir) {
                    Action::Keep
                } else {
                    Action::Link { target, dir }
                }
            }
            None if matches!(state, EntryState::RealFile | EntryState::RealDir) => Action::Keep,
            None => match set.backup_of(name, data_dir) {
                Some((backup, dir)) if is_linkable(name, dir) => Action::PutBack { backup, dir },
                // One that could not be put back later stays.
                _ if can_be_made_again(name, &state) => Action::Unlink,
                _ => Action::Keep,
            },
        };
        steps.push(Step {
            name: name.to_string(),
            expect: Expect::of(&state),
            action,
        });
    }
    let plan = RelinkPlan {
        version: PLAN_VERSION,
        install_dir: install.dir.clone(),
        backup_dir: data_dir.join("backups").join(timestamp(now)),
        steps,
        restore: true,
    };
    validate(&plan)?;
    Ok(plan)
}

/// A relative target was stored relative to the install folder. Made absolute without its `..`, so
/// one that leads out of the install isn't taken for inside.
pub(super) fn absolute_target(install_dir: &Path, recorded: &Path) -> PathBuf {
    let target = install_dir.join(recorded);
    std::path::absolute(&target).unwrap_or(target)
}

/// Whether two paths name the same folder (resolved when both exist).
pub(super) fn same_dir(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// `YYYYMMDD-HHMMSS` in UTC.
pub fn timestamp(now: SystemTime) -> String {
    let secs = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (days, rest) = (secs / 86_400, secs % 86_400);
    let (y, m, d) = civil_from_days(days as i64);
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

/// Whether `s` has the shape [`timestamp`] gives.
pub(crate) fn is_timestamp(s: &str) -> bool {
    s.len() == 15
        && s.bytes().enumerate().all(|(i, b)| {
            if i == 8 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

/// Days since 1970-01-01 to a (year, month, day), after Howard Hinnant's `civil_from_days`.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// Every rule, including those that look at the disk. Both the normal instance (when it
/// builds the plan) and the elevated helper (which trusts nothing in the JSON) call this.
pub fn validate(plan: &RelinkPlan) -> Result<(), PlanError> {
    validate_shape(plan)?;
    let inst = &plan.install_dir;
    if !inst.is_dir() {
        return Err(PlanError::InstallDir(format!(
            "{} does not exist",
            inst.display()
        )));
    }
    if !inst.join("shell.dll").is_file() {
        return Err(PlanError::InstallDir(format!(
            "{} holds no shell.dll",
            inst.display()
        )));
    }
    // The entry a name opens must be the entry of that name: Windows quietly maps some names
    // (trailing dots or spaces, 8.3 short names) onto others.
    let on_disk: HashSet<String> = std::fs::read_dir(inst)
        .map_err(|e| PlanError::InstallDir(format!("{} cannot be read: {e}", inst.display())))?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_lowercase())
        .collect();
    let real_inst = resolve(inst);
    for step in &plan.steps {
        let name = &step.name;
        if !opens_itself(inst, &on_disk, name) {
            return Err(PlanError::BadName(name.clone()));
        }
        if let Some(from) = plan.put_back_from(step) {
            check_put_back(step, &entry_state(&from), &from)
                .map_err(|why| PlanError::PutBack(name.clone(), why))?;
            let real = resolve(parent_or_self(&from));
            if is_within(&real, &real_inst) || volume(&real) != volume(&real_inst) {
                return Err(PlanError::PutBack(
                    name.clone(),
                    "its backup must be outside the install, on the same drive".into(),
                ));
            }
        }
        let Action::Link { target, dir } = &step.action else {
            continue;
        };
        // What was live before is put back, not judged; the helper checks that it was.
        if plan.restore && is_elsewhere(target) {
            continue;
        }
        let is_there = target.exists();
        let kind = |d: bool| if d { "a folder" } else { "a file" };
        // The way to its folder is one that the user chose, not the project.
        let why = if leads_to_share(target.parent(), target) {
            format!("{}: {}", target.display(), refused())
        } else if !is_there && !plan.restore {
            format!("{} does not exist", target.display())
        // A restore's was there for the app, but the helper doesn't see the drive letters of the
        // user's shares.
        } else if is_there && target.is_dir() != *dir {
            format!(
                "{} is {}, but the link is for {}",
                target.display(),
                kind(target.is_dir()),
                kind(*dir)
            )
        } else if is_within(&resolve(target), &real_inst) {
            format!("{} is inside the install folder", target.display())
        } else {
            continue;
        };
        return Err(PlanError::Target(name.clone(), why));
    }
    // Through any link or junction on the way, too.
    let real_backup = resolve(&plan.backup_dir);
    if is_within(&real_backup, &real_inst) {
        return Err(PlanError::BackupDir(
            "it is inside the install folder".into(),
        ));
    }
    // Real entries are moved by a rename, which only works on one volume.
    if plan.moves_real_entries() && volume(&real_backup) != volume(&real_inst) {
        return Err(PlanError::BackupDir(
            "the backup folder must be on the same drive as the install".into(),
        ));
    }
    Ok(())
}

/// Whether `state`, what is at `from`, is the real entry `step` moves back: of the kind the plan
/// says, and never a link.
pub(super) fn check_put_back(step: &Step, state: &EntryState, from: &Path) -> Result<(), String> {
    match (&step.action, state) {
        (Action::PutBack { dir: true, .. }, EntryState::RealDir)
        | (Action::PutBack { dir: false, .. }, EntryState::RealFile) => Ok(()),
        _ => Err(format!("the backup {} is {state}", from.display())),
    }
}

fn parent_or_self(path: &Path) -> &Path {
    path.parent().unwrap_or(path)
}

/// The volume a path is on, as a comparable key: the drive letter, or the UNC server and
/// share, in lower case (`C:\x` and `\\?\C:\x` give the same key).
fn volume(path: &Path) -> Option<String> {
    use std::path::Prefix;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return None;
    };
    Some(match prefix.kind() {
        Prefix::Disk(d) | Prefix::VerbatimDisk(d) => (d as char).to_ascii_lowercase().to_string(),
        Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => format!(
            r"\\{}\{}",
            server.to_string_lossy(),
            share.to_string_lossy()
        )
        .to_lowercase(),
        _ => prefix.as_os_str().to_string_lossy().to_lowercase(),
    })
}

/// The rules that need no disk: the executor checks them itself before anything changes.
pub(crate) fn validate_shape(plan: &RelinkPlan) -> Result<(), PlanError> {
    if plan.version != PLAN_VERSION {
        return Err(PlanError::Version(plan.version));
    }
    let inst = &plan.install_dir;
    if !inst.is_absolute() {
        return Err(PlanError::InstallDir(format!(
            "{} is not absolute",
            inst.display()
        )));
    }
    let mut seen = HashSet::new();
    for step in &plan.steps {
        let name = &step.name;
        if !is_plain_name(name) {
            return Err(PlanError::BadName(name.clone()));
        }
        if is_protected(name) {
            return Err(PlanError::Protected(name.clone()));
        }
        if !seen.insert(name.to_lowercase()) {
            return Err(PlanError::Duplicate(name.clone()));
        }
        match &step.action {
            Action::Link { target, dir } => {
                if !is_linkable(name, *dir) {
                    return Err(PlanError::NotLinkable(name.clone()));
                }
                if !target.is_absolute() {
                    return Err(PlanError::Target(name.clone(), "is not absolute".into()));
                }
                if is_within(target, inst) {
                    return Err(PlanError::Target(
                        name.clone(),
                        "is inside the install folder".into(),
                    ));
                }
            }
            Action::Unlink if !matches!(step.expect, Expect::Link(_)) => {
                return Err(PlanError::NotALink(name.clone()));
            }
            Action::PutBack { backup, dir } => {
                let why = if !is_linkable(name, *dir) {
                    "Apply never moves an entry of that name"
                } else if !is_plain_name(backup) {
                    "its backup is not a plain folder name"
                } else if !matches!(step.expect, Expect::Link(_) | Expect::Missing) {
                    "a real entry is in its place"
                } else if plan.backup_dir.parent().is_none() {
                    "there is no backups folder"
                } else {
                    continue;
                };
                return Err(PlanError::PutBack(name.clone(), why.into()));
            }
            _ => {}
        }
    }
    let backup = &plan.backup_dir;
    if !backup.is_absolute() {
        return Err(PlanError::BackupDir(format!(
            "{} is not absolute",
            backup.display()
        )));
    }
    if backup
        .components()
        .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err(PlanError::BackupDir(format!(
            "{} has a . or .. in it",
            backup.display()
        )));
    }
    if is_within(backup, inst) {
        return Err(PlanError::BackupDir(
            "it is inside the install folder".into(),
        ));
    }
    Ok(())
}

/// Whether `inst/name` opens either nothing at all or the entry listed under `name` (any
/// case) in `on_disk`, the lower-cased names `read_dir` gives. Any error but "not found"
/// counts as no.
fn opens_itself(inst: &Path, on_disk: &HashSet<String>, name: &str) -> bool {
    match std::fs::symlink_metadata(inst.join(name)) {
        Ok(_) => on_disk.contains(&name.to_lowercase()),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

/// One normal path component that Windows opens as exactly that name: not empty, `.` or `..`;
/// no separator, drive colon, wildcard, quote, pipe, angle bracket or control character; no
/// `~` (an 8.3 short name could alias another entry); no trailing dot or space (Windows strips
/// them, so `shell.dll.` would open `shell.dll`); and no reserved device name (`CON`, `NUL`,
/// `COM1`, ...), with or without an extension.
pub(super) fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || r#"<>:"/\|?*~"#.contains(c))
        && !is_device_name(name)
        && matches!(
            Path::new(name).components().collect::<Vec<_>>().as_slice(),
            [Component::Normal(_)]
        )
}

/// Whether the part before the first dot (trailing spaces ignored) is a reserved device name:
/// CON, PRN, AUX, NUL, CONIN$, CONOUT$, or COM/LPT with one digit (superscript 1-3 included).
fn is_device_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_uppercase();
    let is_digit = |c: char| c.is_ascii_digit() || matches!(c as u32, 0xB9 | 0xB2 | 0xB3);
    let numbered = |prefix: &str| {
        stem.strip_prefix(prefix).is_some_and(|n| {
            let mut c = n.chars();
            c.next().is_some_and(is_digit) && c.next().is_none()
        })
    };
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || numbered("COM")
        || numbered("LPT")
}

/// Whether `path` is `dir` or inside it, comparing components case-insensitively.
fn is_within(path: &Path, dir: &Path) -> bool {
    let key = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    key(path).starts_with(&key(dir))
}

/// `path` with its longest existing ancestor canonicalised (links and junctions resolved),
/// so a folder reached through a link compares as where it really is.
fn resolve(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut cur = path;
    loop {
        if let Ok(mut real) = std::fs::canonicalize(cur) {
            real.extend(rest.iter().rev());
            return real;
        }
        match (cur.parent(), cur.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_os_string());
                cur = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// The disk check alone: Windows opens `shell.dll.` as `shell.dll`.
    #[cfg(windows)]
    #[test]
    fn a_name_must_open_its_own_entry() {
        let td = tempfile::tempdir().unwrap();
        std::fs::write(td.path().join("shell.dll"), "x").unwrap();
        let on_disk = HashSet::from(["shell.dll".to_string()]);
        assert!(opens_itself(td.path(), &on_disk, "shell.dll"));
        assert!(opens_itself(td.path(), &on_disk, "SHELL.DLL"));
        assert!(opens_itself(td.path(), &on_disk, "missing"));
        assert!(!opens_itself(td.path(), &on_disk, "shell.dll."));
        assert!(!opens_itself(td.path(), &on_disk, "shell.dll "));
    }

    #[cfg(windows)]
    #[test]
    fn volumes_compare_by_drive_or_share() {
        let v = |p: &str| volume(Path::new(p));
        assert_eq!(v(r"C:\a"), v(r"\\?\c:\b"));
        assert_ne!(v(r"C:\a"), v(r"D:\a"));
        assert_eq!(v(r"\\srv\share\a"), v(r"\\?\UNC\SRV\Share\b"));
        assert_ne!(v(r"\\srv\one\a"), v(r"\\srv\two\a"));
    }

    #[cfg(windows)]
    #[test]
    fn a_project_on_a_drive_of_the_users_is_refused_with_its_other_path() {
        let is_share = |letter: u8| if letter == b'Z' { 4 } else { 3 };
        let share = |_| Some(PathBuf::from(r"\\nas\data"));
        let refusal = |project: &str, share: &dyn Fn(u8) -> Option<PathBuf>| {
            let result = on_shared_letter(Path::new(project), &is_share, share);
            result.map_err(|e| e.to_string())
        };
        for project in [r"Z:\menus\mine", r"\\?\Z:\menus\mine"] {
            let why = refusal(project, &share).unwrap_err();
            assert!(
                why.starts_with(r"Z:\menus\mine is on a network drive"),
                "{why}"
            );
            assert!(why.ends_with(r"as \\nas\data\menus\mine instead"), "{why}");
        }
        let why = refusal(r"Z:\menus", &|_| None).unwrap_err();
        assert!(why.contains(r"by its \\server\share path"), "{why}");
        for project in [r"C:\menus", r"\\nas\data\menus"] {
            assert_eq!(refusal(project, &share), Ok(()));
        }
        // A drive of this machine is no share.
        assert_eq!(share_of(b'C'), None);
    }

    #[test]
    fn timestamps_are_utc() {
        let at = |s| timestamp(UNIX_EPOCH + Duration::from_secs(s));
        assert_eq!(at(0), "19700101-000000");
        assert_eq!(at(1_796_826_605), "20261209-143005");
        assert_eq!(at(951_782_400), "20000229-000000");
    }
}
