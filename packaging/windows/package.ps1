# Adapted from ReasonCraft's packaging/windows/package.ps1, itself adapted from WordCraft
# (https://github.com/storytold/wordcraft), used under MIT OR Apache-2.0; changed: x64 with the GNU
# toolchain only, no separate build and signing jobs, no paths of the builder's in the exe.

<#
.SYNOPSIS
  Build and package NSS Editor for Windows x64.

.DESCRIPTION
  Produces, in $env:DIST (default: dist\release):
    nss-editor-<version>-windows-x64.msi            installer (WiX 5), one dual-scope package: for
                                                    the current user by default (no admin rights),
                                                    "Everyone" per machine on request
    nss-editor-<version>-windows-x64-portable.zip   nss-editor.exe, README.txt, licences, notices
    SHA256SUMS.txt                                  the SHA-256 of both, for the releases page

  Installs nothing. The exe is built in target\package, apart from everyday builds, with the paths
  of this machine replaced; pe-checks.ps1 refuses an exe that is not fit to ship. Signing is
  delegated to sign.ps1 (skipped with a warning when no signing secrets are set).

  Environment: NSS_EDITOR_VERSION (default: [workspace.package] version in Cargo.toml), DIST,
  CARGO_BUILD_JOBS (default 4).

  Needs: Rust, dlltool, windres, ar and objcopy from MinGW-w64, the Windows SDK only for signing, and WiX 5.0.2 with
  its UI and Util extensions:
    dotnet tool install --global wix --version 5.0.2
    wix extension add -g WixToolset.UI.wixext/5.0.2 WixToolset.Util.wixext/5.0.2

.EXAMPLE
  pwsh packaging/windows/package.ps1
  pwsh packaging/windows/package.ps1 -SkipBuild     # package the last build again
#>
param([switch] $SkipBuild)
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
. (Join-Path $PSScriptRoot 'pe-checks.ps1')

function Invoke-Native([string] $What, [scriptblock] $Block) {
  Write-Output "==> $What"
  & $Block
  if ($LASTEXITCODE -ne 0) { throw "$What failed with exit code $LASTEXITCODE" }
}

# Before a build of minutes. dlltool is for rustc, windres for the exe's resources.
$missing = @('cargo', 'dlltool', 'windres', 'ar', 'objcopy', 'wix' | Where-Object { -not (Get-Command $_ -ErrorAction SilentlyContinue) })
if ($missing) { throw "Not on PATH: $($missing -join ', '). docs/release.md, 'What you need', says where they come from." }

# The version lives in one place: [workspace.package] version in the root Cargo.toml.
$Version = $env:NSS_EDITOR_VERSION
if (-not $Version) {
  $inPkg = $false
  foreach ($line in Get-Content (Join-Path $Root 'Cargo.toml')) {
    if ($line -match '^\s*\[') { $inPkg = ($line.Trim() -eq '[workspace.package]'); continue }
    if ($inPkg -and $line -match '^\s*version\s*=\s*"([^"]+)"') { $Version = $Matches[1]; break }
  }
}
if (-not $Version) { throw 'could not read [workspace.package] version from Cargo.toml' }
# An MSI version is numeric: a pre-release part is dropped, and pre-releases of one X.Y.Z replace
# each other (AllowSameVersionUpgrades). Windows Installer cannot compare numbers beyond these.
$MsiVersion = ($Version -split '-')[0]
if ($MsiVersion -notmatch '^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$') {
  throw "Version '$Version' is not X.Y.Z or X.Y.Z-pre."
}
if ([long]$Matches[1] -gt 255 -or [long]$Matches[2] -gt 255 -or [long]$Matches[3] -gt 65535) {
  throw "Version '$Version' does not fit an MSI ProductVersion (major and minor at most 255, patch at most 65535)."
}

$Dist = if ($env:DIST) { $env:DIST } else { Join-Path $Root 'dist\release' }
New-Item -ItemType Directory -Force -Path $Dist | Out-Null
$Dist = (Resolve-Path $Dist).Path
$TargetDir = Join-Path $Root 'target\package'
if (-not $env:CARGO_BUILD_JOBS) { $env:CARGO_BUILD_JOBS = '4' }

