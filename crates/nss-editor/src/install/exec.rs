//! Running a relink plan, all or nothing: every entry is checked before the first change, each
//! change is recorded, and a failure undoes the recorded changes in reverse.
//!
//! Only links are ever removed. Real entries are moved to the backup, never deleted, and no
//! link is followed while removing or moving.

use super::EntryState;
use super::plan::{Action, RelinkPlan, Step, validate_shape};
use serde::{Deserialize, Serialize};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

/// The file system operations the executor needs, so tests can run against [`FakeLinks`].
pub trait LinkOps {
    /// The entry at `p`, never following a link.
    fn state(&self, p: &Path) -> EntryState;
    /// Makes `link` a link to `target`; fails when anything is at `link`.
    fn symlink(&self, target: &Path, link: &Path, dir: bool) -> io::Result<()>;
    /// Removes `link`, which must be a link; its target is never touched.
    fn unlink(&self, link: &Path, dir: bool) -> io::Result<()>;
    /// Moves `from` to `to`; fails when anything is at `to`.
    fn move_to(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn create_dir_all(&self, p: &Path) -> io::Result<()>;
    /// Told before each step's changes, with the step's index in the plan. Real operations
    /// ignore it; the fake uses it to fail a chosen step.
    fn begin_step(&self, _index: usize) {}
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecReport {
    pub ok: bool,
    /// The names of the steps that made their change.
    pub done: Vec<String>,
    /// The step that failed, and why.
    pub failed: Option<(String, String)>,
    /// Whether every change made before the failure was undone.
    pub rolled_back: bool,
    pub rollback_errors: Vec<String>,
}

impl ExecReport {
    fn refused(name: &str, why: String) -> Self {
        Self {
            failed: Some((name.to_string(), why)),
            ..Self::default()
        }
    }

    /// One line for the user.
    pub fn summary(&self) -> String {
        let Some((name, why)) = &self.failed else {
            return format!("applied: {} entries changed", self.done.len());
        };
        let after = if self.rolled_back {
            "rolled back, the install is as it was".to_string()
        } else if !self.rollback_errors.is_empty() {
            format!("rollback incomplete: {}", self.rollback_errors.join("; "))
        } else {
            "nothing was changed".to_string()
        };
        format!("{name} failed: {why}; {after}")
    }
}

/// A change made, and how to undo it.
enum Undo {
    /// A link was made at `link`: remove it (as a link).
    Created { link: PathBuf, dir: bool },
    /// A real entry was moved from `from` to the backup `to`: move it back.
    Moved { from: PathBuf, to: PathBuf },
    /// The old link at `link` was removed: make it again.
    Unlinked {
        link: PathBuf,
        target: PathBuf,
        dir: bool,
    },
}

/// Runs `plan`. Refuses it, changing nothing, when its shape is bad or any entry is no
/// longer what the plan expects. On a failure, undoes every change already made, in reverse.
pub fn execute(plan: &RelinkPlan, ops: &dyn LinkOps) -> ExecReport {
    if let Err(e) = validate_shape(plan) {
        return ExecReport::refused("plan", e.to_string());
    }
    for step in &plan.steps {
        if let Err(why) = check_expect(plan, step, ops) {
            return ExecReport::refused(&step.name, why);
        }
    }
    let mut report = ExecReport::default();
    let mut undo = Vec::new();
    for (i, step) in plan.steps.iter().enumerate() {
        if step.action == Action::Keep {
            continue;
        }
        ops.begin_step(i);
        if let Err((why, damage)) = run_step(plan, step, ops, &mut undo) {
            report.failed = Some((step.name.clone(), why));
            // A change the step could neither finish nor undo: the install is not as it was.
            report.rollback_errors.extend(damage);
            rollback(ops, undo, &mut report);
            return report;
        }
        report.done.push(step.name.clone());
    }
    report.ok = true;
    report
}

fn check_expect(plan: &RelinkPlan, step: &Step, ops: &dyn LinkOps) -> Result<EntryState, String> {
    let state = ops.state(&plan.install_dir.join(&step.name));
    if step.expect.matches(&state) {
        Ok(state)
    } else {
        Err(format!(
            "changed since the plan was made: expected {:?}, found {:?}",
            step.expect, state
        ))
    }
}

/// Why a step failed, and what it left half done that rollback cannot restore.
type StepError = (String, Option<String>);

fn run_step(
    plan: &RelinkPlan,
    step: &Step,
    ops: &dyn LinkOps,
    undo: &mut Vec<Undo>,
) -> Result<(), StepError> {
    let path = plan.install_dir.join(&step.name);
    let fail = |what: &str, e: io::Error| (format!("{what}: {e}"), None);
    // Checked again right before the change, for the old link's kind as well.
    let state = check_expect(plan, step, ops).map_err(|why| (why, None))?;
    match &step.action {
        Action::Keep => {}
        Action::Link { target, dir } => {
            match state {
                EntryState::RealFile | EntryState::RealDir => {
                    let to = plan.backup_dir.join(&step.name);
                    ops.create_dir_all(&plan.backup_dir)
                        .map_err(|e| fail("could not make the backup folder", e))?;
                    ops.move_to(&path, &to).map_err(|e| {
                        let damage = is_partial_move(&e).then(|| {
                            format!(
                                "{} was partly moved: a full copy is in {}",
                                path.display(),
                                to.display()
                            )
                        });
                        (format!("could not move it to the backup: {e}"), damage)
                    })?;
                    undo.push(Undo::Moved {
                        from: path.clone(),
                        to,
                    });
                }
                EntryState::Link {
                    target: old,
                    dir: old_dir,
                } => {
                    ops.unlink(&path, old_dir)
                        .map_err(|e| fail("could not remove the old link", e))?;
                    undo.push(Undo::Unlinked {
                        link: path.clone(),
                        target: old,
                        dir: old_dir,
                    });
                }
                EntryState::Missing => {}
            }
            ops.symlink(target, &path, *dir)
                .map_err(|e| fail("could not make the link", e))?;
            undo.push(Undo::Created {
                link: path,
                dir: *dir,
            });
        }
        Action::Unlink => {
            let EntryState::Link { target, dir } = state else {
                return Err(("not a link, not removed".into(), None));
            };
            ops.unlink(&path, dir)
                .map_err(|e| fail("could not remove the link", e))?;
            undo.push(Undo::Unlinked {
                link: path,
                target,
                dir,
            });
        }
    }
    Ok(())
}

/// Undoes `undo` in reverse, carrying on past errors so as much as possible is restored.
fn rollback(ops: &dyn LinkOps, undo: Vec<Undo>, report: &mut ExecReport) {
    for u in undo.into_iter().rev() {
        let (what, result) = match &u {
            Undo::Created { link, dir } => (
                format!("removing the new link {}", link.display()),
                ops.unlink(link, *dir),
            ),
            Undo::Moved { from, to } => (
                format!("moving {} back to {}", to.display(), from.display()),
                ops.move_to(to, from),
            ),
            Undo::Unlinked { link, target, dir } => (
                format!("re-linking {} to {}", link.display(), target.display()),
                ops.symlink(target, link, *dir),
            ),
        };
        if let Err(e) = result {
            report.rollback_errors.push(format!("{what}: {e}"));
        }
    }
    report.rolled_back = report.rollback_errors.is_empty();
}

/// The error of a move that copied everything but removed only part of the source (only
/// across volumes): the source is partly gone and the full copy is at the destination.
#[derive(Debug)]
pub struct PartialMove(pub String);

impl std::fmt::Display for PartialMove {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PartialMove {}

/// Whether `e` is a [`PartialMove`].
pub fn is_partial_move(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<PartialMove>())
}

// The real file system --------------------------------------------------------------------

/// [`LinkOps`] on the real file system.
pub struct RealLinks;

fn exists_no_follow(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

fn already_exists(p: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("{} already exists", p.display()),
    )
}

impl LinkOps for RealLinks {
    fn state(&self, p: &Path) -> EntryState {
        super::entry_state(p)
    }

    fn symlink(&self, target: &Path, link: &Path, dir: bool) -> io::Result<()> {
        if exists_no_follow(link) {
            return Err(already_exists(link));
        }
        #[cfg(windows)]
        {
            if dir {
                std::os::windows::fs::symlink_dir(target, link)
            } else {
                std::os::windows::fs::symlink_file(target, link)
            }
        }
        #[cfg(unix)]
        {
            let _ = dir;
            std::os::unix::fs::symlink(target, link)
        }
    }

    fn unlink(&self, link: &Path, dir: bool) -> io::Result<()> {
        if !std::fs::symlink_metadata(link)?.file_type().is_symlink() {
            return Err(io::Error::other(format!(
                "{} is not a link, not removed",
                link.display()
            )));
        }
        // A directory link (or junction) on Windows is removed as a directory: the link alone,
        // never what it points to. Never `remove_dir_all`.
        if dir && cfg!(windows) {
            std::fs::remove_dir(link)
        } else {
            std::fs::remove_file(link)
        }
    }

    fn move_to(&self, from: &Path, to: &Path) -> io::Result<()> {
        if exists_no_follow(to) {
            return Err(already_exists(to));
        }
        match std::fs::rename(from, to) {
            Err(e) if crosses_devices(&e) => copy_then_remove(from, to),
            r => r,
        }
    }

    fn create_dir_all(&self, p: &Path) -> io::Result<()> {
        std::fs::create_dir_all(p)
    }
}

fn crosses_devices(e: &io::Error) -> bool {
    // ERROR_NOT_SAME_DEVICE on Windows.
    e.kind() == io::ErrorKind::CrossesDevices || (cfg!(windows) && e.raw_os_error() == Some(17))
}

/// A move across volumes: copy, then remove the source's real files and folders. A folder
/// holding any link is refused before anything is copied, so nothing is ever copied or
/// removed through a link. A failed copy leaves the source as it was and the partial copy where
/// it is: nothing in the backup folder (writable by the user, while this may run elevated) is
/// ever deleted. A failed removal after a full copy is a [`PartialMove`].
pub(crate) fn copy_then_remove(from: &Path, to: &Path) -> io::Result<()> {
    let ft = std::fs::symlink_metadata(from)?.file_type();
    if ft.is_symlink() {
        return Err(io::Error::other(format!(
            "{} is a link, not copied",
            from.display()
        )));
    }
    if !ft.is_dir() {
        std::fs::copy(from, to)?;
        // A file is removed whole or not at all, so a failure leaves the source as it was.
        return std::fs::remove_file(from).map_err(|e| {
            io::Error::other(format!(
                "copied to {} but could not remove {}: {e}",
                to.display(),
                from.display()
            ))
        });
    }
    if let Some(link) = first_link(from)? {
        return Err(io::Error::other(format!(
            "{} holds the link {}, not moved across volumes",
            from.display(),
            link.display()
        )));
    }
    if let Err(e) = copy_tree(from, to) {
        return Err(io::Error::other(format!(
            "{e}; {} is unchanged, a partial copy is left in {}",
            from.display(),
            to.display()
        )));
    }
    remove_real_tree(from).map_err(|e| {
        io::Error::other(PartialMove(format!(
            "copied to {} but could not remove all of {}: {e}",
            to.display(),
            from.display()
        )))
    })
}

/// The first link anywhere under `dir`, without following any.
fn first_link(dir: &Path) -> io::Result<Option<PathBuf>> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let ft = e.file_type()?;
        if ft.is_symlink() {
            return Ok(Some(e.path()));
        }
        if ft.is_dir()
            && let Some(link) = first_link(&e.path())?
        {
            return Ok(Some(link));
        }
    }
    Ok(None)
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let ft = e.file_type()?;
        let dest = to.join(e.file_name());
        if ft.is_symlink() {
            return Err(io::Error::other(format!(
                "{} is a link, not copied",
                e.path().display()
            )));
        } else if ft.is_dir() {
            copy_tree(&e.path(), &dest)?;
        } else {
            std::fs::copy(e.path(), dest)?;
        }
    }
    Ok(())
}

