# Editor gaps: implementation plan

> This is a record of the work as it was done. What holds now is in the [status](../status.md).

**Goal:** build the [approved design](../superpowers/specs/2026-12-22-editor-gaps-design.md).
**Approach:** split the two big files first, then build independent packages in parallel worktrees
and merge them one at a time, with the full suite after each round.

## Constraints for every task

- GNU toolchain, `--offline`, never set `RUSTFLAGS`, no new dependencies. Clippy (all targets) and fmt clean.
- Tests use temp folders and `egui_kittest`; never the real install, registry or user settings.
- Every edit goes through `App::edit_file` or `App::edit_two_files`: one undo step, minimal text edits.
- Test first; UI tests type character by character. New controls have a keyboard route and a name.

## Tasks

- [x] **1. Split** `app.rs` and `pipeline.rs` into submodules. Code only moves; same tests, same results.
- [x] **2. Inspector** (`ui/inspector/*`): one line per unset field; Set / × / ƒx; counts on closed groups;
  the same rows in theme and settings forms.
  Tests: an unset field has no editor; Set opens it with the focus in it; × clears in one undo step; ƒx and
  back keeps the text; a bare-word field can be set bare; groups count.
- [x] **3. Outline and left panel** (`ui/outline.rs`, `ui/file_tree.rs`): evaluated titles; import
  checkboxes on file rows; a group for the other imports.
  Tests: title from a variable; undetermined title falls back to the text; a file imported twice and a
  missing import stay in the group; the checkbox toggles the right line.
- [x] **4. Entry actions** (`app/entries.rs`, row menus, Edit menu): duplicate, copy, cut, paste, move.
  Tests: byte-exact results with comments and CRLF; paste of something that isn't entries is refused;
  Ctrl+C in a text field copies text; move stops at the ends; each is one undo step; the moved entry
  stays selected.
- [x] **5. Find** (`ui/find.rs`): bar in the file, results list for the project, unsaved text included.
  Tests: next/previous wrap; case-insensitive by default; matches in non-ASCII text select the right bytes; Esc
  returns the focus.
- [x] **6. Start screen and panel sizes** (`ui/start.rs`, `app/layout.rs`, `config.rs`).
  Tests: a recent project that is gone says so and stays usable; sizes survive a restart; a saved size too large for
  the window is capped; old `settings.json` still loads.
- [x] **7. Autocomplete** (`nss-model/src/complete.rs`, `ui/complete.rs`), after 5 (same editor file).
  Tests: what is offered by position; nothing in comments and plain strings; Enter, Tab, Esc and arrows; accepting
  is one undo step; ƒx fields too.
- [x] **8. Finish:** full suite, clippy, fmt, release build, before/after screenshots, `docs/todo.md`.

## Review focus

1. Pasting text copied from elsewhere: only valid entries, otherwise refused with a reason.
2. Shortcuts while a text field, the picker or a dialog has the focus: they never act on an entry.
3. Unfinished text around the caret: completion and moves never damage it.
4. CRLF and non-ASCII files: right offsets everywhere.
5. A 760×560 window: every new control still reachable.
