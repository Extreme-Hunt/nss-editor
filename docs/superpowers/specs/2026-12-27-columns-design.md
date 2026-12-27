# NSS Editor: columns (design)

Waits for the user's approval, with its [plan](../../plans/2026-12-27-columns.md). Branch `columns`.

## Intent

The user asked for redesigns of the whole window, compared three, and chose the second: the menu as columns, one per
submenu, with everything else behind tabs. It shows where an entry sits and what is around it, which the outline, preview
and form side by side don't. It comes with a dark and a light look, a tab with the whole menu at real size, and a mark
for entries that only show sometimes.

**Goals:** every part of the app in the new look; finding and changing an entry without opening the text; seeing at a
glance where an entry shows and when. **Non-goals:** a new UI toolkit, new kinds of settings, changing the evaluator, or
how Apply works. **Anti-goals:** those of the [earlier](2026-12-07-nss-editor-design.md)
[designs](2026-12-24-menu-first-design.md): never lose or reformat text the user didn't change, never hide that text
changed or has problems, never make a property harder to find. Also: never show a condition as a plain yes or no.

It replaces the layout of the [menu first design](2026-12-24-menu-first-design.md) (sections 2 and the place of 3). Its
"Live" texts, explanations, Add property search, drafts, undo and shortcuts stay as they are.

## 1. The window

A top bar, one tab below it, and a status line.

- **Top bar:** project name (opens Start) · Menu, Preview, Rules, Theme, Settings, Files, Text · "Right-click on: a file"
  · Find · Dark mode / Light mode · Live · Save · Apply · More.
- **More** is new since the drawing, which had no place for these: open, new, copy and export a project; save all; undo,
  redo; format, format on save, indent; Switch back, Reload Shell, check shell.log, install folder; zoom; "Same light or
  dark as Windows"; exit. Shortcuts keep working.
- **Save** is new too: it shows while something is unsaved, with the number of files.
- **Problems:** the Text tab shows their number. The status line has errors and passing notes, as now.
- At first the look follows Windows. The button picks the other one, and that is remembered. It doesn't change the
  menu's own theme, which the situation decides.
- **Tabs** open with Ctrl+1 to Ctrl+7. Ctrl+E goes to Text and back. The tab isn't remembered: the app starts in Menu.
- What asks for the text now (a file, a problem, a search result, a source link, "Edit in text") opens the Text tab.
- The View menu's panels and preview position go away, with their settings.
- **In a narrow window** (less than 900 points wide, also by zoom) the least used buttons move into More: Find, Dark
  mode, then the tabs from the right. The open tab always shows.

## 2. Menu

Columns from left to right: the right-click menu, then each opened submenu. On the right the details of the selected entry.

- **Which entries:** the menu of the current situation, in its real order and with Windows' own entries. Your entries
  that don't show in that situation stay in the list where the text has them, muted, with "Not shown here" and the reason
  as a tooltip. So nothing is ever missing from the columns.
- **A row** has the icon, title, "Windows" for Windows' entries, a half circle for an entry with a condition, and an
  arrow for a submenu. Entries without a title show their command. Separators are lines, and can be selected.
- **Selecting** a submenu opens its column. The path is soft blue, the selected entry solid blue. The newest column
  scrolls into view.
- **Add** in a column's heading adds an entry, submenu or separator below the selected one of that column.
- Right-click menus, dragging with the "before, after, into" marks, and all entry shortcuts work on rows as they do now.
- **Keyboard:** Up and Down move, Right opens, Left goes back, Enter goes to Title, Esc returns to the row.
- **Narrow:** below 900 points one column shows, with the menu it is in as a Back button; selecting an entry shows its
  details in place of the column.

**Details** of your entry, top to bottom: Title, Command, Arguments, Shows on, Only when, then the other properties
that are set, Change icon, Add property, Move up, Move down, Add below, Delete, and a link to its place in the text. The
rows, their drafts and their ways to write a value are the inspector's. A submenu has no Command and Arguments.

**Details** of a Windows entry: "Windows puts this here. You can hide, rename or move it with a rule in modify.nss", with
**Hide it**, **Rename it** and **Move it**, and the rules that already change it. The rule goes where dragging puts one
now. The text names that file.

### Shows on

File, Folder, Drive, Desktop, Taskbar, each with a mark. It is about the entry and all submenus around it together:

| Mark | Meaning |
|---|---|
| ✓ | It shows when one such thing is right-clicked |
| ◐ | It can show, but `where`, `find`, `mode` or a computed `vis` or `type`, its own or a submenu's, decides |
| – | `type` or `vis` leaves it out |

- The mark comes from what is written, not from trying one situation, so a condition always shows as ◐.
- Clicking ✓ or ◐ takes the place away, – adds it. Only `type` changes, never a condition, and every other place
  (Drive only for USB, Recycle bin, and so on) keeps what it had.
- Drive stands for all kinds of drives, and Desktop for its icons' area and its background. When only some of them are on,
  the mark is ◐ and the tooltip names them.
- A place that a submenu around it leaves out can't be clicked; the tooltip names that submenu. Nor can the last place
  be taken away: no `type` means everywhere, so the tooltip points to Only when and Delete.
- A `type` that isn't plain text can't be clicked; it is changed in the text.

### Only when

One field with the `where` expression, a sentence under it, and three quick picks.

