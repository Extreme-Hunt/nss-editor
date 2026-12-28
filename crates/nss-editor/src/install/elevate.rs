//! Running a relink plan as administrator. The editor writes the plan to its data folder and
//! starts its own exe with `--relink <plan> <hash>` through UAC ([`RealElevate`]); that helper
//! ([`relink_helper`]) trusts nothing in the file, which any program of the user can change while the
//! prompt is up: it runs only the text with that hash, checks the plan again, finds the install
//! itself, and only then runs the plan and writes `<plan>.result.json`.

use super::{ExecReport, Install, LinkOps, RelinkPlan, execute, history, timestamp, validate};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

/// The largest plan or result file read, in bytes.
pub const MAX_PLAN_BYTES: u64 = 1 << 20;
/// The largest link history the helper reads: 50 sets, each with every entry of a project.
const MAX_HISTORY_BYTES: u64 = 16 << 20;

/// How an elevated relink ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Elevation {
    /// The helper ran; its report says what it did.
    Done(ExecReport),
    /// The helper exited as having applied the whole plan, but left no readable report.
    Applied,
    /// The UAC prompt was declined: the helper never ran.
    Cancelled,
    /// The helper could not be started, or left no usable result.
    Failed(String),
}

/// A plan file, as [`write_plan`] wrote it.
#[derive(Debug, Clone)]
pub struct PlanFile {
    pub path: PathBuf,
    /// [`plan_hash`] of what was written: whatever else is found there later is refused.
    pub hash: String,
}

/// The processes the editor starts as administrator. The app's seam: tests pass a fake that
/// never elevates or starts anything.
pub trait Elevate: Send + Sync {
    /// Runs a plan file. `owner` is the raw handle (HWND) of the window the UAC prompt belongs
    /// to, when known.
    fn relink(&self, plan: &PlanFile, owner: Option<isize>) -> Elevation;
    /// Starts `shell_exe -restart` (Shell restarts Explorer). Returns once it has started; a
    /// declined UAC prompt is an error of kind `Interrupted`.
    fn restart_explorer(&self, shell_exe: &Path, owner: Option<isize>) -> io::Result<()>;
}

/// Elevation through UAC: [`run_elevated`] and [`start_elevated`].
pub struct RealElevate;

impl Elevate for RealElevate {
    fn relink(&self, plan: &PlanFile, owner: Option<isize>) -> Elevation {
        #[cfg(windows)]
        {
            run_elevated(plan, owner).unwrap_or_else(|e| Elevation::Failed(e.to_string()))
        }
        #[cfg(not(windows))]
        {
            let _ = (plan, owner);
            Elevation::Failed("elevation needs Windows".into())
        }
    }

    fn restart_explorer(&self, shell_exe: &Path, owner: Option<isize>) -> io::Result<()> {
        #[cfg(windows)]
        {
            start_elevated(shell_exe, "-restart", owner)
        }
        #[cfg(not(windows))]
        {
            let _ = (shell_exe, owner);
            Err(io::Error::other("restarting Explorer needs Windows"))
        }
    }
}

/// Where the helper writes its report for `plan`: `<plan stem>.result.json` next to it.
pub fn result_path(plan: &Path) -> PathBuf {
    plan.with_extension("result.json")
}

