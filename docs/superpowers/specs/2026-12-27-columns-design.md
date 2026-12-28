# NSS Editor: columns (design)

Approved by the user on 2026-12-27, with its [plan](../../plans/2026-12-27-columns.md). Branch `columns`.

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
- **Each tab remembers its own selection and half-typed text.** Menu, Preview, Text and Find share one selection, the entry;
  Rules, Theme and Settings each have their own. Only the open tab's selection moves the caret and gets the shortcuts.
- The View menu's panels and preview position go away, with their settings.
- **In a narrow window** (less than 900 points wide, also by zoom) the least used buttons move into More: Find, Dark
  mode, then the tabs from the right. The open tab always shows.

## 2. Menu

Columns from left to right: the right-click menu, then each opened submenu. On the right the details of the selected entry.

- **Which entries:** the menu of the current situation, in its real order and with Windows' own entries. Your entries
  that don't show in that situation stay in the list where the text has them, muted, with "Not shown here" and the reason
  as a tooltip. Windows entries that a rule hides stay too, with that rule. So nothing is ever missing from the columns.
- Only files that Shell reads through `shell.nss` are in the columns. What another file holds is listed under Files.
- **A row** has the icon, title, "Windows" for Windows' entries, a half circle for an entry with a condition, and an
  arrow for a submenu. Entries without a title show their command. Separators are lines, and can be selected.
- **Selecting** a submenu opens its column. The path is soft blue, the selected entry solid blue. The newest column
  scrolls into view.
- **Add** in a column's heading adds an entry, submenu or separator below the selected one of that column. Below a Windows
  entry it writes the place (`pos=`) as dragging there does, and the result is checked the same way.
- **Dragging** a shown row does what dragging in the preview does now, a hidden one what dragging in the outline does.
- Right-click menus, the "before, after, into" marks and all entry shortcuts work on rows as they do now.
- **Keyboard:** Up and Down move, Right opens, Left goes back, Enter goes to Title, Esc returns to the row.
- **Narrow:** below 900 points one column shows, with the menu it is in as a Back button; selecting an entry shows its
  details in place of the column.

**Details** of your entry, top to bottom: Title, Command, Arguments, Shows on, Only when, then the other properties
that are set, In the preview (shown or not, why, and what each condition gives, as now), Change icon, Add property, Move
up, Move down, Add below, Delete, and a link to its place in the text. The rows, their drafts and their ways to write a
value are the inspector's. A submenu has no Command and Arguments.

**Details** of a Windows entry: "Windows puts this here. You can hide, rename or move it with a rule in modify.nss", with
**Hide it**, **Rename it** and **Move it**, and the rules that already change it. The rule goes where dragging puts one
now, and the text names that file. A rule can undo or miss what an earlier one did, so each change is first tried on the
simulated menu: it is only written when exactly the asked change happens, else the reason is shown.

### Shows on

File, Folder, Drive, Desktop, Taskbar, each with a mark. It is about the entry and all submenus around it together:

| Mark | Meaning |
|---|---|
| ✓ | It shows when one such thing is right-clicked |
| ◐ | It can show, but `where`, `find`, `mode` or a computed `vis`, its own or a submenu's, decides |
| – | `type` or `vis`, its own or a submenu's, leaves it out |

- The mark comes from what is written, not from trying one situation, so a condition always shows as ◐.
- Clicking ✓ or ◐ takes the place away, – adds it. Only `type` changes, never a condition, and every other place
  (Drive only for USB, Recycle bin, and so on) keeps what it had.
- Drive stands for all kinds of drives, and Desktop for its icons' area and its background. When only some of them are on,
  the mark is ◐ and the tooltip names them.
- A place that a submenu around it leaves out can't be clicked; the tooltip names that submenu. With `vis=hidden` none
  can, and the tooltip points to that property.
- The last place can't be taken away: without a `type` the entry would be back on its default places. The tooltip points
  to Only when and Delete.
- Shell only takes plain text for `type`. An expression there is ignored, by the marks too, and the row says so.
- An entry that `menu=` puts in another submenu is limited by where it is written and by where it lands.

### Only when

One field with the `where` expression, a sentence under it, and three quick picks.

- The sentence is in words for the quick picks and a few common functions, else "Shows only when `…` is true". It adds
  what the current situation gives, and which submenu has a condition of its own.
- Quick picks: Several selected (`sel.count>1`), Shift held (`key.shift()`), Has an extension (`sel.file.ext.len>0`).
  Clicking the active one clears the field.
- At the top level Shell shows an entry without `mode` only for one selected thing. So Several selected also sets
  `mode="multiple"` on the entry when its mode, written or not, leaves several out. Clearing the pick clears that too.
- When a submenu around it only shows for one thing, a line says so with the button "Show *submenu* for several too". That
  sets the submenu's `mode`, and its other entries then show for several as well, so it never happens unasked.

## 3. Preview

The whole menu at real size with its open submenus, on the wallpaper or a dark or light backdrop. Above it: File, Folder,
Drive, Desktop, Taskbar, Several selected, Shift held, and the backdrop. They change the same situation as the top bar, as
an unsaved copy: saved situations only change by Save as. Drive is a fixed drive and Desktop its background. Several selected
is off for Desktop and Taskbar, where nothing is selected.

Clicking an entry selects it, with a ring around it, and its details are the same panel as in Menu. If the selected entry
doesn't show in this situation, a line says so and why. Notes about the build, dragging and right-click menus stay.

## 4. The other tabs

All use the same pattern: a list on the left, what is chosen in the middle, its details on the right.

- **Rules:** Rules, Variables and Images with their numbers; the list, each rule by what it does ("Move to Pin/Unpin,
  first"); its form, with the entries it changes now. Those written inside a submenu are in it too, with its name.
- **Theme:** groups, properties with their value, then the value's editor with its explanation, where it is set, Clear and
  where new keys go; beside it the whole menu.
- **Settings:** the same without the menu.
- **Files:** project, folder, file, with On/Off for an import; then its entries (also when nothing imports
  the file), who imports it, whether Shell uses it, Open as text and Format.
- **Text:** files with their number of problems; the editor with its tabs, find bar, line numbers and completion, and the
  problems under it; the form of the entry at the caret with a small picture of its menu.

These open over the current tab, with Back or Esc returning to it:

- **Find**, also Ctrl+Shift+F: the search field and files, the matches, and the entry a match is in.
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
| control line | `#7a848f` | `#8590a0` | sometimes | `#8a5a00` | `#f2c14e` |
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
