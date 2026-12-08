# NSS Editor: status

Spec: [docs/superpowers/specs/2026-12-07-nss-editor-design.md](superpowers/specs/2026-12-07-nss-editor-design.md)
Language reference: [docs/reference/nss-language.md](reference/nss-language.md)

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
- [ ] **Plan 4: Inspector forms**
  - Per-entry forms, with an unset / literal / expression mode on every field.
  - Evaluated values shown next to each field.
  - Add, delete and drag-to-move entries in the outline and the preview, following the `pos=`/`menu=`
    rule.
  - Import on/off toggles.
  - **Delivers:** click-to-edit, the main way of working.
- [ ] **Plan 5: Theme, settings and image editors**
  - Full theme and settings forms showing each value's source location.
  - Gradient stops.
  - The image picker: built-ins, Shell glyph font, Segoe glyphs, files, inline SVG, color swatch.
  - Variable and image-declaration lists.
- [ ] **Plan 6: Projects and symlink Apply**
  - New project, copy a project, and open the active project.
  - Detect the install folder and the registry `config` override.
  - Export to a folder or zip.
  - The Apply dialog, the elevated `--relink` helper, link history and switch back.
  - Backups of real files.
  - Reload Shell (Ctrl+right-click or `shell.exe -restart`).
  - Surfacing `shell.log` errors.

## Current

Plans 1 and 2 are **done** (2026-12-08).
- **Plan 3:** the plan is written and **awaiting review** before implementation starts.
- **Run it:** `cargo run --release -p nss-editor -- <project folder>`.
- **Using the preview:** the right panel shows the menu for the scenario picked in the scenario bar
  (File, Folder, Desktop, Taskbar, or your own via "Save scenario as…", stored in
  `.nss-editor/scenarios.toml`). Hover a submenu to open it; click a row to jump to its source.
  The outline greys entries the scenario hides (tooltip: the reason) and marks undetermined ones
  with `?`. The inspector's "In the preview" section says why the selected entry is shown or hidden.
  Toggle the panel under the View menu ("Preview").
- **Toolchain:** linking now uses the bundled `rust-lld`. The bundled GNU `ld` made every eframe
  binary crash at load; see `.cargo/config.toml`.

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
  - One shared case-insensitive path key (three copies today).
- **Lessons:** none from the user (no corrections).