/// Writes `plan` to `data_dir\plans\<timestamp>.json` (`-1`, `-2`, ... when taken), never
/// over an existing file or through a link.
pub fn write_plan(data_dir: &Path, plan: &RelinkPlan, now: SystemTime) -> io::Result<PlanFile> {
    let dir = data_dir.join("plans");
    std::fs::create_dir_all(&dir)?;
    let json = serde_json::to_string_pretty(plan).map_err(io::Error::other)?;
    let hash = plan_hash(json.as_bytes())?;
    let stamp = timestamp(now);
    for n in 0..100 {
        let name = match n {
            0 => format!("{stamp}.json"),
            n => format!("{stamp}-{n}.json"),
        };
        let path = dir.join(name);
        match create_new(&path) {
            Ok(mut f) => {
                f.write_all(json.as_bytes())?;
                return Ok(PlanFile { path, hash });
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("too many plan files for this second"))
}

/// Deletes the plan file that ran and its report: both were read.
pub fn remove_plan(plan: &Path) {
    let _ = std::fs::remove_file(plan);
    let _ = std::fs::remove_file(result_path(plan));
}

/// The SHA-256 of a plan's text, in hex.
pub fn plan_hash(text: &[u8]) -> io::Result<String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
        let len = u32::try_from(text.len()).map_err(io::Error::other)?;
        let mut hash = [0u8; 32];
        // SAFETY: both buffers are valid for the lengths passed, there is no secret, and the
        // handle is a constant of Windows that needs no closing.
        let status = unsafe {
            BCryptHash(
                BCRYPT_SHA256_ALG_HANDLE,
                std::ptr::null(),
                0,
                text.as_ptr(),
                len,
                hash.as_mut_ptr(),
                hash.len() as u32,
            )
        };
        if status != 0 {
            return Err(io::Error::other(format!("no SHA-256: {status:#x}")));
        }
        Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        Err(io::Error::other("the plan's hash needs Windows"))
    }
}

/// A new file at `path`: fails when anything is there, and never follows a link planted there.
fn create_new(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    no_follow(&mut opts);
    opts.open(path)
}

fn no_follow(opts: &mut OpenOptions) {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(not(windows))]
    let _ = opts;
}

/// Reads a plain file (not a link) of at most `max` bytes.
fn read_capped(path: &Path, max: u64) -> io::Result<String> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    no_follow(&mut opts);
    let file = opts.open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || is_reparse(&meta) {
        return Err(io::Error::other(format!(
            "{} is not a plain file",
            path.display()
        )));
    }
    let mut text = String::new();
    file.take(max + 1).read_to_string(&mut text)?;
    if text.len() as u64 > max {
        return Err(io::Error::other(format!(
            "{} is larger than {max} bytes",
            path.display()
        )));
    }
    Ok(text)
}

fn is_reparse(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

/// Refuses `path` when any part of it that exists, from the volume root down, is a link,
/// junction or other reparse point: the elevated helper must not be steered elsewhere.
fn no_reparse_points(path: &Path) -> Result<(), String> {
    let mut cur = PathBuf::new();
    for c in path.components() {
        cur.push(c);
        // A bare drive prefix (`C:`) means that drive's current folder: the root comes next.
        if matches!(c, Component::Prefix(_)) {
            continue;
        }
        match std::fs::symlink_metadata(&cur) {
            Ok(m) if is_reparse(&m) => {
                return Err(format!("{} is a link or junction", cur.display()));
            }
            Ok(_) => {}
            // Nothing below a missing folder exists either.
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("{} cannot be checked: {e}", cur.display())),
        }
    }
    Ok(())
}

