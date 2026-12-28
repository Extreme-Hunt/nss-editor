# Plan 8: Code editor polish, preview layout and formatting (implementation plan)

> This is a record of the work as it was done. What holds now is in the [status](../status.md).

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The code editor looks and behaves like a professional editor (line numbers always shown,
current line, problem markers, bracket matching); the preview can sit above, below, left or right
of the editor; and `.nss` files can be formatted on demand (and optionally on save) without ever
changing what the file means or losing comments.

**Why:** the user asked (2026-12-09) for always-visible line numbers and a professional look, a
side-by-side preview, and whether `.nss` has a formatting standard worth enforcing.

**Facts checked:**
- The editor is an `egui::TextEdit::multiline(...).code_editor()` with a `Highlighter` layouter
  (`crates/nss-editor/src/ui/editor.rs`); there is no gutter.
- The preview is `egui::Panel::top("preview_panel")` inside the `CentralPanel`
  (`crates/nss-editor/src/app.rs:1042-1048`).
- No formatter exists. Nilesoft publishes no style guide or formatter; its examples use one entry
  per line, nested blocks indented by depth, `{` on the opening line and `}` on its own line.
- The user's files indent with tabs (themes and imports), with a few stray space-indented lines
  (`imports/terminal.nss` "Git Bash" line). `imports/images.nss` has multi-line SVG strings whose
  lines start with spaces: string contents must never be touched.
- `nss-model/src/edit_entries.rs` already detects a file's indent unit ("\t" if any line starts with
  a tab, else the smallest space run).

**Architecture:**
- `nss-model/src/format.rs` (new): a whitespace-only formatter over the lossless CST.
- `nss-editor/src/ui/editor.rs` + new `ui/gutter.rs`: gutter and editor visuals.
- `nss-editor/src/app.rs`, `ui/menu_bar.rs`, `config.rs`: preview position and format settings.

**Spec:** `docs/superpowers/specs/2026-12-07-nss-editor-design.md`.

## Global Constraints

- **The formatter changes whitespace only.** The non-trivia token sequence (kinds and text) before
  and after formatting is identical; comments are kept with their text unchanged; string,
  raw-string and SVG contents are never touched (including their line breaks and leading spaces).
  A file with parse errors is not formatted ("Fix N errors before formatting").
- **Formatting is one undo step** and goes through the normal edit path (dirty marker, preview
  update). Looking never edits; format-on-save is **off by default**.
- **No per-frame re-layout of the whole file** beyond what the editor already does; the gutter
  reuses the editor's galley.
- Plans 3–7 constraints still hold. Toolchain: never set `RUSTFLAGS`; cargo from the worktree root.

## Review Focus

1. **Idempotence:** formatting a formatted file changes nothing. Test over every fixture (Task 3).
2. **Comments in odd places** (end of line after `{`, between properties, before `}`, block comments
   spanning lines, a comment as the last line without a newline): kept, attached to the same token.
3. **CRLF files and files without a final newline:** line endings and the final newline (or its
   absence) are kept as the file has them.
4. **Very long files** (the 100-declaration fixture, `images.nss`): line numbers and the current
   line stay smooth (no O(n) work per frame beyond the existing galley).
5. **Preview on the side with a narrow window:** both panes keep a minimum width; the preview
   position survives restart.

---

### Task 1: Gutter and editor look

**Files:** Create `crates/nss-editor/src/ui/gutter.rs`. Modify `ui/editor.rs`, `highlight.rs`
(theme colours). Test: `crates/nss-editor/tests/ui_editor.rs` (existing or new).

- **Produces:**
  - A gutter left of the text, always shown: right-aligned line numbers in the editor font, dim,
    the current line's number bright; width from the digit count of the last line (min 3 digits);
    numbers follow the text's scroll (painted from the `TextEdit` output galley rows, logical
    lines only, wrapped rows get no number).
  - Current line band behind the cursor line; matching bracket highlight for `( ) [ ] { }` at the
    cursor (from the CST, not text scanning).
  - Problem markers: a red/yellow dot in the gutter on lines with errors/warnings; hovering shows
    the message; clicking selects the diagnostic's range.
  - Visual polish: 4 px text padding, no outer frame inside the editor area, a 1 px gutter divider,
    and scroll past the last line by half a page.
- [ ] **Tests:** kittest: a 3-line file shows gutter labels "1", "2", "3"; moving the cursor to line
  2 marks number 2 current (accessibility label or exposed state); a file with an error shows a
  marker on the error's line; `matching_bracket` unit test on the CST.
