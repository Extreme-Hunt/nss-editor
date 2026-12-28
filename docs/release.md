# Building a release

```powershell
pwsh packaging/windows/package.ps1
```

builds the app and writes to `dist\release` (nothing is installed):

- `nss-editor-<version>-windows-x64.msi`: the installer
- `nss-editor-<version>-windows-x64-portable.zip`: the same app, to unpack anywhere
- `SHA256SUMS.txt`: the SHA-256 of both

Windows x64 only: the project builds with the GNU toolchain for it.

## What you need

- Rust from [rustup](https://rustup.rs), with the toolchain that `rust-toolchain.toml` names. rustup doesn't install it by
  itself, because the name includes the platform:

  ```powershell
  rustup toolchain install (Select-String '^channel = "(.+)"' rust-toolchain.toml).Matches.Groups[1].Value --component clippy,rustfmt
  ```

- MinGW-w64 with its `bin` folder on PATH, for `dlltool` (every build needs it), `windres`, `ar` and `objcopy`. With
  [MSYS2](https://www.msys2.org): `pacman -S mingw-w64-x86_64-gcc`, then add `C:\msys64\mingw64\bin` to PATH.
- PowerShell 7, the .NET SDK 8 and WiX 5.0.2 with two extensions:

  ```powershell
  dotnet tool install --global wix --version 5.0.2
  wix extension add -g WixToolset.UI.wixext/5.0.2 WixToolset.Util.wixext/5.0.2
  ```

  Or `packaging/windows/install-wix.ps1 -ToolPath <folder>`, which checks each download against a pinned hash.
  Stay at 5.0.2: WiX 6 and later come with a maintenance fee.

## Steps for a release

1. Raise the Rust version to the current stable one (`rustup check`), unless that is younger than two weeks and fixes no
   security problem: put it in `rust-toolchain.toml`, the only place that names it, and install it with the command
   above. Dependabot doesn't do this. Do it also when Rust fixes a security problem between two releases.
2. Set `version` under `[workspace.package]` in `Cargo.toml` (`X.Y.Z` or `X.Y.Z-pre`), and run `cargo check` to update
   `Cargo.lock`. The exe, `nss-editor --version`, the installer and the file names all take it from there.
3. After a change in dependencies: `cargo xtask notices` (needs `cargo install cargo-about`), and read what changed.
   `package.ps1` stops when a crate is missing there or isn't used any more.
4. In `CHANGELOG.md`, put the date after the version (`## 0.1.0 (2027-01-31)`), and bring `docs/status.md` up to date.
5. `cargo test --workspace`, merge to `main`, and wait until the tests on GitHub pass.
6. Build from that commit, not from the branch, with nothing changed in the folder:

   ```powershell
   git switch main
   git pull
   git status --short   # says nothing
   pwsh packaging/windows/package.ps1
   ```

7. Run the checks below on those files, and look into the zip: `README.txt` is all that its users get to read. What
   you fix now goes back to step 5.
8. Tag the commit that you built from, which is still the open one:

   ```powershell
   git tag vX.Y.Z
   git push origin vX.Y.Z
   ```

9. Publish. `notes.md` holds the version's part of `CHANGELOG.md`:

   ```powershell
   gh release create vX.Y.Z --verify-tag --prerelease --title "NSS Editor X.Y.Z" --notes-file notes.md `
     dist/release/nss-editor-X.Y.Z-windows-x64.msi `
     dist/release/nss-editor-X.Y.Z-windows-x64-portable.zip `
     dist/release/SHA256SUMS.txt
   ```

   Leave out `--prerelease` when the checks in a VM below are done, or when the owner decides so; the notes then name
   what is untested.
10. Download the files from the release and compare them with `SHA256SUMS.txt`, as the README tells users to.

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
those in a VM. Until then a release is a pre-release, unless the owner decides otherwise (0.1.0).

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