/// The plan at `plan_path`, if every check passes: its folder is not reached through a link,
/// it is a plain file within the size cap, its text has the hash `expected`, it parses, it passes the full [`validate`], its
/// install is the one `detect` finds (compared after resolving both), and neither the install
/// nor the backup folder (nor an entry to move back from an earlier one) is or is reached
/// through a link, the backup folder is in the data folder that holds the plan (see
/// `backup_in_data_folder`), and what a restore links is in the history (see `in_history`).
/// `detect` runs only once the plan
/// itself is valid.
fn checked_plan(
    plan_path: &Path,
    expected: &str,
    detect: impl FnOnce() -> Option<Install>,
) -> Result<RelinkPlan, String> {
    no_reparse_points(parent_of(plan_path)).map_err(|e| format!("plan folder: {e}"))?;
    let text = read_capped(plan_path, MAX_PLAN_BYTES)
        .map_err(|e| format!("could not read the plan: {e}"))?;
    // What is parsed below is this text, not the file again.
    if plan_hash(text.as_bytes()).map_err(|e| e.to_string())? != expected {
        return Err("the plan is not the one that was confirmed".into());
    }
    let plan: RelinkPlan =
        serde_json::from_str(&text).map_err(|e| format!("the plan is malformed: {e}"))?;
    validate(&plan).map_err(|e| e.to_string())?;
    const NOT_MANUAL: &str = "a manually set install folder can't be applied";
    let detected = detect().ok_or(format!(
        "no Shell install was found in the registry or the default folder; {NOT_MANUAL}"
    ))?;
    let same = match (
        std::fs::canonicalize(&plan.install_dir),
        std::fs::canonicalize(&detected.dir),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    };
    if !same {
        return Err(format!(
            "the plan's install folder {} is not the install found in the registry or the default folder ({}); {NOT_MANUAL}",
            plan.install_dir.display(),
            detected.dir.display()
        ));
    }
    no_reparse_points(&plan.install_dir).map_err(|e| format!("install folder: {e}"))?;
    no_reparse_points(&plan.backup_dir).map_err(|e| format!("backup folder: {e}"))?;
    backup_in_data_folder(plan_path, &plan.backup_dir)
        .map_err(|e| format!("backup folder: {e}"))?;
    if plan.restore {
        in_history(plan_path, &plan)?;
    }
    // These are in the same `backups` folder, by the shape of the plan.
    for from in plan.steps.iter().filter_map(|s| plan.put_back_from(s)) {
        no_reparse_points(&from).map_err(|e| format!("backup folder: {e}"))?;
    }
    Ok(plan)
}

/// Requires that the link history, in the data folder that holds the plan's folder, has a set with
/// every link that the restore `plan` makes. That keeps the mark of a restore, which lets a link to
/// another computer through, from making new ones. The history is the user's own file: a program that
/// can write both it and the plan before the prompt is not stopped by this, but by the prompt alone.
fn in_history(plan_path: &Path, plan: &RelinkPlan) -> Result<(), String> {
    let refused = |why: &str| format!("the links to put back are not in the link history{why}");
    let data = parent_of(plan_path).parent().ok_or(refused(""))?;
    let text = read_capped(&history::path(data), MAX_HISTORY_BYTES);
    let sets = text.and_then(|text| history::parse(&text));
    let sets = sets.map_err(|e| refused(&format!(": {e}")))?;
    let known = sets.iter().any(|set| set.has_links_of(plan));
    known.then_some(()).ok_or(refused(""))
}

/// Requires `backup` to be `<data>\backups\<one plain name>`, where `<data>` is the folder that
/// holds the plan's folder (plans are written to `<data>\plans`): a swapped plan must not make
/// the administrator create folders, or move install entries, anywhere else. `<data>` is
/// compared after resolving both sides; the plan's folder has already been checked for links.
fn backup_in_data_folder(plan_path: &Path, backup: &Path) -> Result<(), String> {
    let refuse = || {
        format!(
            "{} must be the data folder's backups\\<name>",
            backup.display()
        )
    };
    let data = parent_of(plan_path).parent().ok_or_else(refuse)?;
    let plain = backup
        .components()
        .all(|c| !matches!(c, Component::CurDir | Component::ParentDir));
    let name_ok = backup
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(super::plan::is_plain_name);
    let backups = backup.parent().ok_or_else(refuse)?;
    let in_backups = backups
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("backups"));
    let same_data = match (
        std::fs::canonicalize(data),
        backups.parent().map(std::fs::canonicalize),
    ) {
        (Ok(a), Some(Ok(b))) => a == b,
        _ => false,
    };
    if plain && name_ok && in_backups && same_data {
        Ok(())
    } else {
        Err(refuse())
    }
}

