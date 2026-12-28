# Plan 6: Projects, export and symlink Apply (implementation plan)

> This is a record of the work as it was done. What holds now is in the [status](../status.md).

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Projects can be created, copied, exported and **applied**, which makes a project the live
Shell config by pointing the install folder's symlinks at it.
- One click switches back to an earlier set of links.
- Shell can be reloaded.
- Errors Shell writes to `shell.log` show up in the problems list.

**Architecture:**
- **`nss-editor/src/install/` (new):**
  - Install detection: registry, then default, then a manual setting.
  - Reading the state of each managed entry: a link and its target, a real file or folder, or
    missing.
  - A JSON **relink plan**.
  - A strict **plan executor** behind a `LinkOps` trait, so tests run against a fake.
  - The link history.
- **The elevated helper** is the same exe, started as `nss-editor --relink <plan.json>` through
  `ShellExecuteExW` with the verb `runas`.
  - It validates the plan again on its own, runs it, writes a result JSON next to the plan, and
    exits without opening a window.
  - The normal instance waits for it on a background thread and reads the result.
- **Projects and export** (`nss-editor/src/projects.rs`):
  - new from a template, copy, and export to a folder or a `.zip`;
  - they copy real content, never write through a link, and skip `.nss-editor/`.
- **UI:**
  - a Project menu, the Apply dialog, Switch back, Reload Shell;
  - the title bar shows "(active)" and unsaved changes;
  - `shell.log` lines appear in the problems list.

**Tech Stack:** as before, plus:
- the `zip` crate, newest 2.x, with `default-features = false` and `features = ["deflate"]` (pure
  Rust, builds on GNU);
- `serde` with `derive` as a direct dependency of nss-editor;
- windows-sys feature `Win32_System_Threading` for waiting on the helper.

**Spec:** `docs/superpowers/specs/2026-12-07-nss-editor-design.md`.
- §5.2: project, new/copy/open active, title bar.
- §9: export, Apply, real files, links, Switch back, Reload, install detection, `config` override.
- §2: the anti-goals.
- §3: elevation constraints.
- Reference `docs/reference/nss-language.md` §9 (shell.exe switches, reload, `shell.log`).

**Facts checked on a real install that uses links (2026-12-09, read only):**
- **Install folder:** `C:\Program Files\Nilesoft Shell`.
  - `shell.nss`, `imports`, `themes` and `scripts` are **symbolic links** into
    a project folder.
  - `LICENSE`, `readme.txt`, `shell.dll`, `shell.exe` and `shell.log` are real files.
- **Registry:**
  - `HKCR\CLSID\{BAE3934B-8A6A-4BFB-81BD-3FC599A1BAF1}\InprocServer32` (and `…BAF2`, `…BAF3`)
    gives `C:\Program Files\Nilesoft Shell\shell.dll`.
  - `HKCU\Software\Nilesoft\Shell` exists, with no `config` value.

## Global Constraints

- **The spec's anti-goals are binding:**
  - The install folder is touched only by an explicit Apply or Switch back that the user confirmed
    in the dialog.
  - Every Apply has a way back:
    - the previous link targets are recorded in the history **before** any change;
    - real files are moved to a timestamped backup **before** linking.
  - A symlink is never replaced with a real file.
  - Project files are never copied through a link into another project.
- **Only links are ever removed.** Removing an install entry means:
  - `fs::remove_file` for a file symlink;
  - `fs::remove_dir` for a directory symlink (never `remove_dir_all`), after `symlink_metadata`
    confirms it is a link.
  - A link's target is never deleted, opened for writing or followed during removal.
- **Never touched:**
  - `shell.exe`, `shell.dll`, `LICENSE`, `readme.txt`, `shell.log`;
  - any `*.exe` or `*.dll`;
  - `.nss-editor`.
  - The executor refuses a plan that names any of these.
- **Plans are validated twice:**
  - by the normal instance when it builds the plan;
  - again by the elevated helper, which trusts nothing in the JSON.
  - The rules are below in Task 3. A refused plan changes nothing.
- **All or nothing.** If any step fails, the executor undoes the steps already done, in reverse,
  and reports both the failure and the rollback result.