/// Removes a folder of real files and folders, bottom up. Stops at a link rather than
/// removing it or anything through it. Never `remove_dir_all`.
fn remove_real_tree(dir: &Path) -> io::Result<()> {
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let ft = e.file_type()?;
        if ft.is_symlink() {
            return Err(io::Error::other(format!(
                "{} is a link, not removed",
                e.path().display()
            )));
        } else if ft.is_dir() {
            remove_real_tree(&e.path())?;
        } else {
            std::fs::remove_file(e.path())?;
        }
    }
    std::fs::remove_dir(dir)
}

// The fake --------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FakeNode {
    File(Vec<u8>),
    Dir,
    Link { target: PathBuf, dir: bool },
}

/// [`LinkOps`] on an in-memory map of paths, with failure injection and a log of every
/// change made.
#[derive(Default)]
pub struct FakeLinks {
    nodes: RefCell<BTreeMap<PathBuf, FakeNode>>,
    log: RefCell<Vec<String>>,
    /// (step, n, partly): fail the n-th symlink, unlink or move of that step, once each.
    fail: RefCell<Vec<(usize, usize, bool)>>,
    step: Cell<Option<usize>>,
    ops_in_step: Cell<usize>,
}

impl FakeLinks {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn file(&self, p: &Path, bytes: &[u8]) {
        self.put(p, FakeNode::File(bytes.to_vec()));
    }

