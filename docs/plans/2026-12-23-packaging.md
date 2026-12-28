# Packaging: design and plan

> This is a record of the work as it was done. What holds now is in the [status](../status.md).

Approved 2026-12-23. **Goal:** one command builds an installer (MSI) and a portable zip, the way ReasonCraft does.

## Approaches

1. **Adapt ReasonCraft's Windows scripts (chosen):** proven, and both projects stay alike.
2. Portable zip only: little to maintain, but no installer, shortcut or clean updates.
3. Everything, with CI, macOS and Linux: most of it would be unused; Shell is Windows-only and there is no remote.

## Decisions

- `pwsh packaging/windows/package.ps1` writes `nss-editor-<v>-windows-x64.msi` and `…-portable.zip` to `dist/release`.
- x64 and the GNU toolchain only. The exe must need no runtime DLLs outside Windows, open no console, and load DLLs
  from System32 only (Apply starts this same exe as administrator).
- The exe holds no path with the builder's user folder: package builds remap them, and `pe-checks.ps1` refuses leftovers.
- One dual-scope MSI (WiX 5.0.2), per user by default, with ReasonCraft's install policy unchanged but for the names.
- `.nss`: listed under "Open with" and Default apps, never made the default. A `.nss` argument opens its project and
  then the file.
- Licence: MIT OR Apache-2.0, copyright "Extreme-Hunt and NSS Editor contributors". Third-party texts ship too.
- One icon from an SVG master, for the exe, the window and the installer.
- Not now: release workflow, winget, a real install (needs the VM and the user's word).

## Tasks

- [x] App: `--version`, `.nss` argument, System32-only DLLs (tests first)
- [x] Workspace version and licence; `xtask` with `icons`, `notices`, `licence-rtf`
- [x] Icon; exe resources; window icon
- [x] `packaging/windows`: scripts, WiX source, policy, checks; `tests/packaging.rs`
- [x] Build both packages, check them without installing, run the exe from the zip
- [x] `docs/release.md`, README, `docs/todo.md`; full tests, clippy, fmt

## Review focus

- A `.nss` file with no `shell.nss` above it: a clear message, no crash.
- A relative path, a path with spaces or non-ASCII letters, a missing file.
- `--version` with output redirected, and with no console: exits, opens no window.
- A project folder argument keeps working, also one whose name ends in `.nss`.
- An update over, or a second copy beside, an existing install (the policy checks).
