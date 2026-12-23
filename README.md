# NSS Editor

A Windows desktop app for editing [Nilesoft Shell](https://nilesoft.org) context-menu configs (`.nss` files): click an
item in a live preview of the menu and change it through a form, or edit the text beside it. Comments, spacing and
everything the forms don't touch stay exactly as written.

## Run

```
cargo run --release -p nss-editor -- <project folder>
```

A project is a folder with a `shell.nss` at its root; a `.nss` file in one opens the project and then the file. Without a folder, the start screen offers your recent projects and the active one.
The toolchain is pinned in `rust-toolchain.toml` (GNU, not MSVC); `.cargo/config.toml` explains the linker setup.
The build also needs `windres` and `ar` from MinGW-w64 on PATH, for the exe's icon.

## Package

```
pwsh packaging/windows/package.ps1
```

writes the installer (MSI) and a portable zip to `dist\release`. [docs/release.md](docs/release.md) has the details.

## Check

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

## Layout

| Crate | What it does |
|---|---|
| `nss-syntax` | Lexer and lossless parser: every byte is kept |
| `nss-model` | Entries, edits, forms, imports, diagnostics, formatter |
| `nss-eval` | Evaluates expressions for a simulated right-click; never runs or writes anything |
| `nss-preview` | Builds and lays out the menu; plans drag and drop |
| `nss-editor` | The app (egui), and Apply, which links the Shell install to a project |

## More

- [Status, how each feature works, and known gaps](docs/todo.md)
- [Design](docs/superpowers/specs/2026-12-07-nss-editor-design.md)
- [The `.nss` language](docs/reference/nss-language.md)
- [Building a release](docs/release.md)

## Licence

Copyright (c) 2026 Extreme-Hunt and NSS Editor contributors.
MIT ([LICENSE-MIT](LICENSE-MIT)) or Apache-2.0 ([LICENSE-APACHE](LICENSE-APACHE)), at your option.
[THIRD-PARTY.md](THIRD-PARTY.md) lists what the app contains of others.
