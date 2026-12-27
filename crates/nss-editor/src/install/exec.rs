//! Running a relink plan, all or nothing: every entry is checked before the first change, each
//! change is recorded, and a failure undoes the recorded changes in reverse.
//!
//! Only links are ever removed. Real entries are moved to the backup by a rename on the same
//! volume (never copied, never deleted), and moved back by a rename on rollback or by a step
//! that puts them back; a link is never moved, followed or removed through, and nothing is
//! ever moved onto an existing entry. Nothing in the backup folder is ever deleted.

use super::EntryState;
use super::plan::{Action, RelinkPlan, Step, check_put_back, validate_shape};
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
            let n = self.done.len();
            return format!(
                "Applied: {n} {} changed",
                if n == 1 { "entry" } else { "entries" }
            );
        };
        let after = if self.rolled_back {
            "rolled back, the install is as it was".to_string()
        } else if !self.rollback_errors.is_empty() {
            format!("rollback incomplete: {}", self.rollback_errors.join("; "))
        } else {
            "the install was not changed".to_string()
        };
        format!("{name} failed: {why}; {after}")
    }
}

/// A change made, and how to undo it.
enum Undo {
    /// A link was made at `link`: remove it (as a link).
    Created { link: PathBuf, dir: bool },
    /// A real entry was moved from `from` to `to` (into the backup, or out of it): move it back.
    Moved { from: PathBuf, to: PathBuf },
    /// The old link at `link` was removed: make it again.
    Unlinked {
        link: PathBuf,
        target: PathBuf,
        dir: bool,
    },
}

/// Runs `plan`. Refuses it, changing nothing, when its shape is bad or any entry is no
/// longer what the plan expects (or a backup to move back is not there). On a failure, undoes
/// every change already made, in reverse.
pub fn execute(plan: &RelinkPlan, ops: &dyn LinkOps) -> ExecReport {
    if let Err(e) = validate_shape(plan) {
        return ExecReport::refused("plan", e.to_string());
    }
    for step in &plan.steps {
        if let Err(why) =
            check_expect(plan, step, ops).and_then(|_| put_back_source(plan, step, ops))
        {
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
        if let Err(why) = run_step(plan, step, ops, &mut undo) {
            report.failed = Some((step.name.clone(), why));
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
            "it changed since the plan was made: expected \"{}\", found \"{state}\"",
            step.expect
        ))
    }
}

/// The real entry `step` moves back, checked: it is there, of the planned kind, and neither it
/// nor the (user-writable) backup folder holding it is a link. None for the other actions.
fn put_back_source(
    plan: &RelinkPlan,
    step: &Step,
    ops: &dyn LinkOps,
) -> Result<Option<PathBuf>, String> {
    let Some(from) = plan.put_back_from(step) else {
        return Ok(None);
    };
    if let Some(folder) = from.parent()
        && matches!(ops.state(folder), EntryState::Link { .. })
    {
        return Err(format!("the backup folder {} is a link", folder.display()));
    }
    check_put_back(step, &ops.state(&from), &from)?;
    Ok(Some(from))
}

