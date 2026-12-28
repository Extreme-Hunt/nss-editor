# Menu First Implementation Plan

> This is a record of the work as it was done. What holds now is in the [status](../status.md).

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A preview checked against the real Shell and shown as the main view, with shorter forms and a "Live" status.

**Architecture:** The kit in `tools/shell-check` is separate from the app; its results become tests in `nss-preview`.
The layout is one new flag in `Panels`. The forms keep their rows and only choose which to draw, plus one new popup.

**Tech Stack:** Rust, egui 0.38, egui_kittest; PowerShell 5.1 for the kit (what a clean Windows has).

**Spec:** [2026-12-24-menu-first-design.md](../superpowers/specs/2026-12-24-menu-first-design.md)

## Global Constraints

- GNU toolchain, `--offline`, no new dependencies.
- Tests never touch the real install, the registry or the user's settings.
- The kit stops unless the registry says the machine is Microsoft's `Virtual Machine`.
- Every new control has a name for screen readers and works by keyboard; the window works at 1280x800.
- No names or private paths in files, commits or pictures.
- Each task ends with its tests, `cargo clippy --workspace --all-targets` and `cargo fmt --all --check` clean, and a commit.

## Review Focus

1. Selecting in the outline while the text is hidden, then Ctrl+V or Ctrl+D: it acts on the selected entry (task 3).
2. An external change or a failed save while the text is hidden: the prompt and the error still show (task 3).
3. A half-typed field that isn't applied yet: its row stays, although the field is unset in the text (task 6).
4. A property written under an alias, or twice: it shows as set and isn't offered again (task 6).
5. A project that stops being live while open, after a switch back: the status follows (task 4).

Tasks 1 and 2 need the user's VM. Tasks 3 to 6 don't depend on them and can go on meanwhile.

---

### Task 1: The kit

**Files:** Create `tools/shell-check/{run.ps1,README.md}` and `tools/shell-check/cases/<name>/{shell.nss,case.json}`

`case.json` has `target` (`file`, `folder`), `keys` (pressed after the menu opens, a picture after each) and `question`.

- [ ] One case first, `no-pos`: `run.ps1` checks for the VM, asks for Nilesoft Shell 1.9.18 to be installed, moves Shell's
      config aside, puts the case in place, reloads Shell, right-clicks the target and saves `results\no-pos.png`.
- [ ] On this PC: `run.ps1` stops with "This only runs in a virtual machine", and has changed nothing.
- [ ] The user runs that one case in the VM. Go on only when the picture shows the menu.
- [ ] The other cases, one per rule in section 1 of the spec. Each has a control entry with a known place or value, so
      that a menu that didn't load can't pass for an answer.
