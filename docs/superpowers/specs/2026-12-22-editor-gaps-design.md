# NSS Editor: closing the gaps (design)

> This is a record of the work as it was done. What holds now is in the [status](../../status.md).
> The window it describes was replaced by the [columns design](2026-12-27-columns-design.md).

Approved by the user on 2026-12-22. Branch `worktree-editor-gaps`.

## Intent

The editor does what version 1 set out to do, but everyday editing is slower than it should be: set
values are hard to spot, common actions are missing, and the first screen leads nowhere.

**Goals:** the items below. **Non-goals:** replace, pixel-perfect rendering, an installer, legacy
syntax. **Anti-goals:** those of the [first design](2026-12-07-nss-editor-design.md), above all:
never lose or reformat hand-written text, and never offer an edit that can't be made.

## Inspector

Only set fields have an editor; an unset one is a single quiet line. (Since replaced: see [menu first](2026-12-24-menu-first-design.md), section 4.)

    item "Commit"
    ▾ Basic
      Title                       ƒx   ×
      [ commit                         ]
      Image                       ƒx   ×
      [ E115 ] glyph   …   ▣
      Image (selected)               Set
      Tip                            Set
    ▸ Placement
    ▸ Command · 1 set

- "Set" opens the field's editor, "×" clears it, "ƒx" switches between value and expression. A field
  that can be a bare word (`admin`, `image`) offers that under Set.
- Fields keep their place. A closed group says how many of its fields are set.
- Theme and settings forms work the same way and keep their source links.
- What a field evaluates to, "not applied: …" and read-only blocks stay.

## The rest

- **Outline names:** the title as the menu shows it in the current scenario; the expression is in the
  tooltip. Without an evaluated title, the text as now. The inspector heading follows.
- **Left panel:** an imported file's row has the import's checkbox; the imports group goes. Imports
  that match no single project file stay in a small group.
- **Start screen:** with no project open, the middle has the recent projects, Open folder, Open active
  project and New project.
- **Find:** Ctrl+F in the file, Ctrl+Shift+F across the project. No replace.
- **Entry actions:** Ctrl+D/C/X/V duplicate, copy, cut and paste the selected entry, as plain `.nss`
  text; also in the row menu and the Edit menu. While a text field or the code editor has the focus,
  C, X and V act on text.
- **Move up/down:** Alt+Up/Down and the row menu, within the same menu, in source order. Refused with
  a reason when it can't be done.
- **Autocomplete:** property names, their fixed values, theme and settings keys, `$variables`,
  `@images` and functions, in the code editor and ƒx fields; as you type or with Ctrl+Space.
- **Panel sizes:** saved in `settings.json`.
- **Code:** `app.rs` and `pipeline.rs` are split into modules first, without a change in behaviour.

## Approaches considered

1. **One quiet line per unset field** (chosen): short, and every property stays discoverable.
2. Unset fields behind "Add property": shorter still, but you must know what exists.
3. Only quieter colours: the form stays as long.

## Constraints

As in the first design: GNU toolchain, offline build, tests never touch the real install or the
user's settings. Every change is reachable by keyboard and has a name for assistive technology.
