# NSS Editor: the work so far

> This is a record of the work as it was done. What holds now is in the [status](status.md).

Spec: [docs/superpowers/specs/2026-12-07-nss-editor-design.md](superpowers/specs/2026-12-07-nss-editor-design.md)
Language reference: [docs/reference/nss-language.md](reference/nss-language.md)

**Now:** [columns](plans/2026-12-27-columns.md) ([design](superpowers/specs/2026-12-27-columns-design.md)), built on branch `columns`; see [its review](#review-columns-of-2026-12-27).
  - [x] Stage 1: two looks, top bar and tabs (tasks 1-2)
  - [x] Stage 2: columns, details, Windows' entries, Preview tab (tasks 3-8)
  - [x] Stage 3: the other tabs and pages (tasks 9-14)
  - [x] Stage 4: check everything, README (task 15)
  - [x] The review with the list of concerns, until nothing important was left
  - [ ] The file dialogs, the kit and the installer by hand

**Before that:** [menu first](plans/2026-12-24-menu-first.md) ([design](superpowers/specs/2026-12-24-menu-first-design.md)), built; the columns replaced its window.
  - [x] The preview fills the middle; the text opens with Show text, Ctrl+E, or when something asks for it.
  - [x] The status bar says whether the project is live.
  - [x] Forms show what is set; Add property finds the rest, each with a line of explanation.
  - [x] A test kit that photographs menus in the real Shell (`tools/shell-check`), for a virtual machine.
  - [x] The kit refuses to run on a physical PC and changes nothing there.
  - [ ] Run the kit in the VM.
  - [ ] Make the pictures into tests, fix the preview where Shell differs, and settle the guesses below.

## Roadmap

The work is split into six plans. Each plan ends with software that works and is tested. A plan's
document is written when the previous plan is done, so it can build on the real APIs.

- [x] **Plan 1: Lossless parser and model** ([plan](plans/2026-12-07-plan-1-syntax-and-model.md))
  - Covers the `nss-syntax` and `nss-model` crates, minimal text edits, and project and import-graph
    loading.
  - **Delivers:** all 21 fixtures round-trip byte-for-byte with zero errors, and form-style edits
    stay local.
- [x] **Plan 2: App shell, text editor, diagnostics** ([plan](plans/2026-12-08-plan-2-app-shell-and-diagnostics.md))
  - **Opens with the items deferred from Plan 1's final review:**
    - A `literal_value()` decoder, plus a property test that `string_literal` round-trips through
      it.
    - `Entry::prop`/`props`, and `entry_at(offset)` for selection sync.
    - Container-kind checks on insert and move (no `section`/assignment inside a menu body).
    - `prop_list` recovery at entry keywords.
    - An overlap guard in `apply_edits`.
    - A two-file move API that checks file identity, replacing `move_entry`'s text-equality guard.
  - The eframe app with three panels.
  - The project file tree and outline.
  - A text editor with syntax highlighting.
  - Per-file undo/redo and save.
  - File watching: reload silently when the file is clean, prompt when there are unsaved edits.
  - Selection sync between the outline and the text.
  - Diagnostics:
    - The schema of every `settings`/`theme` key and every item property, with types, ranges and
      allowed contexts.
    - Typo suggestions.
    - Flags for legacy syntax and missing imports.
  - Cross-file `flatten`, including partial imports.
  - **Delivers:** a usable `.nss` editor with an outline and a problems list.
- [x] **Plan 3: Evaluator and preview** ([plan](plans/2026-12-08-plan-3-evaluator-and-preview.md))
  - `nss-eval`:
    - The expression grammar and namespaces.
    - Read-only system queries hit the real system; side effects are stubbed.
    - Step and time caps, so evaluation can't hang.
  - Scenarios, saved in `.nss-editor/scenarios.toml`.
  - The system-items table, kept as TOML.
  - The `nss-preview` pipeline: system items → modify/remove → new items → positions.
  - Theme-driven painting, including fonts and icons (SVG via resvg, exe/ico icons, glyphs).
  - Hover submenus and click-to-select.
  - **Delivers:** a live preview of the user's real config for any scenario.
- [x] **Plan 4: Inspector forms** ([plan](plans/2026-12-09-plan-4-inspector-forms.md))
  - Per-entry forms, with an unset / literal / expression mode on every field.
  - Evaluated values shown next to each field.
  - Add, delete and drag-to-move entries in the outline and the preview, following the `pos=`/`menu=`
    rule.
  - Import on/off toggles.
  - **Delivers:** click-to-edit, the main way of working.
- [x] **Plan 5: Theme, settings and image editors** ([plan](plans/2026-12-09-plan-5-theme-settings-images.md))
  - Full theme and settings forms showing each value's source location.
  - Gradient stops.
  - The image picker: built-ins, Shell glyph font, Segoe glyphs, files, inline SVG, color swatch.
  - Variable and image-declaration lists.
- [x] **Plan 6: Projects and symlink Apply** ([plan](plans/2026-12-09-plan-6-projects-apply.md))
  - New project, copy a project, and open the active project.
  - Detect the install folder and the registry `config` override.
  - Export to a folder or zip.
  - The Apply dialog, the elevated `--relink` helper, link history and switch back.
  - Backups of real files.
  - Reload Shell (Ctrl+right-click or `shell.exe -restart`).
  - Surfacing `shell.log` errors.
- [x] **Plan 7: Preview fidelity and backdrops** ([plan](plans/2026-12-09-plan-7-preview-fidelity.md))
  - Font faces by weight; Shell's own glyph font from `shell.dll`; icons from `inherit`, commands
    and packages.
  - Windows 11 item tables, `this.count`, default position; Shift-only items; Windows version and
    mouse buttons in the scenario bar.
  - Preview backdrops (dark, light, checkered, image, wallpaper) and translucency.
- [x] **Plan 8: Code editor polish, preview layout and formatting** ([plan](plans/2026-12-09-plan-8-editor-polish.md))
  - Line numbers always shown, current line, bracket match, problem markers.
  - Preview above, below, left or right of the editor.
  - Whitespace-only formatter: Format document (Shift+Alt+F), optional format on save.

## Current

Plans 1–8 are **done** (2026-12-09). The findings of the 2026-12-22 code review are fixed, except
those listed under [Review: fixes of 2026-12-22](#review-fixes-of-2026-12-22).
- **Run it:** `cargo run --release -p nss-editor -- <project folder>`. Without a folder it starts with
  the recent projects, Open folder, Open active project and New project.
- **Find:** Ctrl+F in the file, Ctrl+Shift+F in the project (unsaved text included), F3 and Shift+F3
  for the next and previous match, Esc to close.
- **Panels:** the sizes you drag are kept in `settings.json`; a small window does not overwrite them.
- **Editor (Plan 8):** the editor always shows line numbers, highlights the current line and the
  bracket matching the one at the caret, and marks lines with an error or warning in the gutter
  (click a marker to select the problem). More > Edit > "Format document" (Shift+Alt+F) formats the
  open file as one undo step; "Format all project files" formats every `.nss` file of the project: files with unsaved changes are
  formatted in the editor and stay unsaved, the others are formatted and saved. A file with
  parse errors is never formatted (the status bar says how many errors to fix). More > Edit
  also has "Format on save" (off by default) and "Indent": Detect (the file's own), Tabs, 2
  spaces or 4 spaces; both are saved in `settings.json`.
  - **House style** (there is no official `.nss` standard, D1; formatting changes whitespace
    only and never reflows a line, D2):
    1. Each line that starts with a token is indented one level per enclosing bracket (`{`,
       `[`, `(`). Brackets opened on the same line count as one level (`foo([` indents its
       continuation lines once), and a line starting with closers takes the depth outside them.
    2. Lines inside a multi-line string or comment keep their text exactly.
    3. No trailing whitespace; at most one blank line in a row, and at most one before the first
       token; no blank line right after `{` (also when a comment follows the `{` on its line)
       or right before `}`.
    4. Inside every property list (`item`, `menu`, `separator`, `modify`, `remove`, ...), any
       run of spaces or tabs within a line between properties (or before a comment) becomes
       one space, so **hand-aligned columns collapse**. There is no space after `(` or before
       `)`, except that `( // note` keeps one space before the comment. Spacing around `=` and
       everything outside property lists stays as written.
    5. No line breaks are inserted or joined (except removed blank lines); long lines are never
       reflowed.
    6. Line endings and the final newline (or its absence) stay as the file has them.
  - **Indent: Detect** uses a tab if any indented code line starts with one, else the smallest
    number of spaces per level found, else 4 spaces when nothing is indented.
  - **Format all project files** skips, and lists in the status bar, files with parse errors,
    files that changed on disk since the editor read them, and files that would be written
    through a link out of the project. **Format on save** with parse errors still saves, just
    unformatted, and the status bar says why.
- **Preview fidelity (Plan 7):** the preview uses the font face for `font.weight`, Shell's own
  glyph font from the install's `shell.dll`, icons from `inherit`, commands and packages, the
  Windows 11 item tables, and Shift-only items. The page behind "Right-click on" has the situation, what is selected, held keys and
  mouse buttons, the Windows version and theme, and what is behind the menu. The menu is drawn over Dark (default), Light,
  Checkered, an image file (png, jpg, bmp) or your desktop wallpaper, with its real
  `background.opacity`. An acrylic or mica menu (`background.effect` 3, 4 or 5) shows a blurred
  copy of the backdrop under it, tinted by `effect = [3, tint, opacity]`; Windows' noise texture
  and the live blur of other windows are not reproduced. The choice is saved in `settings.json`.
  A missing or unreadable image (or no wallpaper image) falls back to Checkered with a note
  beside the selector.
- **The window:** the tabs Menu, Preview, Rules, Theme, Settings, Files and Text (Ctrl+1 to Ctrl+7), and pages over
  them for the situation, Find, Add property, an icon, Apply and the start.
  - **Menu** has a column for each open submenu and the form of the selected entry. A row says whether it is
    Windows' own, whether it doesn't show now ("Not shown") and whether it has a condition (a half circle).
  - **Preview** shows the menu for the situation chosen there or under "Right-click on" (File, Folder, Desktop,
    Taskbar, or your own, stored in `.nss-editor/scenarios.toml`). Hover a submenu to open it; click a row to
    select its entry. "In the preview" in the form says why the entry is shown or hidden.
- **Editing:** select an entry and its form shows beside it.
  - **Forms:** an unset field is one line: "Set" opens its editor, "▾" has the other ways to write it
    (a bare word, an expression). A set field has ƒx (value or expression) and × (clear), with what
    it evaluates to when the editor does not say it. Nothing is rewritten until you change that field, and
    undo covers every edit.
  - **Add and delete:** "Add" in the heading of a column, "Add below" in the form, or right-click a row for
    Add after / Add inside / Delete. The Del key deletes the selected entry unless a text field
    has keyboard focus. Clicking a row moves the text caret to the entry
    without focusing the editor, so Del right after a row click deletes that entry.
  - **Copy, paste and move:** Ctrl+C, Ctrl+X, Ctrl+V and Ctrl+D (duplicate) act on the selected entry,
    Alt+Up and Alt+Down move it; all are in the row menus and under More > Edit too. In the code,
    C, X and V are for text. Only whole, valid entries can be pasted; a variable or image whose
    name is taken gets a new one.
  - **Names of rows:** the title as the menu shows it in the situation; the tooltip has the expression.
    An entry without a title shows its image or command as written.
  - **Drag and drop:** drag a row in the columns or the preview. The tooltip says what will
    change. A drop into a menu you don't control edits `menu=`/`pos=`, or adds a `modify` rule in
    the file that holds your modify rules. A preview drop is first tried on a copy of the project
    and only offered when the rebuilt menu shows exactly that move in the current situation;
    otherwise the tooltip says why not.
  - **Values that can't be written** (an unfinished ƒx, say) stay in the field with "not applied:
    <reason>", and the file keeps its last good value. Such a draft does not count as unsaved.
  - **Imports:** the Files tab has "Shell uses this file" for an imported file. Toggling comments or uncomments the `import` line (adds or removes `// `).
  - **Theme and settings:** a tab each: the groups, their keys, and the chosen key's value.
    - Each key shows its sources as links: the winning one, then the ones it overrides ("instead of").
    - Editing a key changes the winning source, never an overridden one.
    - A key set nowhere is added to the file under "New keys go to" (by default the file with
      the last write of that section, here `imports/theme.nss`). The combo changes it for the
      session.
    - A key can be unset, a value, ƒx, or `default` where Shell accepts it.
  - **Gradients:** `background.gradient.stop` has a stop editor (colour, offset, opacity).
    Dragging a stop past another one does not reorder the stops in the text. The focus point
    (`fx`, `fy`) is ignored in the preview.
  - **Icons:** "Change icon" and the "…" next to an image field open a page with built-in icons and the
    project's `@` images, font glyphs, files, inline SVG and colour swatches. "Use this icon" writes the
    value; Cancel, Back and Escape write nothing.
  - **Lists:** the Rules tab has the rules, variables and images, those inside a menu too.
    - A rule is told by what it does ("Hide", "Move to More options") and where it is; a variable or
      image by its name. The chosen one has its form beside the list.
    - "Add" puts a new one after the last of its kind (else in `shell.nss`). At most 16 new images are
      drawn per frame; a broken SVG shows a placeholder.
- **Projects and Apply:** More > File has New project, Copy project, Open active project and Export to
  folder or zip; More > Shell has Switch back, Reload Shell, Check shell.log and Install folder. Apply is in the
  top bar.
  - **The first real Apply is yours.** No test or build run ever clicked Apply, Switch back or
    Restart Explorer on this machine; the tests use tempdir installs and a fake elevator.
  - **What Apply changes:** only the Shell install folder, and only after you confirm the page
    and the UAC prompt.
    - Each top-level `.nss` file and folder of the project (plus `shell.nss`, `imports`,
      `themes`, `scripts`) becomes a symlink into the project. Other files, folders ending in
      `.local`, names starting with `.` (`.vscode`, `.github`, ...) and the protected names
      below are never linked.
    - An install link the project lacks stays unless you tick "remove link (target kept)".
    - Real files and folders that a link replaces are first moved to the backup.
    - `shell.exe`, `shell.dll`, `shell.log`, `LICENSE`, `readme.txt`, any `.exe` or `.dll`,
      `.nss-editor` and `.git` are never touched. Only links are ever removed, never their targets.
    - If any step fails, everything done so far is undone and the page says so.
  - **Where things live:** `%LOCALAPPDATA%\nss-editor`.
    - `link-history.json`: the install's links before each Apply or Restore (the newest 50),
      written before anything changes.
    - `backups\<YYYYMMDD-HHMMSS>\`: the real files Apply moved out of the install (UTC time).
      The backup must be on the install's drive. "Open the backup as a project" opens it.
    - `plans\`: each plan the elevated helper ran, with its `.result.json`.
  - **Switch back:** More > Shell > Switch back… lists the history, newest first, with the project
    each set pointed at and the entries that differ from now. "Restore" shows the same table
    and runs the same way as Apply, and records the current links first, so it can be undone
    too. A set whose link target no longer exists is refused, naming the entry and the path.
    Real files that Apply moved to a backup are moved back too.
  - **Reload Shell** opens after a successful Apply or Restore, after saving the active
    project (tick "Don't ask again after saving" to stop that for the session), and from
    More > Shell. "I'll Ctrl+right-click myself" only closes it; "Restart Explorer" runs
    `shell.exe -restart` as administrator (not for a hand-picked install folder that isn't
    the detected one). "Check shell.log" shows what Shell wrote since the prompt opened as
    "Shell: …" rows in the problems list (automatically 3 s after Restart Explorer); they stay
    until the next check.
  - **Install folder:** More > Shell > Install folder… shows the install and how it was found
    (registry, default folder, or set by you), lets you pick one (saved in `settings.json` under
    `%APPDATA%\nss-editor`), and Reset goes back to detection. The elevated helper only accepts
    the install found in the registry (HKLM) or the default folder, so a hand-picked folder
    that isn't that install can't be applied: Apply and Switch back are off for it. Picking
    the detected folder by hand works like detection.
  - **Symlink privilege:** the tests that need real symlinks are ignored by default. With Developer
    Mode on, run them with `cargo test -p nss-editor --test relink --test install_state --test
    ui_apply -- --ignored`. Apply itself runs elevated.
- **Crashes:** unsaved text is copied to `%LOCALAPPDATA%\nss-editor\recovery\` while you work and
  offered when the project is next opened. A crash writes `crash.log` in the folder above it.
- **Toolchain:** linking now uses the bundled `rust-lld`. The bundled GNU `ld` made every eframe
  binary crash at load; see `.cargo/config.toml`.
- **Separators, answered 2026-12-21 (Plan 7, Task 4):** `sep=sep.both` and `sep='both'` draw the
  same taskbar menu on Windows 11, with separators on both sides of Go To. That is what the preview
  draws (`golden_taskbar`). The earlier screenshot without them is not explained. Terminal's
  `sep=sep.top` in the folder background was not re-checked.
- **UI review (2026-12-21):** all 12 findings are fixed:
  [docs/reviews/2026-12-21-ui-review.md](reviews/2026-12-21-ui-review.md).

## Review: Plan 1

- **Result:**
  - Delivers the `nss-syntax` and `nss-model` crates.
  - All 21 fixtures round-trip byte-for-byte with zero parse errors.
  - Form-style edits are minimal text edits that keep comments, indentation, quoting and newlines.
  - `Project::open` follows the import graph, including through symlinks and junctions.
- **Process:**
  - 9 tasks, each reviewed, with at most 2 fix rounds per task.
  - The whole-branch review (Opus) found:
    - 1 Critical: stack overflow on deeply nested input.
    - 2 Important: a cross-file `move_entry` panic, and `args{…}` → `args'z'`.
  - Everything was fixed in one fix wave plus one follow-up commit. Postfix chains were the last
    unbounded case.
- **Robustness:**
  - The parser never panics.
  - Recursion is capped at 128 levels, and tree depth (nesting plus chain links) at 1024.
  - Inputs 100,000 levels deep parse on a 1 MB stack.
  - The stress test runs about 7,800 edit operations over all fixtures, with LF and CRLF line
    endings.
- **Parked (cosmetic):**
  - A second "nesting too deep" error at a closer.
  - Where an appended property goes after a `/* */ //` comment pair.
- **Lessons:** none from the user (no corrections). Process note: the scoped re-review caught a
  case the fix wave missed (postfix chains), because it probed with real 100,000-deep inputs.

## Review: Plan 2

- **Result:**
  - New `nss-editor` crate (eframe/egui 0.38): file tree, tabs, highlighted text editor, per-file
    undo/redo shared with future forms, save, outline (project/file), problems panel, inspector
    placeholder, two-way selection sync, diagnostic hover.
  - External changes: a clean file reloads silently (undoable); a dirty file gets a
    Reload / Keep mine / View diff prompt. Saving over an unresolved external change is refused. The
    editor's own saves never prompt.
  - `nss-model` gained diagnostics (schema of every settings/theme key and item property, typo
    suggestions, legacy and missing-import flags) and outlines. All user configs check with no
    errors or warnings.
  - CRLF files stay CRLF while typing.
- **Process:** 12 tasks, each reviewed; at most 1 fix round per task. Whole-branch review (Opus):
  2 Important (CRLF typing mixed line endings; "Keep mine" could hide the dirty state) fixed in one
  wave. That wave introduced a line-join regression at CRLF line ends, which got one extra narrow
  fix (ruling R16). 317 tests.
- **Plan 3 backlog (from reviews):**
  - Per-file parse cache (a refresh parses each file ~5x); precompute problems rows per refresh.
  - Same-frame End+key in a CRLF file can still leave an orphan CR (rare).
  - New `.nss` files in a brand-new subfolder aren't watched (non-recursive watches).
  - A late `Removed` event after "Keep mine" on a deleted file re-opens the prompt.
  - Closing a dirty tab doesn't prompt (edits stay in the workspace; app close prompts).
  - One shared case-insensitive path key (three copies today). *(Done in Plan 3: `key_of`.)*
- **Lessons:** none from the user (no corrections).

## Review: Plan 3

- **Result:**
  - `nss-eval`: values and operators, interpolation, the pure namespaces, scenarios and the
    scenario namespaces. Evaluation is capped at 100k steps, 50 ms, depth 128 and a 1 M-unit size
    budget. Read-only `System` queries (`RealSystem` in the editor, `FakeSystem` in tests).
    Side effects are stubbed and flagged. Scenarios are saved in `.nss-editor/scenarios.toml`; a
    malformed file is kept as `.bad`.
  - `nss-preview`: the system-items table, the `type`/`mode`/`find`/`in` matchers, the menu
    pipeline with a reason for every hidden entry, theme resolution with sources, an egui-free
    layout, icon mapping and `explain`.
  - Editor:
    - A live preview above the editor, with a scenario bar, hover submenus and click-to-select.
    - The preview keeps the last good version while a file has parse errors.
    - Fonts are indexed on a background thread, and SVG/ico/exe icons are cached.
    - The outline greys hidden entries, and the inspector explains why an entry is shown or hidden.
  - Safety:
    - Previewing never writes files, runs commands or touches the clipboard.
    - Network and device paths (`\\…`) are never queried, and SVGs can't load external files.
    - One rebuild has a 250 ms budget, after which entries show as undetermined (dashed), never
      hidden.
- **Process:**
  - 12 tasks, each reviewed; every task needed at most 1 fix round.
  - The whole-branch review (Opus) found 4 Important issues, fixed in one wave and re-reviewed
    clean:
    - UNC paths reached the system;
    - no per-refresh budget;
    - a drive-root scenario faked the whole drive;
    - `find` on items was ignored.
  - 511 tests, clippy clean.
- **The config used for testing:** `imports/theme.nss` (imported after the catppuccin theme) sets
  `background.color = default` and an opacity of `default` on Windows 11. So the catppuccin
  background never applies; only its item colors do.
- **Plan 4 backlog (from reviews):**
  1. Tests depend on wall-clock speed: the 250 ms build budget is unconditional. Add
     `build_menu_with_budget` and let tests pass no budget (ruling R16).
  2. A quoted multi-word `find` (`'"task manager"'`) never matches.
  3. Preview UX:
     - a rebuild snaps the open submenu back to the selection's chain;
     - the path and count fields rebuild on every keystroke;
     - rows from a stale file select ranges in the current text;
     - a `.bad` backup is overwritten by the next one;
     - scenario names are case-sensitive;
     - the font-family repaint loop is uncapped.
  4. Image declarations, global variables and `resolve_theme` run outside the build budget.
  5. Layout constants (`SUBMENU_OVERLAP`, `MIN_PANEL_WIDTH`, `TEXT_GAP`, `CHEVRON_W`) should move
     into `Metrics`. Margin gaps are dead hover zones, an empty panel has height 0, and RTL rows
     draw left to right.
  6. Guessed semantics to check against real Shell:
     - positioning for entries without `pos` (they currently land after Properties), and the order
       under `pos=top`/`pos=1`;
     - `indexof` offsets;
     - `color.rgba` alpha, `random`, `str.join`;
     - `sel.type` numbers;
     - `effect.mica`/`tabbed`;
     - `package` substring match.
  7. Paths are not normalised in the fake scope (`..`, trailing dots), and mapped network drive
     letters still reach the system.
  8. Tests: REG_DWORD reads, `hit_row`, `place()` flip/clamp, `modified_by` selection, and
     `.fon`/registry fonts.
  9. Duplicate "font list is still loading" note after a failed rebuild. `MenuTree` `PartialEq`
     ignores `global_decls`, and `eval_global_vars` gets an empty `loc` map.
- **Lessons:** none from the user (no corrections). Process note: a subagent drove the real mouse
  during a manual UI run. Manual runs are now launch-and-screenshot only (ruling R11).

## Review: Plan 4

- **Result:**
  - `nss-model`: a form catalog (fields per entry kind, modify subset), field states (unset / flag /
    value / expression / block) read and written without coercion, `set_decl_value`, import toggles,
    entry templates and insertion points, `map_range` and `diff_edit`.
  - `nss-preview`: `field_value` (one field evaluated in its entry's context, reusing recorded
    values) and `plan_drop`/`describe` (source move, `menu=`/`pos=` edit, edit or new `modify` rule,
    or a refusal with a reason).
  - Editor: one edit path planned on the live text (`edit_file`, `edit_two_files`), inspector forms,
    add/delete, drag and drop in outline and preview, import checkboxes.
  - Plan 3 backlog items 1, 2, 3 and 9 are done, plus `hit_row`/`place` tests.
- **Safety:**
  - Selecting or inspecting never edits (checked over every entry and import of the test config).
  - Strings a rewrite would change (`%VAR%` in `'…'`, unterminated strings, `/* */` inside
    strings) open as expressions.
  - Every action that turns outline/preview positions into edits checks they are current, else
    "The file changed; try again".
  - The selection follows edits, undo/redo, typing and reloads from disk.
  - A move between two files never half-applies. CRLF and the BOM survive every action.
- **Process:**
  - 12 tasks, each reviewed; 9 needed one fix round.
  - The whole-branch review (Opus) found 3 Important issues (selection not following undo/redo,
    left-clicks skipping the currency check, Del after a row click editing text), fixed in one
    wave. Its re-review found one more (reloads from disk), fixed with a test before merge.
  - 636 tests, clippy and fmt clean.
- **Decision to check:** Del. Clicking an outline/preview/problems row no longer focuses the text
  editor (ruling C21), so Del deletes the selected entry; click into the text to type there.
- **Plan 5 backlog (from reviews):**
  1. Still open from Plan 3: items 4–7 (build budget coverage, layout `Metrics`, guessed Shell
     semantics, path normalisation) and the REG_DWORD / `modified_by` / font tests from item 8.
  2. Unify the lookups written several times: container + index of an entry (editor
     `placement_point`, outline `drop_target`, `templates`, preview `drop`), "entry starting at",
     and the second `entry_label` in nss-preview.
  3. Guessed semantics to check against real Shell: `menu=` paths for nested parents (joined with
     `/`; titles containing `/` aren't escaped) and integer `pos=` counting (separators counted);
     dragging a system item to the root while an older rule sets its `menu` (no "root" value known).
  4. `$vars` from a menu body spliced in from another file aren't seen by `field_value`.
  5. Per-frame costs: `import_lines` per reachable file in project mode; `refreshed_entry` compares
     whole texts.
  6. Test gaps: number field commits once, "…" pending state, unset → value defaults, Add inside via
     the menu, cross-file undo and preview staleness in the UI, empty-submenu drop, nonzero hover
     delay.
  7. Small: `WINDOW`/`VERB` lists duplicated from `schema.rs`; `choice()` has 8 parameters;
     `preview_state.rs` is ~700 lines (move the field/icon caches out); a stale-file preview row
     pickup gives no note; non-generation preview rebuilds refuse an in-flight drag.
- **Lessons:** no corrections from the user. Process note: the brief extractor dropped a `\uE115`
  escape from the plan text; check briefs for lost backslash sequences.

## Review: Plan 5

- **Result:**
  - `nss-model`: a key catalog for every `theme` and `settings` key (label, group, widget), one
    `canonical_key` used by every crate, key sites, adding/changing/removing keys in place
    (existing block first, then the dotted form), colour/sides/colour-list/stops/`default` states,
    picker-to-text builders (`image_raw`), and one shared lookup module (`locate`).
  - `nss-preview`: each key's sources in evaluation order with its evaluated winning value,
    the target file for new keys, and background gradients.
  - Editor: theme and settings forms with sources and overrides, the gradient-stop editor, the
    image picker (icons, glyphs, files, SVG, swatches), and the variable and image lists.
- **Safety:**
  - Opening a form, the gradient editor, the picker or a list never edits; tested over the user
    fixture, plus values that a widget would round or clamp (12.345, opacity 50.5, size 300).
  - Edits change the line that wins; a key is never written twice; a moved key or variable is
    found again by name in the live text.
  - A broken font, SVG or gradient shows a placeholder or nothing, never a crash; at most 16 new
    images are drawn per frame.
- **Process:**
  - 10 tasks, each reviewed; 6 needed one fix round.
  - The whole-branch review (Opus) found 2 Critical issues (the gradient opacity slider rewrote
    50.5 as 51 on display; the test meant to catch it never drew the editor) and 2 Important ones
    (the form lost ƒx mode while typing above the selected key; a per-frame file walk). Fixed in
    one wave, re-reviewed clean.
  - 720 tests, clippy and fmt clean.
- **Decisions to check:** new theme keys go to `imports/theme.nss` (changeable in the form);
  Shell's own glyph font isn't extracted; theme fields have a `default` mode; separate
  `stop =` lines keep only the last; a `.svg` file is written as `image.svgf('…')`.
- **Plan 6 backlog (from reviews):**
  1. Duplicate logic: key paths and partial-import prefixes in the editor (`keys.rs`) next to
     nss-model's; the picker's declaration list (sorted by path, first wins) vs the outline
     (evaluation order, last wins); `#rrggbb[aa]` formatting in 4 places; gradient stop maths in
     the editor and the preview; `file:line` link formats.
  2. Gradients: no cap on the number of stops before meshing; a far-off radial centre isn't fully
     covered; `background.opacity` isn't applied to the gradient; an off-centre grab jumps the
     handle; overlapping handles.
  3. Per-frame costs: the key-value map clone and per-row work in the key form; a per-row
     full-text currency check in the lists; the glyph grid has no budget.
  4. Small: low-alpha colour precision in the colour button; `default_literal` ignores the
     file's choice style; the resolver's `tip` filter compares a raw key piece;
     `preview_state.rs` is 504 lines; `form.rs` and `image_picker.rs` are large; `same_file`
     module cycle; `Container::entries` is public.
  5. Semantics to check against Shell: whether a half-typed `size =` overrides; bare
     `settings = x`; `default` on `image.color1–3`.
  6. Test gaps: the outline group-header click; the variable Add path and its `shell.nss`
     fallback; one-undo for list typing; a never-edits check over all files in the lists test;
     the theme form's "New keys go to" pointer path (tested through accessibility only).
- **Lessons:** no corrections from the user. Process note: an editing tool turned a written
  backslash-u escape into the actual glyph character in `docs/todo.md`; check escapes in docs
  after editing.

## Review: Plan 6

- **Result:**
  - Install detection (manual setting, registry, default folder) and the state of each install
    entry, never following links.
  - Projects: New, Copy, Open active, Export to folder and to zip; copies never contain links.
    The title shows "(active)" and "•".
  - Apply: a validated relink plan, link history recorded first, real files moved to a backup by
    rename, and an all-or-nothing executor with rollback, run by the editor's own exe as an
    elevated `--relink` helper.
  - Switch back through the same pipeline, the Reload Shell prompt, `shell.log` lines in the
    problems list, and the Install folder setting.
- **Safety:**
  - Only links are removed (`remove_file`/`remove_dir` after a link check); a link's target is
    never written, deleted or followed; nothing in the backup is ever deleted.
  - The helper trusts nothing: it reads a size-capped plan, refuses unknown fields, runs the full
    validation, finds the install itself from `HKLM` and the default folder only, ties backups to
    the data folder, and refuses links anywhere on its paths.
  - Names Windows would alias (`shell.dll.`, `GIT~1`, `NUL`) are refused; only `.nss` files and
    folders (not `.local`, not dot-names) are ever linked.
  - No test or manual run touched a real install, the registry or elevation. The UAC launch and
    `shell.exe -restart` were checked by reading only.
- **Process:**
  - 5 tasks, each reviewed; every task needed one fix round, and Task 3 needed two.
  - The whole-branch review (Opus) walked a real Apply and a Restore on an install that uses links and found no
    wrong refusal and no way to lose a real file. It found 2 Important issues (the helper's
    registry lookup could be steered through `HKCU`; the backup folder wasn't tied to the data
    folder) and a log-reader panic. Fixed in one wave, re-reviewed clean.
  - 801 tests, clippy and fmt clean.
- **Before the first Apply:**
  - The machine used has no symlink privilege, so tests with real file symlinks skipped themselves
    (junction tests ran). Run `cargo test --workspace` once with Developer Mode on.
  - "Restart Explorer" runs `shell.exe -restart` as administrator, as planned; the restarted
    Explorer may run elevated. Ctrl+right-click is the default.
- **Decisions to check:** a backup folder must be on the install's drive; Restore brings back
  links only (backed-up real files: "Open the backup as a project"); Restore also removes links
  the recorded set doesn't name; a hand-picked install that isn't the registry/default one can't
  be applied.
- **Backlog from Plan 6 reviews:**
  1. Helper and Apply: no timeout on the helper wait (closing is blocked meanwhile); duplicate
     history entry on retry; plan and result files never cleaned up; the backup folder is left
     after a rollback; a junction is rolled back as a directory symlink; check-then-unlink race
     (admin-only); folders named `*.manifest`/`*.config` are allowed; the normal instance still
     reads `HKCR` (fails safe: the helper refuses).
  2. Projects: copy and export block the window; a failed copy or zip leaves partial output; zip
     drops empty folders; the copy note is lost when the unsaved prompt delays the open; a copy
     destination through a link into another project is allowed.
  3. Small: `FakeReg` exported from the library; a malformed `settings.json` is overwritten;
     history temp file has a fixed name; `managed_names` uses `metadata` where others use
     `entry_state` (fails safe); a bad top-level project name refuses the whole plan.
  4. Tests: no test for `build_plan` keeping an unlinkable entry; `set_install_dir` untested
     through the folder picker; one test waits 3 s.
- **Lessons:** no corrections from the user. Process note: name-based safety checks on Windows
  must account for path aliasing (trailing dots/spaces, 8.3 names, device names) and for
  user-writable registry merges (`HKCR`).

## Review: Plan 7

Preview fidelity, 6 tasks, reviewed per task plus a final whole-branch review (2026-12-09).
- **What changed:** see "Preview fidelity (Plan 7)" under Current. The preview was checked
  against three real Windows 11 menus; they are tests now
  (`crates/nss-preview/tests/golden_user.rs`): taskbar, taskbar › Go To › Folder, and a folder
  background (third-party rows such as VS Code or Everything are not asserted).
- **Decisions to check:**
  - The background screenshot was read as an Explorer folder background (it has Group by and
    Properties), not the desktop.
  - New top-level entries go after the first group of Windows items (after Refresh) when a
    menu has Windows items, otherwise at the end. Derived from a screenshot; Shell's exact
    rule is undocumented.
  - `this.count` at the top level counts Windows items only; inside your own menu it counts the
    entries already added (fits both screenshots). Inside a nested menu, `modify` rules still
    see 0 (commented in `pipeline.rs`).
  - Windows 11 item rows after Paste (folder background, desktop) are partly guessed.
  - Effect 5 (tabbed / Mica Alt) is drawn like mica. The backdrop defaults to Dark and no longer
    follows the scenario's Light/Dark. The wallpaper is read when you pick Wallpaper (and at
    start): pick it again after changing your Windows wallpaper.
  - On Windows 10 the results change too: new entries sit after the first Windows group, and
    "Copy as path" / "Open PowerShell window here" need Shift (the Terminal menu shows the
    PowerShell row only with Shift, as on a real system).
- **Separators from `sep.both`:** answered, the preview was right (see Current).
- **Follow-ups (from reviews):**
  1. Fonts: the variable-font check reads at most 64 KiB and doesn't look for a weight axis;
     font parsing is covered only by an ignored test; a theme naming `Nilesoft.Shell` as its
     glyph font draws chevrons as boxes; the Shell font switch takes one frame; an old Shell
     font stays loaded after an install switch.
  2. Icons: `which` keeps only hits, so each rebuild rescans PATH for unknown commands (once per
     build, not per frame); the inspector shows the raw `inherit` text.
  3. Positions: the rules pass and the add pass can see different top-level counts when a
     `remove` follows a `menu(where=this.count…)`; the folder-background test filters
     "Open with VS Code" wherever it appears; whether `remove.duplicate` keeps the Windows item
     or your copy is unverified.
  4. Backdrop: the visible blur radius varies 18–24 px with the size bucket; UI tests check the
     backdrop colour under a row but not the z-order; `desktop_wallpaper` sits on the
     evaluator's `System` trait (move it editor-side).
  5. Carried over: the Plan 6 backlog (now "Backlog from Plan 6 reviews" under Review:
     Plan 6); choosing a backdrop rewrites a malformed `settings.json`, like the install
     folder does.
- **Lessons:** the preview had never been compared with the real menu; see `docs/lessons.md`.

## Review: Plan 8

Editor polish, 4 tasks, reviewed per task plus a final whole-branch review (2026-12-09).
- **What changed:** see "Editor (Plan 8)" under Current: gutter with line numbers, current line,
  bracket match and problem markers; View → Preview position; Edit → Format document
  (Shift+Alt+F) / Format all project files; settings for format on save (off) and indent.
- **Decisions to check:**
  - Formatting collapses hand-aligned columns inside property lists to one space (rule 4 as
    approved). `imports/develop.nss` of the test config aligns some columns: Format document would change
    those lines. Format is only run when you ask (format on save is off). Kept
    as is (decided 2026-12-21).
  - Detect picks tabs for the test config. A file with no indented lines falls back to 4 spaces.
  - The preview panel's size is remembered per position while the app runs, but resets on
    restart (the app doesn't keep egui's window state); the position itself is saved.
  - Format all also saves open files that had no unsaved changes, so the project ends
    formatted on disk; files with unsaved changes are formatted and left unsaved.
  - A caret inside text an edit replaces now keeps its place in the new text (it used to jump
    to the first edit in the file); this applies to every edit, not only formatting.
- **Not checked by hand:** the gutter's look (the app opens no file at launch and manual runs
  are launch + screenshot only), and whether Shift+Alt+F reaches the editor on real Windows
  (Alt may focus the menu bar; Edit → Format document always works).
  Checked 2026-12-21: the shortcut works, but it also typed `F`. The key's text is now removed with
  the key; the UI test sends both, as a real window does.
- **Follow-ups (from reviews):**
  1. Gutter: unfocused files lay out the caret row every frame; marker texts are rebuilt every
     frame; bracket matching re-parses once per edit on the UI thread; no tests for line numbers
     in CRLF files, numbering mid-scroll, or the bracket boxes.
  2. Layout: the narrow-window test barely asserts; default panel sizes are inline numbers; the
     editor can be a few pixels under its 240 px minimum.
  3. Formatter: a 5-spaces-per-level file detects a unit of 2 (stable, but odd).
  4. Format commands: the "Formatted …" note stays until the next format; the Reload prompt after
     Format all and the could-not-apply path are untested; Ctrl+S with format on save has no
     disk re-check (Format all has one); "Already formatted" when no document is open (the menu
     item is disabled then).
  5. Tests: `ui_add_delete::stale_row_left_click_changes_nothing` depends on timing (failed once
     under full-suite load); `settle()` copies remain in three test files.
- **Lessons:** no corrections from the user.

## Review: fixes of 2026-12-22

[Plan](plans/2026-12-22-review-fixes.md), with what Shell's own source says about rules and places.

**What changed**
- Saving, undo and file watching: moves between files are undone and saved together, changes on disk
  are not missed, and a crash keeps unsaved text.
- Forms and edits: a value that would break the file is not written; comments and odd characters
  no longer derail an edit.
- Preview: finding, moving and placing follow Shell's source (reference, section 5a).
- Apply: the elevated helper runs only what the dialog showed; Switch back restores real files.
- Interface: usable at 760x560, by keyboard, and with names and states for assistive technology.

**Known gaps**
- Never tried in the real Shell, the running app or a screen reader; the first real Apply is still
  to come. Run the ignored symlink tests before it.
- For new top-level entries without `pos`, the preview follows the Windows 11 screenshots (after the
  first separator); Shell's source takes the separator nearest the middle.
- A preview drop is only checked in the current scenario.
- Entries can't be dropped into "More options" when a rule there uses `pos=1`: it would shift others.
- Saving does not keep a file's own permissions (ACLs), alternate streams or hard links.
- Signing out of Windows with unsaved changes shows no prompt; the recovery copy covers it.
- Imports that are outside the project or are not `.nss` files are reported but not loaded.
- `app.ver` is always 1.9.18.
- At 200 % zoom in a 1280x800 window the outline has no room until the inspector is made smaller.

**Left alone:** splitting `App` (its own refactor), scaling limits far above real configs, a hostile
process of the same user during Apply, replacing `ttf-parser` (unmaintained, no known hole).

## Review: editor gaps of 2026-12-22

[Design](superpowers/specs/2026-12-22-editor-gaps-design.md), [plan](plans/2026-12-22-editor-gaps.md).

**What changed**
- New: find in the file and the project, completion (after two letters, `.`, `$`, `@` or Ctrl+Space),
  duplicate, copy, cut, paste and move for entries, a start screen, kept panel sizes.
- Redesigned: the inspector's rows, outline names, one place for files and imports.
- `app.rs` and `pipeline.rs` are split into modules.
- Two older bugs that lost text: Enter on "Edit in text" replaced the text it selected, and Del after
  a click on a Windows item deleted the entry selected before it.

**Checked:** 1207 tests pass (12 ignored: they need symlinks), clippy and fmt are clean, screenshots
at 1280x800 and 760x560. The release build was used on a copy of the config through Windows UI
Automation (what screen readers use): start screen, recents, duplicate, move, undo to the exact
bytes, save, project search and completion. That found menus staying open after Enter; fixed.

**Known gaps**
- Not tried in the running app: an input method (IME), a screen reader itself, and Apply beyond its
  dialog. (The real mouse and clipboard were tried on 2026-12-23 and work.)
- After undoing a move, the moved entry is no longer selected.
- A screen reader's "expand" command on an outline arrow only focuses it (Enter and a click do open it).
- References inside pasted text are not renamed when its variable or image gets a new name.
- With the preview hidden, outline names fall back to the written text after an edit.
- Choosing another file under "New keys go to" hides a key whose text is half typed; choosing the first file again
  brings it back.
- Add property doesn't find `image.align` by its other name `image.display`.

## Review: packaging of 2026-12-23

[Design and plan](plans/2026-12-23-packaging.md), [how to build a release](release.md).

**What changed**
- `packaging/windows/package.ps1` builds an installer (MSI) and a portable zip, after ReasonCraft's.
- The app has an icon and version details, prints `--version`, and opens a `.nss` file with its project.
- DLLs load from System32 only, also for the administrator's part of Apply.
- Licence: MIT OR Apache-2.0. The packages hold the licence texts of everything in the exe.
- Package builds take the builder's user folder out of the exe; it was in there about 1800 times.

**Checked:** 1220 tests pass (12 ignored: they need symlinks), clippy and fmt are clean. The MSI passes Windows
Installer's validation and the policy checks; the exe from the zip runs and opens a file.

**Known gaps**
- The MSI was never installed: install, update, uninstall and "Open with" still need a try in a VM.
- The packages are unsigned, so SmartScreen warns about a downloaded copy.
- No release workflow and no web links in the installer.

## Review: columns of 2026-12-27

[Plan](plans/2026-12-27-columns.md), [design](superpowers/specs/2026-12-27-columns-design.md).

**What was built**
- A new window: seven tabs in place of the panels, the menu in columns with a form beside it, light and dark.
- Windows' own entries can be hidden, renamed and moved from their form; the rule is written in the user's files and only
  offered when a trial build shows exactly that change.
- "Shows on" and "Only when" say in words where and when an entry shows, what the submenus around it leave out included.
- Rules, Theme, Settings, Files, Text, Find, Add property, the icon, the situation, Start and Apply in the same columns.
- Everything also in a window of 640x400 points, which is what 200 % zoom leaves of a small screen.
- By keyboard alone, tested in `ui_keyboard.rs`: the focus always shows, and what takes it has a name. Esc leaves the text
  editor, where Tab indents. A splitter moves with the arrow keys.

**Speed:** the user fixture (its `images.nss` has 110 KB), release build, 1280x800, the version before this one against
this one. In ms, the median of nine runs in turn, with the least and the most of them. A selection, typing and an edit are
the time for the four frames after it. The old window has everything in one, so Menu and Preview are compared with it as it
opens, Text with its text shown. `tests/speed.rs` measures it. The scroll goes up and down so that every frame of it moves,
in Menu and Preview in a window 480 high, for there to be enough to scroll; the outline is what scrolled in place of Menu.

| | Menu: before | now | Preview: before | now | Text: before | now |
|---|---|---|---|---|---|---|
| A frame with nothing new | 0.51 (0.27-0.54) | 0.22 (0.12-0.22) | 0.50 (0.30-0.52) | 0.18 (0.10-0.20) | 0.90 (0.86-0.95) | 0.63 (0.61-0.65) |
| A frame of a scroll | 0.50 (0.47-0.54) | 0.19 (0.18-0.20) | 0.52 (0.50-0.61) | 0.19 (0.18-0.20) | 0.93 (0.91-0.94) | 0.66 (0.65-0.71) |
| A selection | 4.58 (4.43-5.16) | 4.85 (2.95-5.03) | 4.09 (3.94-4.87) | 3.53 (3.41-3.73) | 4.51 (4.38-4.94) | 4.47 (4.23-4.90) |
| Typing | 4.03 (3.78-4.53) | 4.24 (3.84-4.52) | 3.87 (2.30-4.24) | 3.06 (2.94-3.32) | 6.22 (6.13-6.61) | 3.62 (3.50-3.68) |
| An edit, with the new menu | 29.87 (29.45-30.55) | 31.18 (30.66-32.58) | 29.69 (29.02-34.38) | 30.49 (29.80-30.94) | 31.79 (31.13-36.18) | 29.80 (29.22-34.06) |

- On Menu a selection, typing and an edit take 4 to 6 % longer than before; a frame and a scroll take less than half.
- The first measurement had a selection 19 % slower on Menu: "Shows on" was worked out in every frame.
- Selecting one of Windows' entries takes 1.2 ms. Once it stays selected, trying what a rule would do takes about 22 ms, once
  per build.
- Hidden entries with a plain `menu=` no longer cost a copy of all variables each: 400 of them with 120 KB of variables
  took 58 ms to build, now 7 ms.

**The last review:** Undo, Redo and Save act on the file of the last change, whatever tab or row is open, until you open
another file or select or type in one; the status bar names the file when it isn't in sight, More the one it saves.
`ui_undo.rs` takes back every kind of edit with one Ctrl+Z.

**Tests under load:** the preview tests that failed now and then had the theme's time limit of half a second run out,
so the menu had other sizes. Without a limit for the build there is none for its theme now: 160 runs, 16 at once, passed.

**The review before 0.1.0:** the whole project against a list of concerns (correctness, files, security, speed, structure,
docs, ease of use), three times over with other reviewers each time, then one last look. Important findings: about twenty
in the first round (one of them critical: closing the minimised window asked nothing), eight in the second, four in the
third, none in the last look. All of them are fixed. What is known and left is in the [status](status.md).

- New on the way: Start from Shell's current menu, "Only on ..." for a rule on Windows' entries, windows down to 480x320,
  SVG icons drawn in a process of their own, own file dialogs, folders that are renamed while the project is open.
- Slow work runs beside the window; a change in the largest fixture takes about 8 ms, ten times that size stays under 60.
- Still to do by hand: the three file dialogs, the test kit and the installer in a virtual machine.

**Checked:** 1743 tests pass (35 ignored: links, pictures and measurements), clippy and fmt are clean. Every tab, page and dialog was looked at in pictures drawn off-screen: at
1280x800 light and dark, and at 900x700, 640x400 at 200 % and 1920x1080 in one look or the other.

**Not checked**
- The kit in the VM: its new cases `type-desktop` and `mode-multiple`, and how the kit selects two files or clicks the
  desktop, have never run.
- A real Apply, Switch back or restart of Explorer.
- A real screen reader. The names and roles are tested, but the color picker of egui has three fields without a name
  that only the mouse can use; the numbers beside them do the same.
- Windows' own dialogs for choosing a folder or a file.
- The window on a real screen, with its GPU: the numbers above are without drawing.

**Known gaps**
- Hiding a Windows entry is refused when that would shift another one, and says which. "Hide it anyway" could be added.
- Adding to a list written as `scenario = [...]` writes the whole file of situations anew.
- A rule that finds nothing because an earlier one took its entry doesn't name that entry.
