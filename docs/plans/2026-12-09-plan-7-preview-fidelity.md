# Plan 7: Preview fidelity and backdrops (implementation plan)

> This is a record of the work as it was done. What holds now is in the [status](../status.md).

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The preview looks like the real Shell menu on the user's Windows 11 machine. The right
font weight, Shell's own glyph icons, icons taken from commands and parents, the Windows 11
taskbar and desktop items, Shift-only items, and a backdrop the user picks (dark, light,
checkered, an image, or the desktop wallpaper) to judge translucency.

**Why:** the user compared real right-clicks with the preview (2026-12-09) and found bold text,
missing icons, Windows 10 taskbar items with duplicates, and grey-on-grey with no way to judge
translucency. A read-only investigation traced each to a root cause (below).

**Architecture:** fixes stay in the layer that owns each behaviour.
- `nss-editor/src/fonts.rs`: face selection by weight and italic; Shell's glyph font.
- `nss-preview` (`pipeline.rs`, `icons.rs`, `system_items.rs`, `data/system-items.toml`):
  `inherit`, icons from commands, Windows-build-aware item tables, `this.count`, default position.
- `nss-editor/src/real_system.rs`: package paths through the AppModel API.
- `nss-editor/src/ui/{preview.rs, scenario_bar.rs}`: backdrop, translucency, new scenario controls.

**Tech Stack:** Rust 2024, egui/eframe 0.38, egui_kittest, windows-sys 0.61, ttf-parser (already
used by `fonts.rs`).

**Spec:** `docs/superpowers/specs/2026-12-07-nss-editor-design.md`; Shell language reference
`docs/reference/nss-language.md`.

## Global Constraints

- **Read only:** nothing here writes the registry, the install folder or any user file except the
  editor's own settings. `shell.dll` is read as data (`LoadLibraryExW` with
  `LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE`, or a file read + PE resource walk);
  it is never executed. `shell.exe` is never run.
- **Plans 3–6 constraints still hold:** looking never edits; nothing is executed from configs or
  the preview; no per-frame re-evaluation; no UI-thread panics on user data; at most 16 new image
  rasterisations per frame.
- **Tests** never touch the real install or registry, except read-only `#[ignore]` tests. The user
  fixture `crates/nss-syntax/tests/fixtures/user` is a real config.
- **Golden menus from the user's screenshots** (Windows 11, build 22631+, this config) are the
  acceptance tests; titles in order, `—` for a separator:
  - Taskbar: `Terminal >, Go To >, Apps >, Settings, —, Task Manager, —, Taskbar settings`.
  - Taskbar › Go To › Folder: `Program Files, Program Files x86, ProgramData, Applications, Users,
    —, <user>@<computer> (label), Desktop, Downloads, Pictures, Documents, Profile, Temp`, every
    row with the parent's folder glyph.
  - Desktop background, top: `View >, Sort by >, Group by >, Refresh, —, More options >,
    Terminal >, File manage >, Develop >, —, Go To >, —, Paste, …` (the native rows after Paste
    depend on installed apps and are not asserted).
- **Toolchain:** never set `RUSTFLAGS`; run cargo from the worktree root.

## Review Focus

1. **A face family with many weights** (Nerd Fonts, Cascadia, variable fonts): `font.name` alone
   gives the Regular (400) face; `font.weight` picks the nearest weight; never a Bold/ExtraBold
   face for a plain name. Test in Task 1.
2. **No `shell.dll` found** (no install, other machine, tests): glyphs fall back to Segoe exactly
   as today; nothing fails. Test in Task 2.
3. **`inherit` with no parent image, or chained `inherit`**: no icon, never a placeholder box.
   Test in Task 3.
4. **A command that names no file, or a missing exe** (`cmd='explorer'`, `cmd='"x y.exe" -a'`,
   `cmd=some.lnk`): no icon or the right one, never a crash or a blocking lookup per frame. Test in
   Task 3.
