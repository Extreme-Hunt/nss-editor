# Building a release

```powershell
pwsh packaging/windows/package.ps1
```

builds the app and writes to `dist\release` (nothing is installed):

- `nss-editor-<version>-windows-x64.msi`: the installer
- `nss-editor-<version>-windows-x64-portable.zip`: the same app, to unpack anywhere

Windows x64 only: Nilesoft Shell exists only there, and the project builds with the GNU toolchain.

## What you need

- Rust; `rust-toolchain.toml` pins the toolchain.
- `windres`, `ar` and `objcopy` from MinGW-w64 on PATH.
- PowerShell 7, the .NET SDK 8 and WiX 5.0.2 with two extensions:

  ```powershell
  dotnet tool install --global wix --version 5.0.2
  wix extension add -g WixToolset.UI.wixext/5.0.2 WixToolset.Util.wixext/5.0.2
  ```

  Or `packaging/windows/install-wix.ps1 -ToolPath <folder>`, which checks each download against a pinned hash.
  Stay at 5.0.2: WiX 6 and later come with a maintenance fee.

## Steps for a release

1. Set `version` under `[workspace.package]` in `Cargo.toml` (`X.Y.Z` or `X.Y.Z-pre`), and run `cargo check` to update
   `Cargo.lock`. The exe, `nss-editor --version`, the installer and the file names all take it from there.
2. After a change in dependencies: `cargo xtask notices` (needs `cargo install cargo-about`), and read what changed.
   `package.ps1` stops when you forgot.
3. `cargo test --workspace`, then `pwsh packaging/windows/package.ps1`.
4. Run the checks below.

## Checks

`package.ps1` stops when the exe needs a DLL Windows does not have, opens a console, loads DLLs from anywhere but
System32, or contains the builder's user folder; and when the MSI breaks its install policy or lacks its licence page.

| Script in `packaging/windows` | Checks | Installs? |
|---|---|---|
| `run-from-zip.ps1 -Zip <zip> -Version <v>` | The exe in the zip runs and prints its version | No |
| `test-install-policy.ps1 -OutputDirectory target\policy` | The installer's source, with Windows Installer's own validation | No |
| `test-packaging-script.ps1` | The checks above refuse what they should; impossible versions are refused | No |
| `install-msi-smoke.ps1 -Msi <msi> -Version <v> -AllowInstall` | Install, run and uninstall for the current user | **Yes**: use a test VM |

Not covered by a script: an update over an older version, an install for everyone, and "Open with" in Explorer. Try
those in a VM before the first public release.

## The installer

- Installs for the current user by default, without administrator rights, in `%LOCALAPPDATA%\Programs\NSS Editor`;
  "Everyone" (or `ALLUSERS=1`) installs in `Program Files\NSS Editor`.
- An update stays in the scope and folder of the existing copy. A second copy in the other scope is refused.
- Adds a Start menu shortcut, and lists the app under "Open with" and Default apps for `.nss`. It does not change what
  opens `.nss` files.
- `msiexec /i <msi> /qn` installs silently; `/x` uninstalls. Settings, recovery copies and projects are left alone.
- The UpgradeCode and component GUIDs in `install-policy.json` never change: updates are found by them.

## Signing

Without a certificate the files are unsigned, and Windows SmartScreen warns about downloads of them. `sign.ps1` signs
when `WINDOWS_CERTIFICATE` (a base64 `.pfx`) or the six `AZURE_*` settings of Azure Trusted Signing are set.

## The icon

Edit `crates/nss-editor/assets/icon.svg`, then run `cargo xtask icons`.