    pub fn dir(&self, p: &Path) {
        self.put(p, FakeNode::Dir);
    }

    pub fn link(&self, p: &Path, target: &Path, dir: bool) {
        self.put(
            p,
            FakeNode::Link {
                target: target.to_path_buf(),
                dir,
            },
        );
    }

    /// Removes `p` and everything under it, for setting up a test.
    pub fn remove(&self, p: &Path) {
        self.nodes.borrow_mut().retain(|k, _| !k.starts_with(p));
    }

    /// The bytes of the file at `p`.
    pub fn read(&self, p: &Path) -> Option<Vec<u8>> {
        match self.nodes.borrow().get(p) {
            Some(FakeNode::File(b)) => Some(b.clone()),
            _ => None,
        }
    }

    /// Every node at or under `dir`.
    pub fn snapshot_under(&self, dir: &Path) -> BTreeMap<PathBuf, FakeNode> {
        self.nodes
            .borrow()
            .iter()
            .filter(|(k, _)| k.starts_with(dir))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    /// Every change made through [`LinkOps`], in order.
    pub fn log(&self) -> Vec<String> {
        self.log.borrow().clone()
    }

    /// Fails the first change (symlink, unlink or move) of step `step`, once.
    pub fn fail_at(&self, step: usize) {
        self.fail_at_op(step, 0);
    }

    /// Fails the `n`-th change (from 0) of step `step`, once. Making the backup folder is not
    /// counted and never fails. Rollback's changes after a failure count on from the failed
    /// step's, so adding `fail_at_op(s, k + 1)` to `fail_at_op(s, k)` fails the first undo.
    pub fn fail_at_op(&self, step: usize, n: usize) {
        self.fail.borrow_mut().push((step, n, false));
    }

    /// Makes the first change of step `step`, which must be a move, a [`PartialMove`]: the
    /// source's contents go to the destination and the source folder itself stays behind.
    pub fn fail_move_partway_at(&self, step: usize) {
        self.fail.borrow_mut().push((step, 0, true));
    }

    fn put(&self, p: &Path, node: FakeNode) {
        self.nodes.borrow_mut().insert(p.to_path_buf(), node);
    }

    /// The failure injected for this change, if any: Some(partly).
    fn injected(&self) -> Option<bool> {
        let step = self.step.get()?;
        let n = self.ops_in_step.get();
        self.ops_in_step.set(n + 1);
        let mut fail = self.fail.borrow_mut();
        let i = fail.iter().position(|&(s, k, _)| s == step && k == n)?;
        Some(fail.remove(i).2)
    }

    fn change(&self, what: &str) -> io::Result<()> {
        match self.injected() {
            None => Ok(()),
            Some(_) => Err(io::Error::other(format!("injected failure: {what}"))),
        }
    }

    fn fake_error(msg: String) -> io::Error {
        io::Error::other(msg)
    }
}

impl LinkOps for FakeLinks {
    fn state(&self, p: &Path) -> EntryState {
        match self.nodes.borrow().get(p) {
            None => EntryState::Missing,
            Some(FakeNode::File(_)) => EntryState::RealFile,
            Some(FakeNode::Dir) => EntryState::RealDir,
            Some(FakeNode::Link { target, dir }) => EntryState::Link {
                target: target.clone(),
                dir: *dir,
            },
        }
    }

