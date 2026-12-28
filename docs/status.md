# Status and known gaps

NSS Editor 0.1.0 is the first version. What it does is in the [README](../README.md). It is covered by automatic
tests, with a made-up Shell install where one is needed.

## Never tried on a real machine

- The file dialogs of Windows that the new window opens: **Open folder…**, **Export to zip…** and **Browse** for an icon.
  Tests answer in their place.
- A real **Apply**, **Switch back** or restart of Explorer. Tests run them on folders that stand in for the install.
- The installer: install, update, uninstall, and "Open with" in Explorer. The file itself passes Windows Installer's
  checks.
- The preview against menus made for comparing it with Shell (`tools/shell-check`). Three real Windows 11 menus were
  compared. Where Shell's documentation says nothing, such as the place of entries without `pos`, the preview follows
  those and Shell's source.
- A screen reader and an input method (IME). The names and roles that a screen reader gets are tested.

## Limits

- **Windows 10 (1809 or later) or 11, x64 only**, and the interface is in **English** only.
- **Not signed:** Windows SmartScreen warns about a downloaded copy, and Smart App Control, where it is on, blocks the app
  without a way on.
- **UTF-8 and UTF-16LE**, which Shell's own files use, are read and written back as they were. A UTF-16BE file is
  refused with a message.
- **Right-to-left text**: each word reads right, but in a line that also has left-to-right text the words stand in the
  order of the file, and the caret moves in that order. The line under an access key can be off in such a title.
- **Windows' contrast themes** are not followed: the app keeps its own light and dark colors, whose contrast is tested.
- **Links to other computers** in a project are not followed, except on the share the project itself is on, and Apply
  leaves them out.
- **SVG icons** are drawn by a second NSS Editor process with at most 512 MB of memory and 3 seconds for each, so the
  Task Manager can list two. An icon that needs more is not drawn.
- The preview is close to Shell's menu, not the same to the pixel. It takes Shell for version 1.9.18.

## Starting from the menu Shell shows

- **Start from Shell's current menu…** copies the config from Shell's install folder: `shell.nss`, and the folders,
  `.nss` files, pictures and scripts beside it. Shell's own program files are left out; a note names what was. The
  install is only read. Files elsewhere that the config names by their whole path stay where they are.
- When the registry's `config` value names another file, that one is copied as `shell.nss`, with only the files
  that its imports, images and commands name by a relative path, and not the rest of its folder. Others it needs may be
  missing in the copy: a path that is put together when Shell runs it, a file named inside another text such as `args`,
  a file that a script needs. It is refused when it needs a file outside its folder, or, under another name, when it
  imports itself or a `shell.nss`. Shell goes on reading the file the registry names, whatever Apply does.
- When a project is linked already, open that one: it is the **Active project**.
- Without Shell you can make a project and see its menu. To use it, install Shell, or choose its folder in
  **More > Shell > Install folder…**.

## Folders that are renamed

- When the project's folder, or one that a link in it leads to, is renamed or moved, its files stay open, the window
  says so, and Save is refused until the folder is back. Without another change this is noticed when the window gets
  the focus.
- When only a file is a link and the folder of its target is renamed, the file is closed if it has no unsaved changes,
  until the target is back.
- When a folder in the project is renamed, its files go along. One with unsaved changes asks first.

## Known gaps

- Entries that other programs add to the menu can be missing.
- On a slow network drive, reading a file, saving, and taking in up to 20 files changed by other programs can hold the
  window for as long as the drive takes. Opening, copying and searching a project for changes run beside it.
- Apply refuses a project on the letter of a network drive, which the administrator doesn't see. Open it by its
  `\\server\share` path.
- Imports outside the project folder, or of files that are not `.nss`, are reported but not opened.
- An entry dragged in the preview is only checked for the situation that shows.
- Hiding one of Windows' entries is refused when that would shift another one; the message names it.
- Pasting an entry does not rename what it refers to when a variable or image in it gets a new name.
- Saving replaces a file: its own permissions, alternate streams and hard links are not kept.
- Signing out of Windows with unsaved changes asks nothing; the next start offers the recovery copy.
- Three fields of the colour picker have no name for a screen reader; the numbers beside them do the same.