5. **Windows 10 scenario** keeps today's Windows 10 tables and results (no regression for users on
   10). Test in Task 4.

---

### Task 1: Font face by family, weight and italic

**Root cause:** `find_face` (`fonts.rs:314-339`) takes the first face whose family matches, falling
back on subfamily "Regular" (name ID 2). Nerd Font weight files (ExtraBold, Medium…) list the
family in ID 16 and "Regular" in ID 2, so `JetBrainsMonoNerdFont-ExtraBold.ttf` wins.
`font.weight`/`font.italic` are parsed (`nss-preview/src/theme.rs`) but never reach `ensure_font`.

**Files:** Modify `crates/nss-editor/src/fonts.rs`, `crates/nss-editor/src/ui/preview.rs`.
Test: `crates/nss-editor/tests/fonts.rs` (or the existing font test file).

- **Produces:** the font index stores per face: typographic family (ID 16, else ID 1), legacy
  family (ID 1), OS/2 `usWeightClass`, italic (OS/2 `fsSelection` bit 0 or ID 17 containing
  "Italic"). `fn find_face(family: &str, weight: u16, italic: bool) -> Option<FaceRef>`: candidates
  are faces whose ID 16 or ID 1 equals `family` (ASCII case-insensitive); choose italic match
  first, then the smallest `|weight - wanted|`, ties to the lighter face. `ensure_font(family,
  weight, italic)`; the preview passes `font.weight × 100` (default 400) and `font.italic`.
- [ ] **Tests:** `plain_name_picks_regular_face`, `weight_picks_nearest`, `italic_prefers_italic`:
  build a small index from in-memory name-table facts (no system fonts needed) for a family with
  Thin/Light/Regular/Medium/Bold/ExtraBold. A `#[ignore]` test on this machine: `JetBrainsMono NF`
  resolves to the Regular file.
- [ ] RED, implement, GREEN. Commit `fix(editor): pick font faces by weight and italic`.

### Task 2: Shell's own glyph font

**Root cause:** `shell.dll` embeds a TrueType font (RCDATA resource `FONTICON`, family
`Nilesoft.Shell`, U+E000–U+E29A) that Shell registers in memory. The preview draws `\uE…` glyphs
with Segoe Fluent Icons/MDL2, which lacks most of them (tofu on File manage, Develop, Apps,
Control Panel) or has different shapes (Go To, Folder).

**Files:** Create `crates/nss-editor/src/shell_font.rs`. Modify `fonts.rs`, `ui/preview.rs`,
`ui/image_picker.rs` (its "Shell glyph font" tab), `app.rs` (load once per install).

- **Produces:** `pub fn shell_glyph_font(shell_dll: &Path) -> Option<Vec<u8>>`, read-only, max 4 MiB,
  validating it parses as a font with family `Nilesoft.Shell`. The app loads it from the detected
  install (else `C:\Program Files\Nilesoft Shell\shell.dll`) once, registers it as the first
  fallback for glyphs in U+E000–U+E29A ahead of Segoe, and as the font for `font='Nilesoft.Shell'`
  if a config names it. Without it, today's Segoe behaviour stays.
