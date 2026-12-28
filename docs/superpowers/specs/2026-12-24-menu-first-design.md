# NSS Editor: menu first (design)

> This is a record of the work as it was done. What holds now is in the [status](../../status.md).
> The window it describes was replaced by the [columns design](2026-12-27-columns-design.md).

Approved by the user on 2026-12-24, with its [plan](../../plans/2026-12-24-menu-first.md). Branch `worktree-menu-first`.

## Intent

The menu is what people come to change, yet it gets less than half the window's height, and a form buries the few set
fields among the unset ones. A bigger preview is only worth it when it is right, so that is checked first.

**Goals:** a preview checked against the real Shell; the preview as the main view; shorter forms; saying when saving is
enough. **Non-goals:** a new UI toolkit, new kinds of edits, pixel-perfect rendering, changing how Apply works.
**Anti-goals:** those of the [first design](2026-12-07-nss-editor-design.md); also: never hide that text changed or has
problems, and never make a property harder to find than it is now.

## 1. Accuracy

A test kit shows small menus in the real Shell and photographs them. The results become tests of the preview.

- **Where:** only in a virtual machine. The kit stops on a physical PC, and it never touches the user's own install.
- **Who:** the user runs it in the "Windows 11 Sandbox" VM, from a checkpoint.
- **What it checks**, the rules now marked as guesses in `docs/todo.md`:
  1. the place of entries without `pos`, and the order under `pos=top` and `pos=1`;
  2. `indexof` with an offset, and whether a number in `pos` counts separators;
  3. `menu=` with nested parents and with a title that has a `/`;
  4. the values of `color.rgba`, `str.join`, `sel.type` and `package`, shown as titles;
  5. `effect` mica and tabbed, by eye.
- **When Shell differs,** the preview changes, not the test. A difference we can't or won't fix is listed as a known gap.
- The same run tries our installer: install, "Open with", start, uninstall, and what stays behind.

## 2. Layout

- **The text is hidden at first.** The preview fills the middle, with the outline on its left and the form on its right.
- **Show text / Hide text** is a button in the status bar, a checkbox in View, and Ctrl+E. That choice is remembered.
- **Asking for text opens it:** a file in the tree, a search result, a problem, "Edit in text", a link to a source line,
  or Ctrl+F. This isn't remembered: the next start uses the last choice made with the button.
- Selecting an entry in the preview or the outline does not open the text.
- With the text shown, everything is as now, including the side the preview is on.
- With the preview hidden, the text always shows, so the middle is never empty.
- Existing users also start with the text hidden, once. The button is always in view.

## 3. "Live"

The status bar says how the open project relates to Shell:

| Situation | Text |
|---|---|
| Shell loads this project | Live: saving is enough |
| The same, but some entries aren't linked | Live, except *names*: Apply links them |
| Shell loads something else | Not live: Apply to use it |
| No Shell install found | nothing |

A tooltip explains that Shell picks up saved changes at its next reload (Ctrl+right-click).

## 4. Forms

This replaces the "one quiet line per unset field" of the [previous design](2026-12-22-editor-gaps-design.md).

- A form lists the fields that are set, under the same group headings. A group without any isn't shown.
- **Always shown:** Title and Image, and Command while the item has no command of any kind.
- **Add property** below them opens a list with a search field. It has every unset property, grouped, each with one line
  of explanation. Search matches the label, the name in the text, its aliases and the explanation.
- Arrow keys and Enter work in the list. Choosing one adds its row with the editor open and focused. The other ways to
  write it (expression, bare word) are on the row, as now.
- "×" clears a field and its row goes. The focus goes to Add property, and undo brings the field back.
- The theme and settings forms work the same way, with Add property at the top: those forms are long. A key set in any file is shown, with its sources.

## Approaches considered

- **Accuracy:** a kit the user runs (chosen); an agent driving the VM, which needs rights to Hyper-V; reading Shell's source only, which is what led to the guesses.
- **Layout:** text on demand (chosen); preview and text side by side, which leaves both narrow at 1280 px.
- **Forms:** search with explanations (chosen); quiet lines as now, which stay long; a plain list of names, which only
  helps people who know them.
- **Apply:** one import line in Shell's own file was dropped. For a linked project saving is already enough, and scripts
  that use Shell's install path would still need links.

## Constraints

As before: GNU toolchain, offline build, tests never touch the real install or the user's settings, usable by keyboard
and screen reader, and at 1280x800.
