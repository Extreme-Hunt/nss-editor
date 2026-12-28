# Review fixes, 2026-12-22 (implementation plan)

> This is a record of the work as it was done. What holds now is in the [status](../status.md).

**Goal:** fix the findings of the whole-codebase review of 2026-12-22
(reports 01–06, which are not in the repository; IDs below are from there), most severe first.

**Rules for every fix:** a failing test first, then the smallest root-cause fix; existing tests keep passing (a test
that asserts the bug is corrected, and the commit says so); clippy and fmt clean; one commit per finding or tight group.

## What Nilesoft Shell does (checked in its source, `src/dll/src`, github.com/moudey/Shell @ 81ec1a4)

- **`menu=`/`parent=` on `modify`** (`ContextMenu.cpp` `build_main_system_menuitems`): the value is trimmed of `/` and
  compared with a submenu's *full path from the root*, titles normalised and lower-cased, joined by `/`. Nested paths
  such as `develop/git` are valid. A bare name only means a top-level menu.
- **`in=`:** compared with the item's full parent path. Without `in` (or with an empty one) a rule only applies at the top
  level; `*` applies anywhere.
- **Moving an item out of a submenu needs a `find`:** with only `where`, a rule with `menu=` is skipped below the root.
- **`find='"text"'`** is the *exact* title (`SearchType::Equals`), not a whole-word match (`Include/FindPattern.h`). `*x` ends
  with, `x*` starts with, `*x*` and plain `x` contain.
- **`pos=N`** (`OnInitMenuPopup`): groups are joined first (new top, system top + auto, new auto, bottoms, middles), then
  custom positions are inserted one at a time into the list so far, new items before system items. Out of range appends.
- **Titles** split into title and keys at a real TAB (or backspace) character (`Include/MenuItem.h` `normalize`), never at a
  backslash followed by `t` in evaluated text.

## Packages

| Package | Findings | Owns |
|---|---|---|
| A model + forms | M1, M2, M3, M5–M12, M14, C9, U15 | `nss-syntax`, `nss-model` (not `SourceFile::save`/`target_exists`), `ui/inspector/*` |
| B core | C1–C5, C7, C8, C10, C12–C16, I6 | `workspace`, `document`, `watcher`, `config`, `projects`, `format_cmd`, `main`, save/undo/sync in `app.rs`, `SourceFile::save`, `target_exists` |
| C preview + drag | P1–P15, P17, P18, P20, E1 | `nss-preview`, `preview_state`, `preview_cache`, `fonts`, `icons`, `drop`, drop slots in `ui/preview.rs`, language reference |
| D evaluator | E2–E16 | `nss-eval`, `real_system`, `winicon` |
| E install | I1–I5, I7–I9, I11–I13, U2, U13 | `install/*`, `ui/{apply,switch_back,reload,install_folder}.rs` |
| F UI | U1, U3–U12, U14, C6, C17 | `ui/{mod,status,tabs,style,preview,image_picker,conflict,menu_bar}.rs`, layout and shortcuts in `app.rs` |
| Lead | X2 (serde), X3, X5, docs | manifests, README, `docs/todo.md`, `docs/lessons.md` |

**Left alone, with reason:** C11 (splitting `App`: a refactor better done alone), C18/C19/P16/P19 (fine at real sizes, per the
review), I10 (needs a hostile same-user process), X2 `ttf-parser` (no known hole; replacing it is its own task), the open design
items of the 2026-12-21 UI review (4–9, 12).