- [ ] **Tests:** `missing_dll_falls_back` (Review Focus 2); `rejects_non_font_resource` (a tempdir
  file that isn't a PE); `#[ignore]` `reads_real_fonticon` (read-only, this machine): the font has
  a glyph for U+E253 and U+E0F3. A kittest with a font injected from the ignored test's bytes is not
  possible in CI; instead unit-test that glyph lookup prefers the injected font for U+E253.
- [ ] RED, implement, GREEN. Commit `feat(editor): draw Shell's own glyph font from shell.dll`.

### Task 3: Icons from `inherit`, from the command, and from packages

**Root causes:** `image=inherit` evaluates to the string `inherit` and becomes a placeholder box
(`nss-preview/src/icons.rs:141`). Bare `image` sets `image_from_cmd` but layout never resolves it
(`pipeline.rs:617-620`, `layout.rs:313-332`). `package.path("WindowsTerminal")` falls back to
`%LOCALAPPDATA%\Packages\…`, which has no exe (`real_system.rs:119-131`).

**Files:** Modify `crates/nss-preview/src/{pipeline.rs, icons.rs, layout.rs}`,
`crates/nss-eval` system trait if a lookup is needed, `crates/nss-editor/src/real_system.rs`,
`crates/nss-editor/Cargo.toml` (windows-sys `Win32_Storage_Packaging_Appx`).

- **Produces:**
  - `inherit` (and `parent`, per the reference) takes the parent menu's resolved image, walking up
    through `expanded` parents; none → no icon (never a placeholder).
  - Bare `image`: resolve the item's `cmd` to an exe: `cmd-prompt`/`cmd-line` → `%SystemRoot%\
    System32\cmd.exe`, `cmd-ps`/`powershell` → `%SystemRoot%\System32\WindowsPowerShell\v1.0\
    powershell.exe`, `cmd-pwsh`/`pwsh` → `pwsh.exe` on PATH; an absolute or quoted path as is; a
    bare name through `PATH` then `App Paths` (HKLM/HKCU, read only), resolved once per evaluation
    (cached), never per frame. Then `IconSource::File` as today.
  - `package.path(name)` uses `GetPackagesByPackageFamily` + `GetPackagePathByFullName` (read only),
    falling back to today's behaviour.
- [ ] **Tests:** `inherit_uses_parent_image`, `inherit_without_parent_is_blank` (Review Focus 3),
  `bare_image_resolves_cmd_prompt`, `bare_image_unknown_cmd_is_blank` (Review Focus 4) with a fake
  system; golden Taskbar › Go To › Folder rows carry the folder glyph. `#[ignore]` real
  `package.path("WindowsTerminal")` contains `WindowsTerminal.exe`.
- [ ] RED, implement, GREEN. Commit `feat(preview): icons from inherit, commands and packages`.

### Task 4: Windows 11 item tables, `this.count` and default position

**Root causes:** `system-items.toml` has only Windows 10 taskbar items, chosen by target alone
(`system_items.rs:118-125`). `this.count` is hard-coded 0 (`pipeline.rs:1201-1203`), so
`where=this.count==0` is always true. Duplicate removal runs before config entries are added
(`pipeline.rs:842-866`). New entries default to the end; the real menu puts them after the first
native group. `title.more_options` reads "Show more options"; the user's real menu shows
"More options".

**Files:** Modify `crates/nss-preview/{data/system-items.toml, src/system_items.rs,
src/pipeline.rs}`, `crates/nss-eval/data/ids.toml`. Test: `crates/nss-preview/tests/pipeline.rs`
plus a new `crates/nss-preview/tests/golden_user.rs` on the user fixture.

- **Produces:**
  - Table rows and tables take an optional `builds = "22000.."` / `"..21999"` range; the scenario's
    `windows_build` picks. Windows 11 taskbar: no native items. Windows 11 desktop background:
    View, Sort by, Group by, Refresh, —, Paste, Paste shortcut, Undo, —, New, —, Display settings,
    Personalize (verify against the reference and the screenshots; the user corrects in review).
  - `this.count` in a new entry's `where` = number of items already in the destination menu at that
    point; same for menus.
  - `modify.remove.duplicate` (if the reference says it applies to added items) runs after entries
    are added.
  - Default position: follow the reference's rule for `pos=auto`; the golden desktop test pins the
    observed order (Shell items after the first native group).
  - `title.more_options` = "More options".
- [ ] **Tests:** the three golden menus (Global Constraints) on the user fixture at build 22631;
  `win10_taskbar_unchanged` (Review Focus 5) at build 19045.
- [ ] RED, implement, GREEN. Commit `fix(preview): Windows 11 item tables, this.count and default position`.

### Task 5: Shift-only items and more scenario controls

**Root cause:** evaluation handles `key.*`, but table rows have no Shift-only flag (Windows adds
"Open PowerShell window here", "Copy as path" etc. only with Shift), and the scenario bar lacks
`lbutton`/`rbutton` and the Windows version.

**Files:** Modify `crates/nss-preview/{data/system-items.toml, src/system_items.rs}`,
`crates/nss-editor/src/ui/scenario_bar.rs`, scenario storage if versioned.

- **Produces:** row flag `extended = true`, shown only when `keys.shift`; the File/Folder/Back
  tables mark Windows' Shift-only verbs (Copy as path, Open PowerShell window here, Open Linux shell
  here, Pin to Start for some targets; per the reference). The scenario bar gains "Left button",
  "Right button" (default on), and "Windows 10 / Windows 11" (sets `windows_build` to 19045 /
  22631, default 11). Saved scenarios keep the new fields (serde default for old files).
