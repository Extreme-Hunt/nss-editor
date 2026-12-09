//! The relink plan: what Apply will do to each install entry, as JSON the elevated helper can
//! read, and the rules both instances check before anything changes.

use super::{EntryState, Install, entry_state, is_protected, managed_names};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const PLAN_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelinkPlan {
    pub version: u32,
    pub install_dir: PathBuf,
    pub backup_dir: PathBuf,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub name: String,
    pub expect: Expect,
    pub action: Action,
}

/// The state of the entry when the plan was built. The executor refuses the plan when any
/// entry no longer matches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Expect {
    Link(PathBuf),
    RealFile,
    RealDir,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    /// Make the entry a link to `target`, a directory link when `dir`.
    Link {
        target: PathBuf,
        dir: bool,
    },
    /// Remove the entry, which must be a link.
    Unlink,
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
    /// An unlink of an entry that is not a link.
    NotALink(String),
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
            Self::BackupDir(why) => write!(f, "backup folder: {why}"),
            Self::NotALink(n) => write!(f, "{n} can only be removed when it is a link"),
        }
    }
}

impl std::error::Error for PlanError {}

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

/// The plan that makes `project_root` the live config: each managed name the project has
/// becomes a link into it, each name in `remove` (links only) is removed, the rest is kept.
/// Real entries go to `data_dir\backups\<YYYYMMDD-HHMMSS>` (UTC).
pub fn build_plan(
    install: &Install,
    project_root: &Path,
    remove: &BTreeSet<String>,
    now: SystemTime,
    data_dir: &Path,
) -> Result<RelinkPlan, PlanError> {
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
            let target = project_root.join(name);
            match entry_state(&target) {
                EntryState::Missing => Action::Keep,
                EntryState::RealDir => Action::Link { target, dir: true },
                EntryState::RealFile => Action::Link { target, dir: false },
                EntryState::Link { dir, .. } => Action::Link { target, dir },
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
    };
    validate(&plan)?;
    Ok(plan)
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
    for step in &plan.steps {
        if let Action::Link { target, .. } = &step.action
            && !target.exists()
        {
            return Err(PlanError::Target(
                step.name.clone(),
                format!("{} does not exist", target.display()),
            ));
        }
    }
    // Through any link or junction on the way, too.
    if is_within(&resolve(&plan.backup_dir), &resolve(inst)) {
        return Err(PlanError::BackupDir(
            "it is inside the install folder".into(),
        ));
    }
    Ok(())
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
            Action::Link { target, .. } => {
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

/// One normal path component: not empty, no separator, drive colon, `.` or `..`.
fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['\\', '/', ':', '\0'])
        && matches!(
            Path::new(name).components().collect::<Vec<_>>().as_slice(),
            [Component::Normal(_)]
        )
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

    #[test]
    fn timestamps_are_utc() {
        let at = |s| timestamp(UNIX_EPOCH + Duration::from_secs(s));
        assert_eq!(at(0), "19700101-000000");
        assert_eq!(at(1_796_826_605), "20261209-143005");
        assert_eq!(at(951_782_400), "20000229-000000");
    }
}