- **Tests never touch the real install, the registry (except reads in a `#[ignore]` test) or
  elevation.**
  - Executor tests use `FakeLinks`, plus real symlinks in a tempdir only when the process may
    create them. Otherwise those tests print "skipped: no symlink privilege" and pass.
  - Manual runs never click Apply, Switch back or "Restart Explorer". Those are for the user.
- **Nothing is executed** from configs or the preview (Plan 3). The only processes the editor
  starts are:
  - its own exe with `--relink`;
  - `shell.exe -restart`, and only on an explicit click.
- **Plan 4's and Plan 5's constraints still hold** for editing.
- **Toolchain:** never set `RUSTFLAGS`, and run cargo from the worktree root.

## Review Focus

1. **A directory link must be removed as a link (RF1).** Test `removing_dir_link_keeps_target`
   (Task 3).
   - With a real directory symlink in a tempdir (when privileged), plus the fake, run a plan that
     removes `imports`.
   - The link is gone, and the target folder and every file in it are untouched.
2. **A failure halfway rolls back (RF2).** Test `failure_rolls_back` (Task 3).
   - The fake fails the third of four steps. Afterwards every entry is in its original state, and
     the result names the failed step and "rolled back".
3. **Real files go to the backup first (RF3).** Test `real_files_backed_up_first` (Task 3).
   - With a real `shell.nss` and a real `imports\` folder in a fake install, they appear in
     `backups\<timestamp>\` with the same bytes before the links exist.
   - When the backup move fails, nothing changes.
4. **A tampered plan is refused by the helper (RF4).** Test `helper_rejects_bad_plans` (Task 3).
   It covers names with a `\` or `/`, `..`, protected names, a relative target, an install folder
   without `shell.dll`, and a version mismatch.
5. **Copying a linked project (RF5).** Test `copy_of_linked_project_is_real` (Task 2).
   - Copying a project whose `imports` is a directory link produces real files in the
     destination, and the source link is unchanged.
   - Copying into a folder inside the source, or into a non-empty folder, is refused.

---

### Task 1: Install detection and entry state

**Files:**
- Create: `crates/nss-editor/src/install/{mod.rs, detect.rs, state.rs}`.
- Modify:
  - `crates/nss-editor/src/{lib.rs, app.rs}`;
  - `crates/nss-editor/src/recent.rs`: rename it to `config.rs`, keeping `load_recent` and
    `push_recent`, and add the settings below.
- Test: `crates/nss-editor/tests/install_state.rs`.

**Interfaces:**
- **Produces:**
  - `pub struct Install { pub dir: PathBuf, pub found_by: FoundBy, pub config_override: Option<PathBuf> }`.
  - `pub enum FoundBy { Registry, Default, Manual }`.
  - `pub fn detect(settings: &Settings, reg: &dyn RegRead) -> Option<Install>`. It tries, in order:
    1. `Settings.install_dir` (Manual);
    2. the default value of `HKCR\CLSID\{BAE3934B-8A6A-4BFB-81BD-3FC599A1BAF1}\InprocServer32`,
       taking its parent folder (Registry);
    3. `C:\Program Files\Nilesoft Shell` (Default).
    A candidate counts only when it contains `shell.dll`.
  - `config_override`: the string value `config` under `HKCU\Software\Nilesoft\Shell`, then
    `HKLM\SOFTWARE\Nilesoft\Shell`, when present and non-empty.
  - `pub trait RegRead { fn string(&self, root: RegRoot, key: &str, value: &str) -> Option<String>; }`,
    with `RealReg` built on Plan 3's `reg_get` code and a `FakeReg` for tests.
  - `pub enum EntryState { Link { target: PathBuf, dir: bool }, RealFile, RealDir, Missing }`.
  - `pub fn entry_state(path: &Path) -> EntryState`, using `symlink_metadata` and `read_link`.
  - `pub fn managed_names(project_root: &Path, install: &Path) -> Vec<String>`:
    - `shell.nss`, `imports`, `themes`, `scripts`;
    - every other top-level entry of the project except `.nss-editor`, `.git` and protected names;
    - every install entry that is a link, even when the project lacks it.
    - Sorted, without duplicates.
  - `pub fn active_project(install: &Install) -> Option<PathBuf>`:
    - with an override, the parent of `config_override`;
    - otherwise, when `shell.nss` is a link, the parent of its target;
    - otherwise None.
  - `Settings { install_dir: Option<PathBuf> }` in `config.rs`, stored as `settings.json` next to
    `recent.json`.
- **App:**
  - `App.install: Option<Install>` is detected once at start-up, and again when the manual
    setting changes.
  - Tests get `App::with_install(Option<Install>)`, so they never read the registry.

- [ ] **Step 1: Write the tests.**
  - `detect_order`: with `FakeReg` and tempdir installs, a manual setting wins over the registry,
    and the registry wins over the default. A candidate without `shell.dll` is skipped.
  - `override_read`: `FakeReg` with `config = D:\x\shell.nss` gives that override, and
    `active_project` is `D:\x`.
  - `entry_states`: a real file, a real folder, missing, and a link (when the process can create
    one).
  - `managed_names_union`: a project with `extra.nss` and an install with a dangling link `old`
    lists both. `shell.dll` is never listed.
  - `#[ignore] real_install_detected`: on this machine, `detect` finds
    `C:\Program Files\Nilesoft Shell` by Registry. It is read only.