    fn symlink(&self, target: &Path, link: &Path, dir: bool) -> io::Result<()> {
        let what = format!("symlink {} -> {}", link.display(), target.display());
        self.change(&what)?;
        if self.nodes.borrow().contains_key(link) {
            return Err(already_exists(link));
        }
        self.link(link, target, dir);
        self.log.borrow_mut().push(what);
        Ok(())
    }

    fn unlink(&self, link: &Path, dir: bool) -> io::Result<()> {
        let what = format!("unlink {}", link.display());
        self.change(&what)?;
        match self.nodes.borrow().get(link) {
            Some(FakeNode::Link { dir: d, .. }) if *d == dir => {}
            other => {
                return Err(Self::fake_error(format!(
                    "{} is not a {} link: {other:?}",
                    link.display(),
                    if dir { "directory" } else { "file" }
                )));
            }
        }
        self.nodes.borrow_mut().remove(link);
        self.log.borrow_mut().push(what);
        Ok(())
    }

    fn move_to(&self, from: &Path, to: &Path) -> io::Result<()> {
        let what = format!("move {} -> {}", from.display(), to.display());
        let partly = match self.injected() {
            None => false,
            Some(true) => true,
            Some(false) => return Err(io::Error::other(format!("injected failure: {what}"))),
        };
        let mut nodes = self.nodes.borrow_mut();
        if nodes.contains_key(to) {
            return Err(already_exists(to));
        }
        if !nodes.contains_key(from) {
            return Err(Self::fake_error(format!(
                "{} does not exist",
                from.display()
            )));
        }
        let moved: Vec<PathBuf> = nodes
            .keys()
            .filter(|k| k.starts_with(from))
            .cloned()
            .collect();
        for k in moved {
            let node = nodes.remove(&k).unwrap();
            nodes.insert(to.join(k.strip_prefix(from).unwrap()), node);
        }
        self.log.borrow_mut().push(what.clone());
        if partly {
            // Copied whole, but the emptied source folder could not be removed.
            let root = nodes[to].clone();
            nodes.insert(from.to_path_buf(), root);
            return Err(io::Error::other(PartialMove(format!(
                "injected partial failure: {what}"
            ))));
        }
        Ok(())
    }