fn run_step(
    plan: &RelinkPlan,
    step: &Step,
    ops: &dyn LinkOps,
    undo: &mut Vec<Undo>,
) -> Result<(), String> {
    let path = plan.install_dir.join(&step.name);
    let fail = |what: &str, e: io::Error| format!("{what}: {e}");
    // Checked again right before the change, for the old link's kind as well.
    let state = check_expect(plan, step, ops)?;
    match &step.action {
        Action::Keep => {}
        Action::Link { target, dir } => {
            match state {
                EntryState::RealFile | EntryState::RealDir => {
                    let to = plan.backup_dir.join(&step.name);
                    ops.create_dir_all(&plan.backup_dir)
                        .map_err(|e| fail("could not make the backup folder", e))?;
                    ops.move_to(&path, &to)
                        .map_err(|e| fail("could not move it to the backup", e))?;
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
        Action::PutBack { .. } => {
            let from = put_back_source(plan, step, ops)?.ok_or("there is no backups folder")?;
            if let EntryState::Link { target, dir } = state {
                ops.unlink(&path, dir)
                    .map_err(|e| fail("could not remove the link", e))?;
                undo.push(Undo::Unlinked {
                    link: path.clone(),
                    target,
                    dir,
                });
            }
            ops.move_to(&from, &path)
                .map_err(|e| fail("could not move it back from the backup", e))?;
            undo.push(Undo::Moved { from, to: path });
        }
        Action::Unlink => {
            let EntryState::Link { target, dir } = state else {
                return Err("not a link, not removed".into());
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
                // The backup folder is the user's: something swapped in there since is never
                // moved into the install if it is a link.
                if matches!(ops.state(to), EntryState::Link { .. }) {
                    Err(io::Error::other("it is a link now, not moved"))
                } else {
                    ops.move_to(to, from)
                },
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

    /// A rename only: on one volume it moves the entry itself, so nothing is copied, deleted
    /// or followed. Across volumes it fails (validation keeps the backup on the install's
    /// volume). Refuses an occupied destination and a source that is a link.
    fn move_to(&self, from: &Path, to: &Path) -> io::Result<()> {
        if exists_no_follow(to) {
            return Err(already_exists(to));
        }
        if std::fs::symlink_metadata(from)?.file_type().is_symlink() {
            return Err(io::Error::other(format!(
                "{} is a link, not moved",
                from.display()
            )));
        }
        std::fs::rename(from, to)
    }

    fn create_dir_all(&self, p: &Path) -> io::Result<()> {
        std::fs::create_dir_all(p)
    }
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
    /// (step, n): fail the n-th symlink, unlink or move of that step, once each.
    fail: RefCell<Vec<(usize, usize)>>,
    /// Made a link (to the second path) when an injected failure fires.
    swap_on_failure: RefCell<Option<(PathBuf, PathBuf)>>,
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
        self.fail.borrow_mut().push((step, n));
    }

    /// When an injected failure fires, replaces whatever is at `p` with a link to `target`: a
    /// stand-in for someone swapping in a link while Apply runs.
    pub fn on_failure_make_link(&self, p: &Path, target: &Path) {
        *self.swap_on_failure.borrow_mut() = Some((p.to_path_buf(), target.to_path_buf()));
    }

    fn put(&self, p: &Path, node: FakeNode) {
        self.nodes.borrow_mut().insert(p.to_path_buf(), node);
    }

    /// Whether a failure is injected for this change.
    fn injected(&self) -> bool {
        let Some(step) = self.step.get() else {
            return false;
        };
        let n = self.ops_in_step.get();
        self.ops_in_step.set(n + 1);
        let mut fail = self.fail.borrow_mut();
        let Some(i) = fail.iter().position(|&(s, k)| s == step && k == n) else {
            return false;
        };
        fail.remove(i);
        drop(fail);
        if let Some((p, target)) = self.swap_on_failure.borrow_mut().take() {
            self.remove(&p);
            self.link(&p, &target, true);
        }
        true
    }

    fn change(&self, what: &str) -> io::Result<()> {
        if self.injected() {
            return Err(io::Error::other(format!("injected failure: {what}")));
        }
        Ok(())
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
        self.change(&what)?;
        let mut nodes = self.nodes.borrow_mut();
        if nodes.contains_key(to) {
            return Err(already_exists(to));
        }
        match nodes.get(from) {
            None => {
                return Err(Self::fake_error(format!(
                    "{} does not exist",
                    from.display()
                )));
            }
            Some(FakeNode::Link { .. }) => {
                return Err(Self::fake_error(format!(
                    "{} is a link, not moved",
                    from.display()
                )));
            }
            _ => {}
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
        self.log.borrow_mut().push(what);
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