- The sentence is in words for the quick picks and a few common functions, else "Shows only when `…` is true". It adds
  what the current situation gives, and which submenu has a condition of its own.
- Quick picks: Several selected (`sel.count>1`), Shift held (`key.shift()`), Has an extension (`sel.file.ext.len>0`).
  Clicking the active one clears the field.
- Several selected also sets `mode="multiple"` when neither the entry nor a submenu around it has a mode: without it
  Shell only shows the entry for one selected thing.

## 3. Preview

The whole menu at real size with its open submenus, on the wallpaper or a dark or light backdrop. Above it: File, Folder,
Drive, Desktop, Taskbar, Several selected, Shift held, and the backdrop. They change the same situation as the top bar.

Clicking an entry selects it, with a ring around it, and its details are the same panel as in Menu. If the selected entry
doesn't show in this situation, a line says so and why. Notes about the build, dragging and right-click menus stay.

## 4. The other tabs

All use the same pattern: a list on the left, what is chosen in the middle, its details on the right.

- **Rules:** Rules, Variables and Images with their numbers; the list, each rule by what it does ("Move to Pin/Unpin,
  first"); its form.
- **Theme:** groups, properties with their value, then the value's editor with its explanation, where it is set, Clear and
  where new keys go; beside it the whole menu.
- **Settings:** the same without the menu.
- **Files:** project, folder, file, with On/Off for an import; then what the file holds, who imports it, whether Shell uses
  it, Open as text and Format.
- **Text:** files with their number of problems; the editor with its tabs, find bar, line numbers and completion, and the
  problems under it; the form of the entry at the caret with a small picture of its menu.
- **Find:** opened from the top bar or Ctrl+Shift+F: the search field and files, the matches, and the entry a match is in.

These open over the current tab, with Back or Esc returning to it:

- **Add property:** groups with a search field; properties with explanations; the value, "Written as …", Add and Cancel.
- **Icon picker:** kinds; pictures; the chosen one with colour and size.
- **Situation** ("Right-click on"): what is right-clicked; how many, keys, Windows version, theme, real paths, backdrop,
  Save as; the whole menu.
- **Start:** recent projects, Shell's own project, open and new; the chosen one with a picture of its menu.
- **Apply:** what is checked, what changes, what comes after, with Apply, Cancel and Switch back.

The small questions (changed on disk, unsaved text from before, unsaved changes, Reload Shell, Switch back, install
folder) stay dialogs in the new colours. The Text tab's fix button for a missing import is as now.

## 5. Look

| | Light | Dark | | Light | Dark |
|---|---|---|---|---|---|
| background | `#ffffff` | `#1a1d21` | accent | `#0a53a0` | `#7ab8ff` |
| panel | `#f3f5f7` | `#23272c` | on accent | `#ffffff` | `#0b1c2c` |
| text | `#16191d` | `#eef1f4` | soft accent | `#dfeaf6` | `#1c3f61` |
| muted text | `#4a535d` | `#b1bac3` | hover | `#e4e7eb` | `#2e343a` |
| field | `#ffffff` | `#121518` | danger | `#a01c1c` | `#ffaaa5` |
| control line | `#8e98a3` | `#717c87` | sometimes | `#8a5a00` | `#f2c14e` |
| hairline | `#cdd3d9` | `#3a4047` | Windows entry | `#59636e` | `#a3adb7` |
| focus ring | `#16191d` | `#ffffff` | behind dialogs | `#e6eaee` | `#14171a` |

Code: strings `#8f3a14` / `#f0b48c`, keywords `#0a53a0` / `#8cc2ff`, comments `#476a35` / `#a3c08c`, numbers `#74359b` /
`#d3a9ee`. The ring in the Preview is `#f2c14e` with a dark edge, as it lies on a wallpaper.

Segoe UI, 14 points; headings 18 and 14 semibold; labels 13 above their field. Controls 36 high, rows 38, corners 4.
Columns 236 wide at least, details 380. Colour never carries a meaning alone: each mark has a shape and a name.

## Approaches considered

- **The window:** columns (chosen); tables of the whole menu, which shows more entries at once but not how the menu looks;
  the preview in the middle, which is closest to now. The user compared all three, also their other screens.
- **What the columns list:** the situation's menu plus what is hidden (chosen); the entries as written, which loses
  Windows' entries and the real order; only what shows, which hides entries people look for.
- **Marks:** from what is written (chosen); by trying several situations, which would show a plain ✓ whenever the tried
  ones happen to pass.
- **Building it:** the frame first with the existing parts in its tabs, then tab by tab (chosen): the app works after each
  step. A second UI beside the old one would double the tests and the upkeep.

## Constraints

GNU toolchain, offline build, no new dependencies. Tests never touch the real install, the registry or the user's
settings. Everything works by keyboard and has a name for screen readers. It works at 1280x800 and at 200 % zoom. Text
has a contrast of at least 4.5:1, marks and control lines 3:1. No personal names or paths in files or pictures.

## Left to the builder

Column widths by dragging, exact spacing, the icons of the kinds in the picker, the wording of tooltips, and how rows
of long menus scroll. Whether Shell itself agrees on `desktop` against `back.desktop` and on several selected things
isn't known: both become cases of the test kit, and until it has run the app treats them as the language reference says.
