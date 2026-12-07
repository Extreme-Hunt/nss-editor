# NSS Editor: status

Spec: [docs/superpowers/specs/2026-12-07-nss-editor-design.md](superpowers/specs/2026-12-07-nss-editor-design.md)
Language reference: [docs/reference/nss-language.md](reference/nss-language.md)

## Roadmap

The work is split into six plans. Each plan ends with software that works and is tested. A plan's
document is written when the previous plan is done, so it can build on the real APIs.

- [ ] **Plan 1: Lossless parser and model** ([plan](plans/2026-12-07-plan-1-syntax-and-model.md))
  - Covers the `nss-syntax` and `nss-model` crates, minimal text edits, and project and import-graph
    loading.
  - **Delivers:** all 21 fixtures round-trip byte-for-byte with zero errors, and form-style edits
    stay local.
- [ ] **Plan 2: App shell, text editor, diagnostics**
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
- [ ] **Plan 3: Evaluator and preview**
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

Plan 1 is in progress, using subagent-driven execution, and **paused on 2026-12-07**.
- **Done:** Tasks 1–5 are reviewed and complete. They give the lexer, the parser, and all 21
  fixtures round-tripping with zero errors.
- **Task 6:** the typed AST views. They are implemented, including fix round 2 (`02713db`), but the
  re-review of round 2 is still pending.
- **Remaining:** Tasks 7–9 (property edits, entry edits, project loading), then the final
  whole-branch review.
- **Known must-look:** a stack overflow on input nested about 10,000 levels deep. It is flagged for
  the final review.
- **Ledger:** `.superpowers/sdd/2026-12-07-plan-1-syntax-and-model/progress.md` (git-ignored).