- [ ] `run.ps1` puts the config back also after an error, writes `results\report.json` (Shell and Windows versions, and
      Shell's log per case), and zips the results without the user or computer name.
- [ ] `run.ps1 -Installer <msi>`: installs, checks the files, "Open with" and `--version`, uninstalls, lists what is left.
- [ ] Commit: `test: a kit that photographs menus in the real Shell`

### Task 2: Make the preview agree

**Files:** Create `crates/nss-preview/tests/real_shell.rs`; modify `crates/nss-preview/src/{pipeline/,matchers.rs}` and
`crates/nss-eval/src/` where a case fails; modify `docs/reference/nss-language.md`, `docs/todo.md`

- [ ] Read each picture, and write the rows it shows as a test that loads the same `cases/<name>/shell.nss`:
      `assert_eq!(rows("no-pos"), [...])`. Windows' own entries are left out on both sides.
- [ ] Run `cargo test -p nss-preview --test real_shell`; list which cases fail.
- [ ] Fix each failure at the rule that causes it. `golden_user` must keep passing.
- [ ] Move the answered guesses from `docs/todo.md` to the language reference, as checked in Shell 1.9.18.
- [ ] Commit per rule: `fix: <rule> as in Shell 1.9.18`

### Task 3: Text on demand

**Files:** Modify `config.rs`, `app.rs`, `app/{layout,selection,settings,shortcuts}.rs`,
`ui/{status,menu_bar,find,problems,file_tree}.rs`; test `tests/ui_text_panel.rs` (all under `crates/nss-editor`)

**Produces:** `Settings::show_text: bool` (default `false`); `Panels::text: bool`;
`App::set_text_shown(&mut self, on: bool)` (saves); `App::open_text(&mut self)` (doesn't save);
`App::text_shown(&self) -> bool` (true also when the preview is hidden)

- [ ] The tests' common harness starts with the text shown, so existing tests keep testing the same thing.
- [ ] Failing tests:
  - `starts_with_the_preview_filling_the_middle`
  - `the_choice_is_saved`, by the button, by View and by Ctrl+E
  - `asking_for_text_opens_it_without_saving`: tree file, search result, problem, "Edit in text", source link, Ctrl+F
  - `selecting_an_entry_keeps_the_text_hidden`
  - `hiding_the_preview_shows_the_text`
  - `entry_shortcuts_use_the_selection_while_hidden` (Ctrl+D, Ctrl+V, Alt+Up)
  - `conflicts_and_save_errors_show_while_hidden`
  - `the_layout_fits_1280x800`
- [ ] Implement. While hidden, `pending_cursor` is applied to `App::cursor` without the editor. Otherwise it waits, and
      the entry shortcuts see an old position.
- [ ] Commit: `feat: the preview is the main view, the text opens on demand`

### Task 4: Live

**Files:** Modify `install/state.rs`, `app/install.rs`, `app.rs`, `ui/status.rs`; test `tests/{install_state,ui_shell}.rs`

**Produces:** `pub enum Live { Unknown, No, Yes { unlinked: Vec<String> } }`;
`pub fn live(install: Option<&Install>, project_root: Option<&Path>) -> Live`; `App::live(&self) -> &Live`, which
replaces `root_is_active`

- [ ] Failing tests: each row of the table in section 3; a `config` override counts as live with nothing unlinked; the
      status changes after a switch back; four names or more show as "3 names and N more".
- [ ] Implement. It is worked out in `refresh_active`, and again when the project's top level changes; never per frame.
- [ ] Commit: `feat: the status bar says whether the project is live`

### Task 5: Explanations

**Files:** Modify `crates/nss-model/src/{form,keys}.rs`

**Produces:** `FieldSpec::about: &'static str`; `KeyField::about: &'static str`

- [ ] Failing tests: every field and key has an explanation, of at most 90 characters, that doesn't just repeat its label.
- [ ] Write them from `docs/reference/nss-language.md` and Shell's documentation. Leave out what neither confirms.
- [ ] Commit: `feat: an explanation for every property`

### Task 6: Shorter forms

**Files:** Create `ui/inspector/add.rs`; modify `ui/inspector/{mod,rows,keys}.rs`; test `tests/ui_add_property.rs`,
`tests/ui_inspector_rows.rs`

**Consumes:** `about` from task 5.
**Produces:** `add::Choice { key: FieldKey, label, group, about, names: Vec<&'static str> }`;
`add::show(app, ui, &[Choice]) -> Option<FieldKey>`; `add::matches(choice: &Choice, query: &str) -> bool`

- [ ] Failing tests:
  - `only_set_fields_and_the_fixed_ones_show`; `command_shows_until_there_is_one`
  - `search_finds_label_name_alias_and_explanation`
  - `keyboard_adds_a_property_with_its_editor_focused`
  - `clearing_removes_the_row_and_focuses_add_property`; `undo_brings_it_back`
  - `an_unapplied_draft_keeps_its_row`
  - `an_alias_or_a_repeat_is_not_offered_again`
  - `theme_and_settings_work_the_same`; `a_key_set_in_another_file_shows`
- [ ] Rewrite the tests in `ui_inspector_rows.rs` that expect quiet lines; keep what they check about the rows.
- [ ] Implement, then commit: `feat: forms show what is set, the rest is under Add property`

### Task 7: Finish

- [ ] Run all tests, and try the real app on isolated settings: mouse, keyboard, 1280x800 and 1600x1000, 200 % zoom.
- [ ] Review with the `flawless-ui-ux` skill, and one independent review of the whole branch; fix what they find.
- [ ] New README pictures from a neutral folder; update the README text, `docs/todo.md` and the changed designs.
- [ ] Commit, then ask the user before merging.