Write-Output "NSS Editor $Version for Windows x64"
Push-Location $Root
try {
  # First, since it is quick: the licence texts are for the versions that ship.
  Invoke-Native 'cargo xtask check-notices' { cargo xtask check-notices }
  $LicenseRtf = Join-Path $TargetDir 'licence.rtf'
  $Exe = Join-Path $TargetDir 'nss-editor.exe'
  if (-not $SkipBuild) {
    # Panic messages name source files by full path, which would put the builder's user name in the
    # exe. The last match wins, so the most general comes first. Given with --config, which adds to
    # the flags in .cargo/config.toml; RUSTFLAGS would replace them.
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
    $flags = @(@($HOME, 'home'), @($cargoHome, 'cargo'), @($Root, 'nss-editor') |
      ForEach-Object { "'--remap-path-prefix=$($_[0])=$($_[1])'" }) -join ', '
    Invoke-Native 'cargo build' {
      cargo build --release --locked -p nss-editor --target-dir $TargetDir `
        --config "target.x86_64-pc-windows-gnu.rustflags=[$flags]"
    }
    # The import libraries' symbols are named after the build folder's path. Only those go: the
    # others give a crash report its function names.
    Invoke-Native 'objcopy' {
      objcopy --wildcard --strip-symbol '*_dll_imports_lib*' (Join-Path $TargetDir 'release\nss-editor.exe') $Exe
    }
    # The installer's licence page, from LICENSE-MIT and LICENSE-APACHE, so it never drifts.
    Invoke-Native 'cargo xtask licence-rtf' { cargo xtask licence-rtf $LicenseRtf }
  }
  foreach ($file in $Exe, $LicenseRtf) {
    if (-not (Test-Path -LiteralPath $file)) { throw "Missing ${file}: run without -SkipBuild first." }
  }
  Assert-ReleaseExe $Exe 'x64'

  # What both packages hold: the exe, and beside it the licences and notices.
  $Work = Join-Path $TargetDir 'windows'
  Remove-Item -Recurse -Force $Work -ErrorAction SilentlyContinue
  $Notices = Join-Path $Work 'notices'
  New-Item -ItemType Directory -Force -Path $Notices | Out-Null
  Copy-Item -LiteralPath $Exe $Work
  & (Join-Path $PSScriptRoot 'sign.ps1') (Join-Path $Work 'nss-editor.exe')
  Copy-Item -LiteralPath 'LICENSE-MIT', 'LICENSE-APACHE', 'THIRD-PARTY.md' $Notices
  Copy-Item -Recurse -LiteralPath 'crates\nss-editor\assets\licences' $Notices
  # The standard library's notices come with the toolchain that built it.
  $std = Join-Path (rustc --print sysroot) 'share\doc\rust\COPYRIGHT-library.html'
  Copy-Item -LiteralPath $std (Join-Path $Notices 'licences\rust-standard-library.html')

  # ---- installer -------------------------------------------------------------------------------
  $Msi = Join-Path $Dist "nss-editor-$Version-windows-x64.msi"
  Invoke-Native 'wix build' {
    wix build (Join-Path $PSScriptRoot 'nss-editor.wxs') -arch x64 `
      -ext WixToolset.UI.wixext -ext WixToolset.Util.wixext `
      -d "Version=$MsiVersion" -d "BinDir=$Work" -d "IconPath=$(Join-Path $Root 'crates\nss-editor\assets\icon.ico')" `
      -d "LicenseRtf=$LicenseRtf" -d "AppNoticesDir=$Notices" -pdbtype none `
      -o $Msi
  }
  # Read-only checks of the compiled MSI, before it is signed. Nothing is installed.
  $shell = (Get-Process -Id $PID).Path
  foreach ($check in 'check-install-policy.ps1', 'check-licence-page.ps1') {
    Invoke-Native $check { & $shell -NoProfile -ExecutionPolicy Bypass -File (Join-Path $PSScriptRoot $check) -MsiPath $Msi }
  }
  & (Join-Path $PSScriptRoot 'sign.ps1') $Msi

  # ---- portable zip ----------------------------------------------------------------------------
  $Portable = Join-Path $Work "nss-editor-$Version-windows-x64-portable"
  New-Item -ItemType Directory -Force -Path $Portable | Out-Null
  Copy-Item (Join-Path $Work 'nss-editor.exe'), (Join-Path $PSScriptRoot 'README.txt') $Portable
  Copy-Item -Recurse (Join-Path $Notices '*') $Portable
  $Zip = Join-Path $Dist "nss-editor-$Version-windows-x64-portable.zip"
  Remove-Item -Force $Zip -ErrorAction SilentlyContinue
  Compress-Archive -Path $Portable -DestinationPath $Zip
  # In the form that sha256sum -c reads, which takes a CR as part of the name.
  $sums = Get-FileHash -Algorithm SHA256 -LiteralPath $Msi, $Zip |
    ForEach-Object { "$($_.Hash.ToLowerInvariant())  $(Split-Path -Leaf $_.Path)" }
  Set-Content -LiteralPath (Join-Path $Dist 'SHA256SUMS.txt') -NoNewline -Value "$($sums -join "`n")`n"
  Get-Item $Msi, $Zip | Format-Table Name, Length
} finally {
  Pop-Location
}