/// The `--relink` helper: checks the plan at `plan_path`, whose text must have the hash `expected`
/// (see `checked_plan`), runs it with
/// `ops`, and writes the report to [`result_path`] (never over a file or through a link).
/// Returns the exit code: 0 applied, 1 failed (rolled back as the report says), 2 refused.
/// The code says how it went even when the report could not be written.
pub fn relink_helper(
    plan_path: &Path,
    expected: &str,
    detect: impl FnOnce() -> Option<Install>,
    ops: &dyn LinkOps,
) -> i32 {
    let (report, code) = match checked_plan(plan_path, expected, detect) {
        Ok(plan) => {
            let report = execute(&plan, ops);
            let code = if report.ok { 0 } else { 1 };
            (report, code)
        }
        Err(why) => (
            ExecReport {
                failed: Some(("plan".into(), why)),
                ..ExecReport::default()
            },
            2,
        ),
    };
    // A failure to report (or a plan folder that became a link) is only visible in the exit
    // code.
    let result = result_path(plan_path);
    if no_reparse_points(parent_of(&result)).is_ok() {
        let _ = write_result(&result, &report);
    }
    code
}

/// The folder holding `file` (the file itself when it has none).
fn parent_of(file: &Path) -> &Path {
    file.parent().unwrap_or(file)
}

fn write_result(path: &Path, report: &ExecReport) -> io::Result<()> {
    let json = serde_json::to_string_pretty(report).map_err(io::Error::other)?;
    create_new(path)?.write_all(json.as_bytes())
}

/// Starts this exe as administrator with `--relink "<path>" <hash>` (UAC asks; no window), waits
/// for it, and reads its report. Blocks: call it off the UI thread.
#[cfg(windows)]
pub fn run_elevated(plan: &PlanFile, owner: Option<isize>) -> io::Result<Elevation> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, INFINITE, WaitForSingleObject,
    };

    let exe = std::env::current_exe()?;
    // A stale result would be read as this run's.
    let result = result_path(&plan.path);
    match std::fs::remove_file(&result) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let params = format!("--relink \"{}\" {}", plan.path.display(), plan.hash);
    let process = match launch("runas", &exe, &params, owner, true) {
        Ok(p) => p,
        Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(Elevation::Cancelled),
        Err(e) => return Err(e),
    };
    if process.is_null() {
        return Err(io::Error::other(
            "the helper started without a process handle",
        ));
    }
    // SAFETY: `process` is the live handle `launch` returned; it is closed once.
    let code = unsafe {
        WaitForSingleObject(process, INFINITE);
        let mut code = 0u32;
        let got = GetExitCodeProcess(process, &mut code) != 0;
        let err = io::Error::last_os_error();
        CloseHandle(process);
        if !got {
            return Err(err);
        }
        code
    };
    let report = read_capped(&result, MAX_PLAN_BYTES)
        .ok()
        .and_then(|text| serde_json::from_str::<ExecReport>(&text).ok());
    Ok(outcome(code, report))
}

/// Starts `program <args>` as administrator (UAC asks; no window) and returns once it has
/// started, without waiting for it. A declined prompt is an `Interrupted` error.
#[cfg(windows)]
pub fn start_elevated(program: &Path, args: &str, owner: Option<isize>) -> io::Result<()> {
    launch("runas", program, args, owner, false).map(|_| ())
}