- [ ] **Step 2:** Confirm RED, implement, GREEN.
- [ ] **Step 3: Commit** with `feat(editor): find the Shell install and read its entries`.

### Task 2: Projects: new, copy, open active, export

**Files:**
- Create: `crates/nss-editor/src/projects.rs`.
- Modify: `crates/nss-editor/Cargo.toml` (`zip`).
- Test: `crates/nss-editor/tests/projects.rs`.

**Interfaces:**
- **Produces:**
  - `pub fn new_project(dest: &Path) -> io::Result<()>`.
    - It writes the template: a `shell.nss` with an empty `settings{}`, a commented `import` line
      example, and one example `item`, plus empty `imports/` and `themes/` folders.
    - It refuses a non-empty `dest`.
  - `pub fn copy_project(src: &Path, dest: &Path) -> io::Result<CopyReport>`.
    - It copies every file under `src` (the whole folder tree, not only imported files), following links when **reading**.
    - It writes only real files and folders under `dest`.
    - It skips `.nss-editor` and `.git`.
    - It refuses when `dest` is non-empty, equals `src`, is inside `src`, or `src` is inside `dest`.
      All paths are compared after `canonicalize`.
    - It refuses when any folder on the path to `dest` is a link into `src`.
    - A link cycle is skipped and listed in `CopyReport.skipped`.
  - `pub fn export_zip(src: &Path, zip_path: &Path) -> io::Result<CopyReport>`: the same file set,
    stored with `/` paths relative to the project root and deflated.
  - **Export to a folder** is `copy_project`.
- **Project menu** (`ui/menu_bar.rs`):
  - "New project…": pick a folder, create it, open it.
  - "Copy project…": pick the destination, copy, open the copy.
  - "Open active project": `active_project`. With none, it shows "The install holds real files;
    Apply a project to make one active". The spec's "turn them into a project" offer comes with
    Apply's backup in Task 4.
  - "Export to folder…", "Export to zip…".
  - The "Apply…" and "Switch back…" placeholders are wired in Task 4.
- **Title bar** (`ViewportCommand::Title`, sent only when it changes):
  - `NSS Editor — <project folder name>`;
  - ` (active)` when `active_project` equals the open root (compared canonically);
  - ` •` when any file is dirty.

- [ ] **Step 1: Write the tests.**
  - `copy_of_linked_project_is_real` (RF5).
  - `copy_refuses_bad_destinations`: a non-empty destination, a destination inside the source, and
    the source itself.
  - `export_zip_lists_files`: the zip's entry names equal the project's files minus `.nss-editor`,
    and the bytes match.
  - `new_project_opens`: the template parses with no diagnostics.
  - `title_marks_active_and_dirty` (kittest, with `with_install` pointing at a fake install whose
    `shell.nss` is a link to the fixture, or skipped without link privilege): the title has
    "(active)", and gains "•" after an edit.
- [ ] **Step 2:** Confirm RED, implement, GREEN.
- [ ] **Step 3: Commit** with `feat(editor): new, copy and export projects; title shows active and unsaved`.

### Task 3: The relink plan and its executor

**Files:**
- Create: `crates/nss-editor/src/install/{plan.rs, exec.rs, history.rs}`.
- Test: `crates/nss-editor/tests/relink.rs`.

