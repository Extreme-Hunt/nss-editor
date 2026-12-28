# NSS Editor

A Windows app for editing your [Nilesoft Shell](https://nilesoft.org) right-click menu. Click your way through the menu,
select an entry and change it in a form, or edit the `.nss` text. Your comments and spacing stay exactly as you wrote them.

![The Menu tab: a column for the right-click menu, one for the submenu "Develop" and one for "git" in it, and the form of the selected item "commit" on the right](docs/images/menu.png)

## What it does

- **Shows the menu in columns.** Your entries and the usual ones of Windows, in the order they show. Entries that other
  programs add can be missing. What is hidden is there too, marked "Not shown", and a half circle marks what only shows
  under a condition.
- **Forms instead of syntax.** Set an entry's title, icon and command, the places it shows on and when. **Add property**
  finds the rest by name or by what it does.
- **Changes Windows' entries too.** Hide, rename or move them; the editor writes the rule.
- **Rearranges by dragging.** Move, copy, paste and duplicate entries; their comments go along.
- **Previews what you edit**, with your theme, fonts and icons. Nothing in the menu is ever run.
- **Keeps your config safe.** Unsaved text survives a crash, and applying a project can be switched back.
- **Light or dark**, as Windows is or as you choose, and usable without a mouse.

Ctrl+1 to Ctrl+7 open the tabs: **Menu**, **Preview**, **Rules**, **Theme**, **Settings**, **Files** and **Text**.

### Windows' entries

Select one to hide it, rename it or move it to another place or submenu. **Rules** lists every rule by what it does,
with your variables and images.

![The form of Windows' own entry "Copy", with Hide it, Rename it and Move it, and the submenu and place to move it to](docs/images/windows.png)

### Preview and situation

The menu as Shell would draw it for a file, a folder, a drive, the desktop or the taskbar. **Right-click on** in the top
bar sets what is right-clicked everywhere in the editor: also how many are selected, which keys are held and the version
of Windows. You can save such a situation under a name.

![The Preview tab: the menu with the submenus Develop and git open and "commit" outlined, beside its form](docs/images/preview.png)

### Theme

Change colours, spacing and fonts and see the menu change. Each value shows which file sets it, and what it overrides.
**Settings** has the same for Shell's settings.

![The Theme tab in the dark look: the groups, the properties of an item, the color of its text with the file and line that set it, and the menu](docs/images/theme.png)

### Icons

Pick from Shell's own icons and glyphs, a file, an SVG or a colour.

![The page for an icon, showing the glyphs of Windows' icon font, the chosen one in the menu, and the text it is written as](docs/images/icons.png)

### Text and files

A real text editor (Ctrl+E): highlighting, completion, formatting, and a list of problems with typo suggestions. The form
follows the cursor. Tab indents, so Esc leaves the editor for the rest of the window. **Files** shows which files Shell
reads, and turns an import on or off.

![The Text tab: the project's files, develop.nss in the editor with the cursor at "commit", and the menu and form of that item](docs/images/text.png)

### Find

Find text in the open file (Ctrl+F) or in the whole project (Ctrl+Shift+F).

![The Find page: five matches for "notepad", and the item the first one is in](docs/images/find.png)

## Get started

You need Windows 10 (1809 or later) or 11, x64, and Nilesoft Shell to use the result. Download one of these from the
[releases page](https://github.com/Extreme-Hunt/nss-editor/releases), or [build it](#build):

- `nss-editor-<version>-windows-x64.msi` installs the app, for you alone or for everyone.
- `nss-editor-<version>-windows-x64-portable.zip` is the same app to unpack anywhere, without installing.

The files are not signed, so Windows SmartScreen warns when you start them: **More info > Run anyway**. Smart App
Control, which can be on in Windows 11, blocks unsigned apps without such a way on: there the app can't run until it is
signed. Check first that
the file is the published one. This prints its SHA-256, which must be in `SHA256SUMS.txt` on the releases page, where it
is in small letters:

```powershell
Get-FileHash .\nss-editor-<version>-windows-x64.msi
```

Then:

1. Start NSS Editor and open a project, which is a folder with a `shell.nss` in it:
   - **Start from Shell's current menu…** copies the menu you have now into a new folder. Shell keeps its own files until
     you choose Apply.
   - **Active project** is there when Shell already uses a project of yours.
   - **New project…** starts with an empty folder. It also works without Shell; to use the result, install Shell, or
     choose its folder in **More > Shell > Install folder…**.
2. To try things out safely, use **More > File > Copy project** and work in the copy.
3. Select an entry in the columns, change it, and save with Ctrl+S, or all files with Ctrl+Shift+S.
4. The top bar says whether your project is **Live**. If it isn't, choose **Apply**. It lists what will
   change, then asks for administrator rights. Once it is live, saving is enough.
5. Ctrl+right-click on the desktop makes Shell load the changes. **More > Shell > Switch back** undoes an Apply.

## How it treats your files

- **The text is the truth.** Forms edit the `.nss` text itself; there is no other copy of your config.
- **The preview reads, never acts.** It looks up real values on your system, such as whether a file exists, but never
  runs a command or changes anything.
- **Apply touches only what the project has.** It points links in Shell's install folder to your project. Other links
  there stay, unless you tick them for removal.
- **Changes from outside are respected.** A file changed by another program is reloaded; if you have unsaved edits in
  it, the editor asks first.
- **You decide when Shell reloads.** After Apply, Ctrl+right-click, or let the editor restart Explorer.
- **The editor's own data stays apart.** Saved situations go in `.nss-editor` in the project.
- **Paths in your config stay as written**, also those that point into Shell's install folder.

## Problems

**More > Report a problem** opens the [issues page](https://github.com/Extreme-Hunt/nss-editor/issues) in your browser;
the app sends nothing by itself. Say what you did, what happened and the version, which is at the end of **More**. Your
config and the logs can hold private paths and names: read them before you add them.

The app keeps its own data in two folders. `%LOCALAPPDATA%\nss-editor` has:

- `crash.log`: the report of a crash; add it to yours.
- `recovery\`: text that wasn't saved yet. Without it, the app can't offer that text after a crash.
- `backups\`: the real files and folders that Apply moved out of Shell's install folder, such as the config you had
  before. **Switch back** can put them back. Delete one only when you will never want that config again.
- `link-history.json`: what Shell's install folder pointed to before each Apply, with the paths of your projects. Without
  it, **Switch back** has nothing to go back to.

`%APPDATA%\nss-editor` has:

- `settings.json`: your settings. Without it, the app starts with the defaults.
- `recent.json`: the paths of the projects you opened last. Without it, that list is empty.

## Build

You need [Rust](https://rustup.rs) and MinGW-w64, with its `bin` folder on PATH: every build uses its `dlltool`,
`windres` and `ar`. [MSYS2](https://www.msys2.org) has it: `pacman -S mingw-w64-x86_64-gcc`, then add
`C:\msys64\mingw64\bin` to PATH.

First install the toolchain that `rust-toolchain.toml` names, in PowerShell in this folder. rustup doesn't do it by
itself, because the name includes the platform:

```powershell
rustup toolchain install (Select-String '^channel = "(.+)"' rust-toolchain.toml).Matches.Groups[1].Value --component clippy,rustfmt
```

Then:

```
cargo run --release -p nss-editor -- <project folder or .nss file>
```

For an installer (MSI) and a portable zip, see [Building a release](docs/release.md).

## Develop

Every change is tested on GitHub (`.github/workflows/ci.yml`). Small updates of the libraries come from Dependabot each
month and merge by themselves once the tests pass.

```
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all --check
```

Some tests create symlinks, which needs Windows Developer Mode, so they are ignored by default; GitHub runs them. Run
them with:

```
cargo test -p nss-model -p nss-editor --test project --test workspace --test projects --test links --test relink --test install_state --test ui_apply -- --ignored --skip real_install_detected
```


| Crate | What it does |
|---|---|
| `nss-syntax` | Lexer and lossless parser: every byte is kept |
| `nss-model` | Entries, edits, forms, imports, diagnostics, formatter |
| `nss-eval` | Evaluates expressions for a simulated right-click; never runs or writes anything |
| `nss-preview` | Builds and lays out the menu; plans drag and drop |
| `nss-editor` | The app (egui), and Apply, which links the Shell install to a project |

More: [status and known gaps](docs/status.md), [what's new](CHANGELOG.md),
[design](docs/superpowers/specs/2026-12-27-columns-design.md), [the `.nss` language](docs/reference/nss-language.md).

## Licence

Copyright (c) 2026 Extreme-Hunt and NSS Editor contributors.
MIT ([LICENSE-MIT](LICENSE-MIT)) or Apache-2.0 ([LICENSE-APACHE](LICENSE-APACHE)), at your option.
[THIRD-PARTY.md](THIRD-PARTY.md) lists what the app contains of others.
NSS Editor is not affiliated with Nilesoft.
