# NSS Editor

A Windows app for editing your [Nilesoft Shell](https://nilesoft.org) right-click menu. Click an item in a live preview
and change it in a form, or show the `.nss` text and edit that. Your comments and spacing stay exactly as you wrote them.

![The editor: a live preview of the menu with its submenus open, the outline on its left, and a form for the selected item on its right](docs/images/editor.png)

## What it does

- **Shows the menu as you edit.** The preview uses your theme, fonts and icons, for a file, a folder, the desktop, the
  taskbar and more. Nothing in it is ever run.
- **Forms instead of syntax.** Set an item's title, icon, command, conditions and placement, and the theme and settings.
  A form shows what is set. **Add property** finds the rest by name or by what it does.
- **Rearranges by dragging.** Move, copy, paste and duplicate entries in the outline; their comments go along.
- **A real text editor**, with Ctrl+E or **Show text**. Highlighting, completion, formatting, and a list of problems with typo suggestions.
- **Keeps your config safe.** Unsaved text survives a crash, and applying a project can be switched back.

### Forms

Look for a property by its name, or by what it does.

![The list of Add property, showing "Run as admin" for the search "admin"](docs/images/add-property.png)

### Theme

Change colours, spacing and fonts and see the menu change. Each value shows which file sets it, and what it overrides.

![The theme form beside the preview, with each value's file and line](docs/images/theme.png)

### Icons

Pick from Shell's own icons and glyphs, a file, an SVG or a colour.

![The image picker, showing the glyphs of Shell's font](docs/images/image-picker.png)

### Search

Find text in the open file (Ctrl+F) or in the whole project (Ctrl+Shift+F).

![Search results for "notepad" below the editor](docs/images/search.png)

## Get started

There is no download yet: [build it](#build) first. You need Windows x64, and Nilesoft Shell to use the result.

1. Start NSS Editor and choose **Open active project** to open the config Shell uses now, or **New project**.
   A project is a folder with a `shell.nss` in it.
2. To try things out safely, use **Project > Copy project** and work in the copy.
3. Click an item in the preview or the outline, change it, and save with Ctrl+S.
4. The status bar says whether your project is **Live**. If it isn't, choose **Project > Apply**. It lists what will
   change, then asks for administrator rights. Once it is live, saving is enough.
5. Ctrl+right-click on the desktop makes Shell load the changes. **Project > Switch back** undoes an Apply.

## How it treats your files

- **The text is the truth.** Forms edit the `.nss` text itself; there is no other copy of your config.
- **The preview reads, never acts.** It looks up real values on your system, such as whether a file exists, but never
  runs a command or changes anything.
- **Apply touches only what the project has.** It points links in Shell's install folder to your project. Other links
  there stay, unless you tick them for removal.
- **Changes from outside are respected.** A file changed by another program is reloaded; if you have unsaved edits in
  it, the editor asks first.
- **You decide when Shell reloads.** After Apply, Ctrl+right-click, or let the editor restart Explorer.
- **The editor's own data stays apart.** Saved scenarios go in `.nss-editor` in the project.
- **Paths in your config stay as written**, also those that point into Shell's install folder.

## Build

You need Rust (`rust-toolchain.toml` picks the GNU toolchain) and `windres` and `ar` from MinGW-w64 on PATH.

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

Some install tests create symlinks, which needs Windows Developer Mode, so they are ignored by default. Run them with:

```
cargo test -p nss-editor --test relink --test install_state --test ui_apply -- --ignored
```

After a crash, look in `%LOCALAPPDATA%\nss-editor`: `crash.log` has the report, `recovery\` the unsaved text.

| Crate | What it does |
|---|---|
| `nss-syntax` | Lexer and lossless parser: every byte is kept |
| `nss-model` | Entries, edits, forms, imports, diagnostics, formatter |
| `nss-eval` | Evaluates expressions for a simulated right-click; never runs or writes anything |
| `nss-preview` | Builds and lays out the menu; plans drag and drop |
| `nss-editor` | The app (egui), and Apply, which links the Shell install to a project |

More: [status and known gaps](docs/todo.md), [design](docs/superpowers/specs/2026-12-07-nss-editor-design.md),
[the `.nss` language](docs/reference/nss-language.md).

## Licence

Copyright (c) 2026 Extreme-Hunt and NSS Editor contributors.
MIT ([LICENSE-MIT](LICENSE-MIT)) or Apache-2.0 ([LICENSE-APACHE](LICENSE-APACHE)), at your option.
[THIRD-PARTY.md](THIRD-PARTY.md) lists what the app contains of others.
NSS Editor is not affiliated with Nilesoft.
