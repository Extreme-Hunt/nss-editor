# NSS Editor — design

Date: 2026-12-07 · Status: draft for approval

A Rust desktop app for visually editing Nilesoft Shell (`.nss`) context-menu configurations.
Language reference used throughout: [`docs/reference/nss-language.md`](../../reference/nss-language.md).

## 1. Intent and why

The user customizes their Windows context menu with Nilesoft Shell 1.9.18 and wants to tinker with it
without hand-editing `.nss` files in `C:\Program Files\Nilesoft Shell`. The tool is for his own use.

The main way of working: **click an item in a rendered preview of the menu and change it through a
form.** A text editor sits alongside for when the form isn't the fastest route. The forms should reach
everything the `.nss` language can express. Hand-written files must survive: comments, commented-out
blocks, formatting and expressions are kept exactly when saving.

Work happens in a **project** (a folder anywhere), not in Program Files. A project can be exported, and
can be **applied** — made the live Shell configuration — which needs admin rights.

## 2. Goals, non-goals, anti-goals

**Goals**
1. Open, edit and save a multi-file config (root `shell.nss` + its `import` tree) losslessly: an
   unmodified file saves back byte-for-byte; an edit changes only the text it touches.
2. Live preview of the menu, rendered from the project with its theme applied, for a chosen simulated
   right-click situation ("scenario").
3. Click-to-edit: selecting an item in the preview opens its properties in a form; the text editor
   jumps to its source.
4. Forms covering every entry type, property, `settings` key and `theme` key in the reference, with an
   expression escape hatch on every field.
5. Projects: create, import from the current install, open, save, export (folder or zip), apply to the
   install (with backup and restore).

**Non-goals**
- Pixel-perfect reproduction of Shell's rendering. Close enough to judge layout, icons and colors.
- Running item commands from the preview (no `cmd` is ever executed by the editor).
- Showing items contributed by other programs' shell extensions.
- Supporting the legacy syntax the current parser rejects (`static{}`, `dynamic{}`, …) beyond
  preserving it as text and flagging it.
- A polished, general-audience product; installers; non-Windows platforms.

**Anti-goals** (failure even if everything else works)
- Losing or reformatting anything the user wrote by hand — comments, spacing, commented-out menus.
- Silently dropping a construct the forms don't understand. Anything unknown stays in the file and is
  editable as raw text.
- Writing to Program Files without an explicit Apply, or applying without a restorable backup.
- Making hand-editing worse: the files must remain normal `.nss` files that Shell and a text editor
  read exactly as before.

## 3. Constraints

- Rust 1.100, **GNU** toolchain (`x86_64-pc-windows-gnu`) — dependencies must build without MSVC.
- Windows 11; target Nilesoft Shell **1.9.18**. Parser behavior follows the upstream source where the
  docs disagree.
- Shell only reads config from its install folder (or the registry `config` value) and does **not**
  reload on file change; reload needs Ctrl+right-click or an Explorer restart.