    fn create_dir_all(&self, p: &Path) -> io::Result<()> {
        let mut nodes = self.nodes.borrow_mut();
        match nodes.get(p) {
            Some(FakeNode::Dir) => return Ok(()),
            Some(other) => {
                return Err(Self::fake_error(format!("{} is {other:?}", p.display())));
            }
            None => {}
        }
        nodes.insert(p.to_path_buf(), FakeNode::Dir);
        self.log.borrow_mut().push(format!("mkdir {}", p.display()));
        Ok(())
    }

    fn begin_step(&self, index: usize) {
        self.step.set(Some(index));
        self.ops_in_step.set(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.file_type().unwrap().is_dir() {
                out.extend(files(&e.path()));
            } else {
                out.push((
                    e.path().strip_prefix(dir).unwrap().to_path_buf(),
                    std::fs::read(e.path()).unwrap(),
                ));
            }
        }
        out.sort();
        out
    }

    /// The cross-volume fallback, run directly (a rename on one volume never needs it).
    #[test]
    fn copy_then_remove_moves_real_trees() {
        let td = tempfile::tempdir().unwrap();
        let from = td.path().join("from");
        std::fs::create_dir_all(from.join("sub")).unwrap();
        std::fs::write(from.join("a"), "a").unwrap();
        std::fs::write(from.join("sub").join("b"), "b").unwrap();
        let before = files(&from);
        let to = td.path().join("to");
        copy_then_remove(&from, &to).unwrap();
        assert!(!from.exists());
        assert_eq!(files(&to), before);

        let f = td.path().join("f");
        std::fs::write(&f, "f").unwrap();
        copy_then_remove(&f, &td.path().join("g")).unwrap();
        assert!(!f.exists());
        assert_eq!(std::fs::read(td.path().join("g")).unwrap(), b"f");
    }

    /// A folder holding a junction is refused before anything is copied or removed.
    #[cfg(windows)]
    #[test]
    fn copy_then_remove_refuses_a_tree_with_a_link() {
        let td = tempfile::tempdir().unwrap();
        let outside = td.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("keep"), "keep").unwrap();
        let from = td.path().join("from");
        std::fs::create_dir(&from).unwrap();
        std::fs::write(from.join("a"), "a").unwrap();
        let made = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(from.join("j"))
            .arg(&outside)
            .output()
            .is_ok_and(|o| o.status.success());
        assert!(made, "could not make a junction");
        let to = td.path().join("to");
        assert!(copy_then_remove(&from, &to).is_err());
        assert!(!to.exists());
        assert_eq!(std::fs::read(from.join("a")).unwrap(), b"a");
        assert_eq!(std::fs::read(outside.join("keep")).unwrap(), b"keep");
        // Leave no junction behind for the tempdir's cleanup to walk through.
        std::fs::remove_dir(from.join("j")).unwrap();
    }
}