- [ ] **Tests:** `shift_adds_extended_verbs`, `scenario_without_new_fields_loads`; kittest: ticking
  Shift on Taskbar shows the config's Shift-only entries (e.g. "Exit Explorer").
- [ ] RED, implement, GREEN. Commit `feat(preview): Shift-only items; mouse buttons and Windows version in the scenario bar`.

### Task 6: Preview backdrop and translucency

**Root cause:** the preview panel paints no backdrop (egui's panel grey), and translucent menus are
only drawn against a checkerboard inside the menu when an effect is set (`preview.rs:649-678`).

**Files:** Create `crates/nss-editor/src/ui/backdrop.rs`. Modify `ui/preview.rs`,
`ui/scenario_bar.rs` (or the preview header), `config.rs` (`Settings.preview_backdrop`).

- **Produces:**
  - `enum Backdrop { Dark, Light, Checkered, Image(PathBuf), Wallpaper }`, default Dark (#202020),
    Light #f3f3f3; Checkered 8 px; Image/Wallpaper drawn "cover" (scaled to fill, centred).
    Wallpaper path via `SystemParametersInfoW(SPI_GETDESKWALLPAPER)` (read only); a missing or
    unreadable image falls back to Checkered with a status note. Saved in `settings.json`.
  - The menu is drawn over the backdrop with its real alpha (`background.opacity`). For
    `background.effect` acrylic/mica, the area under the menu shows a blurred copy of the backdrop
    (computed once per backdrop and size change, off the paint path, box blur radius ~ 24 px at
    1×) tinted by the effect colour; the old in-menu checkerboard goes away.
  - A small selector in the preview header ("Backdrop: Dark ▾", plus "Image…").
- [ ] **Tests:** `backdrop_setting_roundtrips`, `missing_image_falls_back`, kittest: switching
  backdrop changes the painted backdrop colour under the menu; the blur is computed once (counter on
  a test seam), not per frame.
- [ ] RED, implement, GREEN; manual run: launch + screenshot only. Update `docs/todo.md` (Plan 7
  [x], a short "Preview fidelity" note). Commit `feat(editor): preview backdrops and translucency`.

---

## Decisions made in this plan (for the user to confirm)

- **D1: native item tables are written by hand** from the reference, Windows 11 knowledge and the
  user's screenshots. Reading the real items from Windows (`IContextMenu`) would load every shell
  extension, including Shell's own `shell.dll`, into the editor; that is left out.
- **D2: acrylic/mica are approximated** with a blurred, tinted copy of the backdrop; Windows'
  noise texture and live blur of other windows are not reproduced.
- **D3: `inherit` and bare `image` follow the reference** where the investigation couldn't confirm
  Shell's exact rules; the golden tests from the user's screenshots decide.
- **D4: the theme quirk stays as Shell defines it:** `imports/theme.nss` resets
  `background.color/opacity/effect` to `default` after the catppuccin theme. If Shell keeps the
  earlier values instead, Task 4's golden check (menu colour) will show it and we fix the resolver.