- The install folder is under Program Files: writing requires elevation.
- Real configs (the user's) hard-code paths like `C:\Program Files\Nilesoft Shell\scripts\git.bat` and
  use `@app.dir`; these refer to the install location, not the project folder, and must keep working
  after Apply.

## 4. Approaches considered

| Approach | Trade-off | Verdict |
|---|---|---|
| **egui / eframe** | All Rust, single exe, easy custom painting for the preview, quick iteration; looks like a dev tool, basic text editor | **Chosen** |
| Tauri (Rust + web UI) | Best preview fidelity via CSS, CodeMirror/Monaco for free; half the app isn't Rust, ships a webview | Rejected: user wants Rust |
| Slint | Cleaner native look; awkward for a constantly-changing menu tree and many dynamic forms | Rejected |

Independent of the toolkit, a **lossless parser** (concrete syntax tree keeping every byte) is
required to meet the "keep comments" goal.

## 5. Architecture

Cargo workspace, layered so the hard logic is testable without a GUI:

| Crate | Responsibility |
|---|---|
| `nss-syntax` | Lexer + lossless CST (e.g. `rowan`). Every byte — trivia, comments, quotes — is in the tree. Error-tolerant: unparseable spans become error nodes, never dropped. |
| `nss-model` | Typed views over the CST: `Settings`, `Theme`, `Item`, `Menu`, `Separator`, `Modify`, `Remove`, `Variable`, `ImageDecl`, `Import`, `Lang`. Edit operations that return minimal text edits. Project / import-graph loading. Diagnostics (unknown keys, range checks, legacy syntax). |
| `nss-eval` | Expression evaluator against a simulated context (`Scenario`). |
| `nss-preview` | Builds the effective menu for a scenario (system items → modify/remove → new items) and lays it out using the theme. Produces a draw list; no egui dependency in the logic. |
| `nss-editor` (bin) | eframe app: panels, forms, text editor, preview painting, project and apply workflows. |

### 5.1 Lossless editing
- Parsing then printing any file must reproduce it exactly. This is the core invariant and is tested
  against the user's 12 real files (§10) plus upstream example configs.
- Form edits translate to targeted CST edits: replace a property's value, add a property, remove one,
  insert/move/delete an entry. Only the affected span is rewritten.
- New text matches its neighbors: indentation copied from siblings, quote style copied from the
  same property elsewhere in the file (default `'…'`), new properties appended on the same line
  unless the entry is already multi-line.
- After every edit the file is reparsed; the model is always derived from text (text is the single
  source of truth). Undo/redo is per-file text history shared by form and text edits.

### 5.2 Project
- A project is a folder mirroring the install layout: `shell.nss` at the root, plus any `imports/`,
  `themes/`, `scripts/` and other files it references.
- Editor-only data lives in `<project>/.nss-editor/` (saved scenarios, UI state) and is never applied.
- The app keeps a recent-projects list in `%APPDATA%\nss-editor\`.
- **New project:** from a minimal template, or **Import from install** (copies all `.nss` files and
  `scripts/` from the install folder; binaries such as `shell.dll`/`shell.exe` are not copied).
- Imports are resolved relative to the importing file, including imports inside blocks (partials)
  and `import lang`. Missing imports show as diagnostics.
- **Hard-coded install paths** (`C:\Program Files\Nilesoft Shell\…`) and `@app.dir` are left as-is;
  the preview resolves `app.dir` to the install folder. The editor does not rewrite paths.

## 6. User interface

```
┌ File  Edit  Project  View ───────────────────────────── [Apply…] [Export…] ┐
│ PROJECT         │ Scenario: [File: main.rs ▾] [count 1] [⇧][Ctrl] [Dark ▾]│ INSPECTOR       │
│ ▸ shell.nss     │                                                        │ Item  "commit"  │
│ ▾ imports/      │      ┌──────────────────────┐                          │ ─ Basic ─────── │
│    develop.nss  │      │ ⌂ Open               │                          │ title  [commit] │
│    modify.nss   │      │ ✎ Open with VS Code  │                          │ image  [\uE115]⊞│
│ ▸ themes/       │      │ ─────────────────────│                          │ tip    [      ] │
│ OUTLINE         │      │ ⚙ Develop          ▸ │┌───────────┐             │ ─ Placement ─── │
│ ▾ menu Develop  │      │ ⌘ Terminal         ▸ ││ init      │             │ pos  sep  menu  │
│   ▸ editors     │      │ …                    ││ ▶commit◀  │             │ ─ Conditions ── │
│   ▾ git         │      └──────────────────────┘│ amend     │             │ type ☑file ☐dir │
│      commit ◀   │                              └───────────┘             │ where [ƒx …] ✓  │
│ modify rules(14)│                                                        │ ─ Command ───── │
│ variables (2)   ├────────────────────────────────────────────────────────┤ kind [cmd-line▾]│
│ images (120)    │ develop.nss  ×  modify.nss                             │ value [/C "…"]  │
│ theme / settings│  42│ item(title='commit' image=\uE115 cmd-line=…)       │ admin ☐ window ▾│
│                 │ PROBLEMS (1)  modify.nss:12 unknown key 'opactiy'      │                 │
└─────────────────┴────────────────────────────────────────────────────────┴─────────────────┘
```

- **Left:** project file tree, and an outline of the selected file or the whole project (menus/items
  as a tree; modify/remove rules; variables; image declarations; theme; settings). The outline also
  shows items that don't appear in the current scenario, greyed, with the reason.
- **Center top:** the preview canvas with the scenario bar. Submenus open on hover like the real menu,
  and stay pinned while the selected item is inside them.
- **Center bottom:** tabbed text editor with syntax highlighting and error underlines, plus a problems
  list. Docked panels can be resized or collapsed.
- **Right:** the inspector for the selection.
- Selecting anywhere (preview, outline, text cursor) selects the same entry everywhere.
- Drag and drop in the outline and the preview to reorder or move into a submenu. Where possible this
  is a source move; when the entry's position comes from `pos=`/`menu=`, the drop edits those properties
  instead. The rule is shown in the drop tooltip.
- Add-entry toolbar/context menu: item, menu, separator, modify rule, remove rule, variable, image.
  New entries go into the file and position the user is looking at.

### 6.1 Inspector forms
- Grouped sections per entry type:
  - **Basic:** title, image, image.sel, tip, keys.
  - **Placement:** pos, sep, menu/parent, col, expanded.
  - **Conditions:** type (checkbox grid incl. exclusions), mode, where, find, in, clsid.
  - **Command:** kind (`cmd`, `cmd-line`, `cmd-prompt`, `cmd-ps`, `cmd-pwsh`, `cmd-shell`,
    `cmd-explorer`), args, dir, admin, window, wait, invoke, verb, multiple command groups.
  - **State:** vis, checked, default, id.
- Only properties valid for the entry type are offered (per reference §5); modify rules show the
  modify-allowed subset.
- **Every field has three states:** *unset*, *literal* (a fitting widget — text, number with the
  documented range, dropdown of constants, color picker, checkbox), or *expression* (raw text box with
  highlighting). If the file holds something the widget can't represent, the field opens in expression
  mode. Nothing is ever coerced.
- Bare flags (`admin`, `sep`, `image`, …) are a distinct state and preserved as bare.
- `where`/`checked`/`vis` and other expressions show their evaluated value for the current scenario
  next to the field (✓/✗/value, or "can't evaluate: <reason>").
- Aliases are kept as written (`separator=` stays `separator=`); new properties use the canonical name.
- **Theme and settings** each get a full form built from reference §3–4: color pickers with opacity,
  sliders with documented ranges, enum dropdowns, padding/margin editors, gradient-stop editor. Where a
  key is set in several places (e.g. a theme file plus `imports/theme.nss`), the form shows the effective
  value and which file/line sets it; editing changes that source line.
- **Image picker** with tabs:
  - Built-in icons (`icon.*`, including `@` declarations from the project).
  - Shell glyph font browser with color/size.
  - Segoe/Fluent glyphs.
  - File (exe/dll/ico/png with index).
  - Inline SVG editor with live render using the theme's `image.color1/2/3`.
  - Color swatch.
- **Variables and image declarations:** list and edit; the image list renders each declared SVG.
- **Imports:** listed per file with a toggle that comments/uncomments the `import` line, which matches
  how the theme is switched today (three `import` lines, two commented out).

### 6.2 Text editor
- Syntax highlighting from `nss-syntax` tokens; diagnostics underlined; hover shows the message.
- Text edits reparse on change (debounced ~150 ms); preview and forms update. Parse errors keep the
  last good model for the preview and mark the broken entry.
- Built on egui's `TextEdit` with a custom layouter. Autocomplete is a later nice-to-have, not v1.

## 7. Preview

### 7.1 Scenario (the simulated right-click)
- **Target:** file (name and extension), folder, drive (fixed/usb/…), folder background (`back`),
  desktop, taskbar, recycle bin, namespace, title bar, edit box, start.
- **Selection count** and the list of selected paths. Paths may be fake; a "use real path" option lets
  path functions see the real file system.
- **Keys held:** Shift, Ctrl, Alt, Win, plus mouse buttons for `key.lbutton()`/`key.rbutton()`.
- **Environment:** dark/light theme, Windows version (`sys.is11` etc.), process (`explorer`), window
  flags.
- Scenarios are named and saved in `.nss-editor/scenarios.toml`. Built-ins ship for file, folder,
  folder background, desktop and taskbar.

### 7.2 System items
- A built-in table of standard Windows menu items per target (id, localized English title,
  default position, icon) stands in for the items Explorer would supply. That way `modify`/`remove`,
  `this.id(...)`, `find=` and `menu=`/`pos=` moves show their effect.
- The table is data (a TOML file in the repo), so it can be extended without code changes.

### 7.3 Evaluation
- Pipeline:
  1. Start from the system items for the scenario.
  2. Apply `settings.modify.remove.*`.
  3. Apply `modify`/`remove` rules in source order (matching via `find`/`where`/`type`/`mode`/`in`).
  4. Add `item`/`menu`/`separator` entries filtered by `type`/`mode`/`where`.
  5. Resolve `pos`/`menu`/`sep`/`expanded`/`col`.
  6. Evaluate `title`, `image`, `checked`, `vis` and `keys` expressions.
- The evaluator implements the full expression grammar (reference §1) and namespaces:
  - `sel`, `this`, `window`, `process`, `key`, `sys`, `user`, `app`, `theme` and `loc` read from the
    scenario.
  - `str`, `path` (pure string functions), `regex`, `color`, `if`, `len`, `indexof` and the other
    pure built-ins are implemented for real.
  - Read-only system queries (`path.exists`, `io.file.exists`, `package.exists`, `reg.get`,
    `font.exists`, `sys.var`) hit the real system.
  - Anything with side effects (`io.copy/move/delete/write`, `reg.set/delete`, `msg`, `command.*`,
    `clipboard.set`, `input`, `ini.set`, `app.reload`) is **never executed**. These return a neutral
    value, and the item gets a small "side effect skipped" marker.
  - An unknown function or a runtime error makes that one expression "undetermined". The item is
    then shown with a dashed outline instead of being hidden, and the reason shows in the inspector.
- Evaluation is capped (step and time limit) so `for`/`foreach` can't hang the UI.

### 7.4 Rendering
- Drawn with the egui painter, following the theme: `view` density, padding/margin, radius, border,
  shadow, separator, font name/size/weight, text/back/symbol colors per state, image gap/size/align,
  and `layout.rtl`/`popup`.
- `background.effect` (blur/acrylic/mica) is approximated by the background color at its opacity
  over a neutral checker/wallpaper sample.
- Fonts are looked up by family name among installed system fonts (e.g. "JetBrainsMono NF").
- Icons:
  - SVG via `resvg` (with `@image.colorN` substituted).
  - exe/dll/ico icons extracted via the Windows API.
  - Glyphs rendered from Shell's own glyph font if it can be located in the install (see §11),
    otherwise Segoe Fluent Icons / Segoe MDL2 with a "glyph font not found" note.
- Hover, selected, disabled and checked/radio states are rendered. `\t` right-aligns key text.
  Tooltips (`tip`) show on hover using the theme/settings tip colors.

## 8. Diagnostics
- Parse errors with file:line:col.
- Unknown keys and properties, including likely typos (`opactiy` → `opacity`).
- Values outside the documented ranges.
- A property not allowed on that entry type (e.g. `cmd` on `modify`).
- Missing required properties (item without title or image; modify without find/where).
- `type` combinations Shell rejects.
- Legacy syntax.
- Missing import files or image files.
- Duplicate `image` (an error in Shell).
- Diagnostics are warnings; nothing blocks saving. Apply warns if there are errors.

## 9. Export, Apply, Restore

- **Save** writes only the project folder.
- **Export:** copy the project (minus `.nss-editor/`) to a folder or a `.zip`.
- **Apply…** opens a dialog:
  1. A summary of what will change in the install folder: files added, changed (with a text diff
     view), and present in the install but not in the project. That last group is kept by default,
     with a checkbox to delete them.
  2. Diagnostics summary.
  3. On confirm:
     - Back up the install's current `.nss` files and `scripts/` to
       `%LOCALAPPDATA%\nss-editor\backups\<timestamp>\`.
     - Stage the project files in a temp folder.
     - Relaunch the editor exe elevated (`ShellExecute` verb `runas`) with
       `--apply <staging> <install>`. That instance copies the files and exits; it does nothing else.
  4. Reload options after copying:
     - (a) "I'll Ctrl+right-click myself" (default, no disruption);
     - (b) restart Explorer via `shell.exe -restart`.
  5. Afterwards the editor reads `shell.log` and shows any new errors Shell reported.
- **Restore backup…** lists backups and applies one through the same elevated path.
- The install folder is found from the registry key Shell registers (CLSID `InprocServer32` path of
  `shell.dll`), falling back to `C:\Program Files\Nilesoft Shell`, and can be set manually.
- The registry `config` path override is respected if present: Apply writes where Shell actually reads.

## 10. Testing
- **Round-trip:** every file in the user's install (`shell.nss`, 8 imports, 3 themes) and the upstream
  example configs parse and print back byte-identical. This is a CI-style test using fixture copies
  committed to the repo.
- **Parser:** one fixture per construct listed in the reference, including error recovery cases.
- **Edit operations:** golden tests of input text + operation → expected output text (minimal diff,
  indentation and quote style matched).
- **Evaluator:** table tests per namespace and operator, including the precedence quirk and `=` vs `==`.
- **Preview pipeline:** given a scenario and fixture config, the expected list of visible items and
  their order. Covers the user's real modify rules (e.g. send_to/share moved into "More options").
- **UI:** smoke tests with `egui_kittest` for selection sync and form→text edits.

## 11. Left to the builder
- Crate choices beyond those named (CST library, zip, Windows API bindings, file watching), provided
  they build on the GNU toolchain.
- Exact Windows 11 menu metrics (heights, paddings per `view`), tuned by eye against the real menu.
- Where Shell's glyph font comes from. It may be embedded in `shell.dll` as a resource. If it can't
  be extracted, ship the Segoe fallback and show glyphs as code points in the picker.
- Contents of the system-items table (start with the ids in reference §7 relevant to each target).
- Suggested build order:
  1. Parser + round-trip.
  2. Model, outline and text editor.
  3. Evaluator and preview.
  4. Inspector forms.
  5. Theme/settings/image editors.
  6. Projects, export, apply.

## 12. Decisions made by Claude (not yet confirmed by the user)
- Text is the single source of truth; forms edit text (rather than a separate data model).
- Read-only system queries in previews hit the real system; side-effecting ones are never run.
- Apply keeps install files that aren't in the project unless explicitly ticked for deletion.
- Default reload after Apply is "user Ctrl+right-clicks", with Explorer restart as an option.
- Editor metadata lives in `.nss-editor/` inside the project.
- Hard-coded install paths in configs are left untouched.