**Interfaces:**
- **Produces:**
  - `#[derive(Serialize, Deserialize)] pub struct RelinkPlan { pub version: u32 /* 1 */, pub install_dir: PathBuf, pub backup_dir: PathBuf, pub steps: Vec<Step> }`.
  - `pub struct Step { pub name: String, pub expect: Expect, pub action: Action }`.
  - `pub enum Expect { Link(PathBuf), RealFile, RealDir, Missing }`: the state seen when the plan
    was built. The executor refuses a step whose entry no longer matches, before any change.
  - `pub enum Action { Link { target: PathBuf, dir: bool }, Unlink, Keep }`.
  - `pub fn build_plan(install: &Install, project_root: &Path, remove: &BTreeSet<String>, now: SystemTime) -> Result<RelinkPlan, PlanError>`.
    - Each managed name the project has becomes a `Link` to `project_root/<name>`, with `dir`
      taken from the project entry.
    - A name in `remove` becomes `Unlink`, allowed only when its state is `Link`.
    - Everything else is `Keep`.
    - `backup_dir` is `%LOCALAPPDATA%\nss-editor\backups\<YYYYMMDD-HHMMSS>`.
  - `pub fn validate(plan: &RelinkPlan) -> Result<(), PlanError>`, used by both instances.
  - `pub fn execute(plan: &RelinkPlan, ops: &dyn LinkOps) -> ExecReport`.
  - `pub trait LinkOps { fn state(&self, p: &Path) -> EntryState; fn symlink(&self, target: &Path, link: &Path, dir: bool) -> io::Result<()>; fn unlink(&self, link: &Path, dir: bool) -> io::Result<()>; fn move_to(&self, from: &Path, to: &Path) -> io::Result<()>; fn create_dir_all(&self, p: &Path) -> io::Result<()>; }`.
    - `RealLinks` implements it on std. `unlink` checks `symlink_metadata().file_type().is_symlink()`
      first, then calls `remove_file` or `remove_dir`. `move_to` renames, falling back to
      copy-then-remove across volumes; the remove deletes real files only.
    - `FakeLinks` is an in-memory map with failure injection: `fail_at(step_index)`.
  - `pub struct ExecReport { pub ok: bool, pub done: Vec<String>, pub failed: Option<(String, String)>, pub rolled_back: bool, pub rollback_errors: Vec<String> }`, serialisable.
  - `history.rs`:
    - `pub struct LinkSet { pub time: String, pub install_dir: PathBuf, pub links: BTreeMap<String, Option<PathBuf>> }`.
    - `pub fn record(dir: &Path, set: LinkSet) -> io::Result<()>`, appending to
      `link-history.json` and keeping 50 entries.
    - `pub fn load(dir: &Path) -> Vec<LinkSet>`. A malformed file is kept as `.bad`, as with Plan
      3's store.