/// `ShellExecuteExW` with `verb` (`runas` asks for administrator rights), hidden, without error UI,
/// owned by `owner`. The program starts in its own folder: the editor's current one can be a
/// project, whose files must not be found first by a program that runs as administrator. With
/// `keep_process` it returns the process handle (which the caller must close); otherwise null.
/// A declined UAC prompt is an `Interrupted` error.
#[cfg(windows)]
fn launch(
    verb: &str,
    program: &Path,
    params: &str,
    owner: Option<isize>,
    keep_process: bool,
) -> io::Result<windows_sys::Win32::Foundation::HANDLE> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::ERROR_CANCELLED;
    use windows_sys::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
        ShellExecuteExW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(Some(0)).collect()
    }

    let verb = wide(verb.as_ref());
    let file = wide(program.as_os_str());
    let params = wide(params.as_ref());
    let folder = wide(parent_of(program).as_os_str());
    // SAFETY: SHELLEXECUTEINFOW is plain data; every pointer in it outlives the call.
    unsafe {
        let com = CoInitializeEx(
            std::ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
        if keep_process {
            info.fMask |= SEE_MASK_NOCLOSEPROCESS;
        }
        info.hwnd = owner.map_or(std::ptr::null_mut(), |h| h as _);
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.lpDirectory = folder.as_ptr();
        info.nShow = SW_HIDE;
        let started = ShellExecuteExW(&mut info) != 0;
        let err = io::Error::last_os_error();
        if com >= 0 {
            CoUninitialize();
        }
        if !started {
            if err.raw_os_error() == Some(ERROR_CANCELLED as i32) {
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "the administrator prompt was declined",
                ));
            }
            return Err(err);
        }
        Ok(if keep_process {
            info.hProcess
        } else {
            std::ptr::null_mut()
        })
    }
}

/// What the helper's exit code and report (when it left a readable one) mean.
fn outcome(code: u32, report: Option<ExecReport>) -> Elevation {
    const CHECK: &str = "the install may be partly changed; check it";
    match (code, report) {
        (0, Some(r)) if r.ok => Elevation::Done(r),
        (1 | 2, Some(r)) if !r.ok => Elevation::Done(r),
        (code, Some(_)) => Elevation::Failed(format!(
            "the helper's report does not match its exit code {code}; {CHECK}"
        )),
        (0, None) => Elevation::Applied,
        (2, None) => Elevation::Failed(
            "the helper refused the plan and left no report; the install was not changed".into(),
        ),
        (code, None) => Elevation::Failed(format!(
            "the helper exited with code {code} and left no report; {CHECK}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(ok: bool) -> ExecReport {
        ExecReport {
            ok,
            failed: (!ok).then(|| ("shell.nss".into(), "why".into())),
            ..ExecReport::default()
        }
    }

    fn failed(e: Elevation) -> String {
        match e {
            Elevation::Failed(why) => why,
            other => panic!("{other:?}"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_hash_is_sha256() {
        let of_abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(plan_hash(b"abc").unwrap(), of_abc);
    }

    /// The same call as for an administrator's program, with a verb that asks for nothing.
    #[cfg(windows)]
    #[test]
    fn a_program_starts_in_its_own_folder() {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        let td = tempfile::tempdir().unwrap();
        let program = td.path().join("program.exe");
        let windows = std::env::var_os("SystemRoot").unwrap();
        let cmd = Path::new(&windows).join("System32").join("cmd.exe");
        std::fs::copy(cmd, &program).unwrap();
        let process = launch("open", &program, "/c echo x> here.txt", None, true).unwrap();
        assert!(!process.is_null());
        // SAFETY: the live handle that `launch` returned, closed once.
        unsafe {
            WaitForSingleObject(process, 30_000);
            CloseHandle(process);
        }
        assert!(td.path().join("here.txt").exists());
    }

    #[test]
    fn exit_codes_and_reports() {
        assert_eq!(
            outcome(0, Some(report(true))),
            Elevation::Done(report(true))
        );
        assert!(failed(outcome(0, Some(report(false)))).contains("does not match"));
        assert_eq!(
            outcome(1, Some(report(false))),
            Elevation::Done(report(false))
        );
        assert!(failed(outcome(1, Some(report(true)))).contains("partly changed"));
        assert_eq!(
            outcome(2, Some(report(false))),
            Elevation::Done(report(false))
        );
        assert!(failed(outcome(2, None)).contains("the install was not changed"));
        assert_eq!(outcome(0, None), Elevation::Applied);
        assert!(failed(outcome(1, None)).contains("partly changed"));
        let unknown = failed(outcome(3221225477, None));
        assert!(unknown.contains("3221225477") && unknown.contains("partly changed"));
        assert!(failed(outcome(7, Some(report(false)))).contains("partly changed"));
    }
}
