# From ReasonCraft's packaging/windows/run-from-zip.ps1; changed: the names.

<#
.SYNOPSIS
  Run the exe of the portable zip as users get it: `nss-editor.exe --version` must print the version.
.DESCRIPTION
  Unpacks the zip into a temporary folder and runs the exe with its output redirected to a file (a
  window exe has no console), with a time limit, should it ever open its window instead.
.EXAMPLE
  pwsh packaging/windows/run-from-zip.ps1 -Zip dist/release/nss-editor-0.1.0-windows-x64-portable.zip -Version 0.1.0
#>
param(
  [Parameter(Mandatory = $true)] [string] $Zip,
  [Parameter(Mandatory = $true)] [string] $Version
)
$ErrorActionPreference = 'Stop'

$work = Join-Path ([IO.Path]::GetTempPath()) "nss-editor-run-$([Guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Path $work | Out-Null
try {
  Expand-Archive -LiteralPath $Zip -DestinationPath $work
  $exe = @(Get-ChildItem -LiteralPath $work -Recurse -Filter nss-editor.exe)
  if ($exe.Count -ne 1) { throw "Expected one nss-editor.exe in $Zip, found $($exe.Count)." }
  $out = Join-Path $work 'stdout.txt'
  $err = Join-Path $work 'stderr.txt'
  $process = Start-Process -FilePath $exe[0].FullName -ArgumentList '--version' -PassThru -NoNewWindow `
    -RedirectStandardOutput $out -RedirectStandardError $err
  # Holding the handle keeps the exit code readable after WaitForExit with a time limit.
  $null = $process.Handle
  if (-not $process.WaitForExit(60000)) {
    $process.Kill()
    throw 'nss-editor.exe --version did not exit within a minute (it opened the window?).'
  }
  $line = "$(Get-Content -Raw -LiteralPath $out)".Trim()
  if ($process.ExitCode -ne 0) { throw "nss-editor.exe --version exited $($process.ExitCode): $line $(Get-Content -Raw -LiteralPath $err)" }
  if ($line -ne "NSS Editor $Version") { throw "nss-editor.exe --version printed '$line', expected 'NSS Editor $Version'." }
  Write-Output "PASS $(Split-Path -Leaf $Zip): $line"
} finally {
  Remove-Item -Recurse -Force -LiteralPath $work -ErrorAction SilentlyContinue
}