- **Validation rules:**
  - `version == 1`.
  - `install_dir` is absolute, exists and contains `shell.dll`.
  - Every `name` is one normal path component: no `\`, `/`, `:`, `..` or `.`, and it is not empty.
  - No name is protected (see Global Constraints), compared case-insensitively.
  - Every `Link` target is absolute and exists.
  - `backup_dir` is absolute and outside `install_dir`.
  - No duplicate names.
- **Execution order per step:**
  1. Check `expect`; a mismatch fails.
  2. For `Link` over a `RealFile`/`RealDir`: move it to `backup_dir/<name>`.
  3. For `Link` over a `Link`: unlink it.
  4. Create the link.
  5. For `Unlink`: unlink.
  - Each completed sub-step is pushed on an undo list, and rollback replays the undo list in
    reverse: re-link the old target, move the backup back, remove a link that was created.

- [ ] **Step 1: Write the tests.**
  - `removing_dir_link_keeps_target` (RF1).
  - `failure_rolls_back` (RF2).
  - `real_files_backed_up_first` (RF3).
  - `helper_rejects_bad_plans` (RF4).
  - `stale_expect_refused`: an entry that changed between building and executing refuses the whole
    plan, before any change.
  - `plan_roundtrips_json`.
  - `history_keeps_50_and_survives_garbage`.
- [ ] **Step 2:** Confirm RED, implement, GREEN.
- [ ] **Step 3: Commit** with `feat(editor): validated relink plans with rollback and link history`.

### Task 4: The elevated helper and the Apply dialog

**Files:**
- Create:
  - `crates/nss-editor/src/install/elevate.rs`;
  - `crates/nss-editor/src/ui/apply.rs`.
- Modify:
  - `crates/nss-editor/src/main.rs`: `--relink` handling before eframe starts;
  - `crates/nss-editor/src/{app.rs, ui/menu_bar.rs}`;
  - `crates/nss-editor/Cargo.toml`: the windows-sys feature.
- Test: `crates/nss-editor/tests/ui_apply.rs`.

**Interfaces:**
- **`main.rs`:** with `--relink <plan.json>`, it:
  - reads the plan;
  - runs `validate`, then `execute(RealLinks)`;
  - writes `<plan>.result.json`;
  - exits with code 0 on success, 1 on failure, 2 on an invalid plan.
  - It opens no window.
- **`elevate.rs`:**
  - `pub fn run_elevated(plan_path: &Path) -> io::Result<Elevation>`:
    - `ShellExecuteExW` with `lpVerb = "runas"`, the current exe, args
      `--relink "<plan_path>"`, `SEE_MASK_NOCLOSEPROCESS`, and `SW_HIDE`;
    - it then waits with `WaitForSingleObject` on a background thread, and the UI polls a channel.
  - `pub enum Elevation { Done(ExecReport), Cancelled /* UAC declined: ERROR_CANCELLED */, Failed(String) }`.
  - The plan file is written to `%LOCALAPPDATA%\nss-editor\plans\<timestamp>.json`.
- **`App` seam for tests:** `App::with_elevator(Box<dyn Fn(&Path) -> Elevation>)`. Tests pass a
  closure that runs `execute(FakeLinks)` and never elevates.
- **The Apply dialog** (Project → "Apply…", enabled only when the open project isn't the active
  one) is an `egui::Modal` showing:
  1. **A table:**
     - Columns: name, current state ("→ <target>", "real file", "real folder", "missing"), and
       the new state ("→ <project>/<name>", "unchanged", "link removed").
     - An install link the project lacks gets a checkbox "remove link (target kept)", unticked by
       default.
     - Real files show "moves to backups\<timestamp>\ first".
  2. **The diagnostics summary:** the error and warning counts of the open project, with a red
     "This project has N errors; Shell may fail to load it" when errors > 0.
  3. **Warnings:**
     - with a `config_override`: "The registry `config` value points at <path>; Shell reads that
       file, so these links won't take effect".
     - when the install was found by Default or Manual: "Install folder: <dir> (not confirmed by
       the registry)".
     - when there are unsaved files: "Unsaved changes in N files; Shell will read the saved
       versions". It offers "Save all first", ticked.
  4. **Buttons:** "Apply (administrator)" and Cancel. Apply:
     - records the current links as a `LinkSet` in the history **before** elevating;
     - runs the elevator;
     - shows the result, and on success calls `active_project` again, so the title gains
       "(active)" and the Reload prompt (Task 5) opens.
     - On `Cancelled`, it shows "Apply cancelled; nothing changed".
     - On failure, it shows the report: the failed step, and whether it was rolled back.
     - When files were backed up, it offers "Open the backup as a project".

- [ ] **Step 1: Write the tests** (kittest with `with_install` on a tempdir fake install and
  `with_elevator`):
  - `apply_dialog_lists_entries`: link, real file, missing, and an extra install link with its
    checkbox.
  - `apply_records_history_first`: when the fake elevator fails, the history still has the
    pre-apply set, and the report says "rolled back".
  - `apply_cancelled_changes_nothing`.
  - `apply_warns_on_override_and_errors`.
  - `relink_cli_rejects_invalid`: run the built binary with `--relink` and an invalid plan. The
    exit code is 2 and the fake install is untouched. Use `env!("CARGO_BIN_EXE_nss-editor")`.
- [ ] **Step 2:** Confirm RED, implement, GREEN. Do a manual run: launch, open the Apply dialog on
  the user's real install, screenshot it, then **Cancel**. Never confirm.
- [ ] **Step 3: Commit** with `feat(editor): Apply via an elevated relink helper`.

### Task 5: Switch back, Reload Shell and `shell.log`

**Files:**
- Create:
  - `crates/nss-editor/src/install/shell_log.rs`;
  - `crates/nss-editor/src/ui/switch_back.rs`.
- Modify:
  - `crates/nss-editor/src/{app.rs, ui/apply.rs, ui/problems.rs, ui/menu_bar.rs}`;
  - `docs/todo.md`.
- Test: `crates/nss-editor/tests/ui_switch_back.rs`, `crates/nss-editor/tests/shell_log.rs`.

**Interfaces:**
- **Switch back…** (Project menu):
  - It lists the history, newest first: time, the project folder each set pointed at, and the
    differences from the current links.
  - "Restore" builds a `RelinkPlan` from that `LinkSet`:
    - each recorded target becomes `Link`;
    - each recorded `None` (no entry) becomes `Unlink` when the entry is now a link;
    - a recorded target that no longer exists makes the plan refuse, with the name and the missing
      path.
  - It then goes through the same confirm table, history recording and elevator as Apply.
- **Reload Shell** opens after a successful Apply or Restore, after Save when the open project is
  active, and from the Project menu. It offers:
  - (a) "I'll Ctrl+right-click myself" (the default);
  - (b) "Restart Explorer": runs `<install>\shell.exe -restart` elevated through the same
    `ShellExecuteExW` path with `runas`. It is never run by tests.
  - Option (a) only closes the prompt.
  - **`shell.log`:**
    - Before the prompt, the app records the length of `<install>\shell.log`.
    - "Check shell.log" (and, after option (b), automatically after 3 s) reads the bytes after that
      length.
    - New lines appear in the problems list as "Shell: <line>", with no file location. They stay
      until the next check.
  - `pub fn new_log_lines(path: &Path, from_len: u64) -> io::Result<Vec<String>>`:
    - it decodes UTF-8 or UTF-16LE with a BOM, lossily;
    - a shorter file means the log was rotated, so it reads from 0.
- **Settings:** Project → "Install folder…" shows the detected folder and how it was found, and
  lets the user pick a folder manually (saved in `settings.json`). "Reset" goes back to detection.
- **Docs:** `docs/todo.md`:
  - mark Plan 6 [x];
  - add a "Projects and Apply" note: what Apply changes, where backups and history live, how to
    switch back, and that the user does the first real Apply.

- [ ] **Step 1: Write the tests.**
  - `restore_builds_inverse_plan`: apply project A, then B, through the fake elevator. Restoring
    the A set relinks to A.
  - `restore_refuses_missing_target`.
  - `log_lines_after_offset`: lines appended after the recorded length are returned; covers a
    rotated log and UTF-16LE.
  - `shell_log_in_problems` (kittest): with a fake install whose log gains a line after "Check
    shell.log", the problems list shows "Shell: …".
  - `reload_default_runs_nothing`: choosing (a) starts no process. The process-starter seam counts
    zero calls.
- [ ] **Step 2:** Confirm RED, implement, GREEN. Then run the full workspace tests, clippy with
  `-D warnings`, and `fmt --check`. Do a manual run: open the Switch back list and the Reload
  prompt, screenshot them, and Cancel.
- [ ] **Step 3: Commit** with `feat(editor): switch back, reload Shell, shell.log in problems; docs for Plan 6`.

---

## Decisions made in this plan (for the user to confirm)

- **D1: the first real Apply is the user's.** No test or manual run during the build clicks Apply,
  Switch back or "Restart Explorer" on a real install.
- **D2: the history is recorded before elevating.** A crash or UAC cancel leaves an extra history
  entry, never a missing one.
- **D3: install links the project lacks** stay unless ticked. Unticked links keep pointing into
  the old project, so Apply can leave a mixed set; the dialog shows this.
- **D4: unsaved changes.** Apply offers "Save all first", ticked by default, because Shell reads
  only saved files.
- **D5: the `config` override** is read from `HKCU\Software\Nilesoft\Shell` and then
  `HKLM\SOFTWARE\Nilesoft\Shell`. On the machine looked at, the HKCU key exists with no `config` value.
  Where Shell itself looks wasn't verified in Shell's source.
- **D6: `shell.log` lines** are shown raw, because their format isn't documented.
