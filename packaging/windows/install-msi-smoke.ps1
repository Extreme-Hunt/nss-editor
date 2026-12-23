# From ReasonCraft's packaging/windows/install-msi-smoke.ps1; changed: the names, and it always needs
# -AllowInstall.

<#
.SYNOPSIS
  Install an MSI for the current user, run the installed exe and uninstall it again.
.DESCRIPTION
  Installs the MSI silently in its default scope, checks that nss-editor.exe landed in
  %LOCALAPPDATA%\Programs\NSS Editor, runs it with --version, uninstalls the MSI and checks that the
  folder is gone. A failure anywhere still uninstalls.

  It changes the machine it runs on (the user's registry, Start menu and Programs folder), so it
  needs -AllowInstall, on a machine meant for it, and never runs over an existing per-user copy.
.EXAMPLE
  pwsh packaging/windows/install-msi-smoke.ps1 -Msi nss-editor-0.1.0-windows-x64.msi -Version 0.1.0 -AllowInstall
#>
param(
  [Parameter(Mandatory = $true)] [string] $Msi,
  [Parameter(Mandatory = $true)] [string] $Version,
  # Yes, install here: this is a machine meant for it (a test VM).
  [switch] $AllowInstall
)
$ErrorActionPreference = 'Stop'

if (-not $AllowInstall) {
  throw 'This check installs and uninstalls NSS Editor for the current user: run it with -AllowInstall, on a machine meant for it (a test VM).'
}
$Msi = (Resolve-Path -LiteralPath $Msi).Path
$name = Split-Path -Leaf $Msi
$folder = Join-Path $env:LOCALAPPDATA 'Programs\NSS Editor'
$exe = Join-Path $folder 'nss-editor.exe'
if (Test-Path -LiteralPath $folder) {
  throw "$folder exists already: this check must not install over (or then remove) a copy of NSS Editor."
}

$work = Join-Path ([IO.Path]::GetTempPath()) "nss-editor-msi-$([Guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Path $work | Out-Null

# Runs msiexec with a verbose log and a time limit; 3010 and 1641 (a restart wanted) count as done.
function Invoke-Msiexec([string] $What, [string] $Arguments) {
  $log = Join-Path $work "$What.log"
  $process = Start-Process -FilePath 'msiexec.exe' -ArgumentList "$Arguments /qn /norestart /l*v `"$log`"" -PassThru
  $null = $process.Handle
  if (-not $process.WaitForExit(300000)) {
    $process.Kill()
    throw "msiexec ($What) did not finish within five minutes."
  }
  if ($process.ExitCode -notin 0, 1641, 3010) {
    if (Test-Path -LiteralPath $log) { Get-Content -LiteralPath $log -Tail 60 | Write-Output }
    throw "msiexec ($What) exited $($process.ExitCode)."
  }
}

$installed = $false
try {
  # The MSI's own default scope is per user (ALLUSERS=2 with MSIINSTALLPERUSER=1); said again here.
  # Set first: an install stopped half-way is uninstalled too.
  $installed = $true
  Invoke-Msiexec 'install' "/i `"$Msi`" ALLUSERS=2 MSIINSTALLPERUSER=1"
  if (-not (Test-Path -LiteralPath $exe)) { throw "The per-user install did not put nss-editor.exe in $folder." }

  $out = Join-Path $work 'stdout.txt'
  $err = Join-Path $work 'stderr.txt'
  $process = Start-Process -FilePath $exe -ArgumentList '--version' -PassThru -NoNewWindow `
    -RedirectStandardOutput $out -RedirectStandardError $err
  # Holding the handle keeps the exit code readable after WaitForExit with a time limit.
  $null = $process.Handle
  if (-not $process.WaitForExit(60000)) {
    $process.Kill()
    throw 'The installed nss-editor.exe --version did not exit within a minute (it opened the window?).'
  }
  $line = "$(Get-Content -Raw -LiteralPath $out)".Trim()
  if ($process.ExitCode -ne 0) { throw "The installed nss-editor.exe --version exited $($process.ExitCode): $line $(Get-Content -Raw -LiteralPath $err)" }
  if ($line -ne "NSS Editor $Version") { throw "The installed nss-editor.exe --version printed '$line', expected 'NSS Editor $Version'." }

  Invoke-Msiexec 'uninstall' "/x `"$Msi`""
  $installed = $false
  if (Test-Path -LiteralPath $folder) { throw "Uninstalling left $folder behind." }
  Write-Output "PASS ${name}: $line (installed, ran, uninstalled)"
} finally {
  if ($installed) {
    try { Invoke-Msiexec 'uninstall-after-failure' "/x `"$Msi`"" }
    catch { Write-Warning "Uninstalling after the failure failed too: $($_.Exception.Message)" }
  }
  Remove-Item -Recurse -Force -LiteralPath $work -ErrorAction SilentlyContinue
}