- [ ] RED, implement, GREEN; manual run: launch + screenshot. Commit `feat(editor): line numbers, current line, bracket match and problem markers`.

### Task 2: Preview position

**Files:** Modify `crates/nss-editor/src/{app.rs, config.rs, ui/menu_bar.rs}`. Test:
`crates/nss-editor/tests/ui_layout.rs` (new).

- **Produces:** `enum PreviewPos { Top, Bottom, Left, Right }` (default `Top`, today's layout) in
  `Settings`, chosen under View → "Preview position" (radio items) and saved in `settings.json`.
  Top/Bottom use `Panel::top/bottom`, Left/Right `Panel::left/right`, all resizable inside the
  central area, each with a minimum size (preview 240 px wide or 120 px high; the editor keeps at
  least 240 px). The panel size is remembered per orientation.
- [ ] **Tests:** `preview_pos_roundtrips`; kittest: with `Right`, the preview's rect is right of the
  editor's rect; with `Bottom`, below; switching does not lose the open tab or selection.
- [ ] RED, implement, GREEN. Commit `feat(editor): preview above, below, left or right of the editor`.

### Task 3: Whitespace-only formatter

**Files:** Create `crates/nss-model/src/format.rs`. Test: `crates/nss-model/tests/format.rs`.

- **Produces:** `pub fn format(src: &str, opts: &FormatOptions) -> Result<Vec<TextEdit>, FormatError>`
  returning minimal edits (so undo, caret and dirty tracking work as for any edit), with
  `FormatOptions { indent: Indent /* Detect | Tabs | Spaces(n) */ }`. Rules (the house style; each
  only touches whitespace tokens):
  1. Indent every line that starts a token by block depth (`{…}` nesting, and `[…]`/`(…)` that
     span lines get one extra level for their continuation lines) with the file's detected indent
     unit (Detect), or the chosen one.
  2. A line that starts inside a multi-line string or comment keeps its text exactly.
  3. Remove trailing whitespace (outside strings); collapse 3+ consecutive line breaks to 2 (at
     most one blank line); no blank line right after `{` or right before `}`.
  4. Between properties of an `item(...)`/`menu(...)`: one space where there was any horizontal
     whitespace; none after `(` or before `)`. `=` spacing is kept as written.
  5. `}` that is on a line with other tokens is not moved (no line breaks are inserted or joined
     except by rule 3); the formatter never reflows long lines.
  6. Line endings and the presence of a final newline are kept as the file has them.
- [ ] **Tests:** `only_whitespace_changes` (token streams equal) and `idempotent` over all 21
  fixtures; `strings_untouched` on `imports/images.nss`; `stray_space_line_reindented` on the
  "Git Bash" line of `imports/terminal.nss` (becomes one tab); comment cases from Review Focus 2;
  `crlf_kept`; `refuses_parse_errors`.
- [ ] RED, implement, GREEN. Commit `feat(model): whitespace-only .nss formatter`.

### Task 4: Format commands and format on save

**Files:** Modify `crates/nss-editor/src/{app.rs, config.rs, ui/menu_bar.rs, ui/editor.rs}`. Test:
`crates/nss-editor/tests/ui_format.rs`.

- **Produces:** Edit → "Format document" (Shift+Alt+F) and "Format all project files" (applies to
  open buffers and files on disk through the normal save path, listing changed files in the
  status). Settings: "Format on save" (default off) and "Indent: detect / tabs / 2 / 4 spaces".
  A refused format (parse errors) shows the reason in the status bar and changes nothing.
- [ ] **Tests:** kittest: Shift+Alt+F formats the open file in one undo step; Ctrl+Z restores it
  byte-for-byte; with format-on-save on, Ctrl+S saves formatted text; with errors, nothing changes.
- [ ] RED, implement, GREEN; update `docs/todo.md` (Plan 8 [x], an "Editor" note with the house
  style). Commit `feat(editor): format document and format on save`.

---

## Decisions made in this plan (for the user to confirm)

- **D1: there is no official `.nss` standard;** the house style above follows Nilesoft's examples
  and the user's own files (tabs, one entry per line, `=` spacing as written).
- **D2: formatting is whitespace-only** and never reflows lines, so it can't break a config;
  format-on-save is off by default (diffs stay quiet until the user opts in).
- **D3: the preview stays on top by default;** the chosen position is remembered.
