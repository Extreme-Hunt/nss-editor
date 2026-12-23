# After ReasonCraft's packaging/windows/test-packaging-script.ps1, with what applies here.

<#
.SYNOPSIS
  Check that the packaging refuses what it should. Installs nothing.
.DESCRIPTION
  The PE checks pass the packaged exe and refuse altered copies of it, sign.ps1 without secrets
  leaves a file unsigned, and package.ps1 refuses versions an MSI cannot hold before it builds.
  Needs a build by package.ps1.
#>
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$Root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$Exe = Join-Path $Root 'target\package\nss-editor.exe'
if (-not (Test-Path -LiteralPath $Exe)) { throw "Missing ${Exe}: run package.ps1 first." }
$Shell = (Get-Process -Id $PID).Path
$Work = Join-Path $Root 'target\packaging-script-test'
Remove-Item -Recurse -Force $Work -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $Work | Out-Null
. (Join-Path $PSScriptRoot 'pe-checks.ps1')

Assert-ReleaseExe $Exe 'x64'

# A copy of the exe with $Change made to its bytes is refused, for the reason given.
function Assert-Refused([string] $What, [string] $Pattern, [scriptblock] $Change, [string] $Arch = 'x64') {
  $layout = Get-PeLayout $Exe
  & $Change $layout
  $copy = Join-Path $Work 'altered.exe'
  [IO.File]::WriteAllBytes($copy, $layout.Bytes)
  try { Assert-ReleaseExe $copy $Arch | Out-Null } catch {
    if ($_.Exception.Message -match $Pattern) { Write-Output "PASS refused: $What"; return }
    throw "$What was refused with '$($_.Exception.Message)', expected '$Pattern'."
  }
  throw "$What was not refused."
}
function Set-Text($Layout, [int64] $At, [string] $Text) {
  $bytes = [Text.Encoding]::ASCII.GetBytes($Text)
  [Array]::Copy($bytes, 0, $Layout.Bytes, $At, $bytes.Length)
}
Assert-Refused 'an exe for another machine' 'machine' { } 'arm64'
Assert-Refused 'a console exe' 'subsystem' {
  param($l) $l.Bytes[[BitConverter]::ToInt32($l.Bytes, 0x3C) + 0x5C] = 3
}
Assert-Refused 'an exe that loads DLLs from its own folder' 'DependentLoadFlags' {
  param($l) $at = ConvertTo-PeOffset $l ([BitConverter]::ToUInt32($l.Bytes, $l.Directories + 80))
  $l.Bytes[$at + 0x4E] = 0; $l.Bytes[$at + 0x4F] = 0
}
Assert-Refused 'an exe that needs a DLL Windows does not have' 'nosuch' {
  param($l) $at = ConvertTo-PeOffset $l ([BitConverter]::ToUInt32($l.Bytes, $l.Directories + 8))
  Set-Text $l (ConvertTo-PeOffset $l ([BitConverter]::ToUInt32($l.Bytes, $at + 12))) 'nosuch'
}
foreach ($slash in '\', '/', '_') {
  Assert-Refused "the user's folder, written with $slash" 'user folder' {
    param($l) Set-Text $l ($l.Bytes.Length - 200) "C:${slash}Users${slash}$(Split-Path -Leaf $HOME)${slash}x"
  }
}

$names = 'WINDOWS_CERTIFICATE', 'WINDOWS_CERTIFICATE_PASSWORD', 'AZURE_TENANT_ID', 'NSS_EDITOR_REFUSE_PARTIAL_SIGNING', 'NSS_EDITOR_VERSION', 'DIST'
$saved = @{}
foreach ($name in $names) { $saved[$name] = [Environment]::GetEnvironmentVariable($name); [Environment]::SetEnvironmentVariable($name, $null) }
try {
  $copy = Join-Path $Work 'unsigned.exe'
  Copy-Item -LiteralPath $Exe $copy
  $out = & $Shell -NoProfile -File (Join-Path $PSScriptRoot 'sign.ps1') $copy 2>&1 | Out-String
  if ($LASTEXITCODE -ne 0 -or $out -notmatch 'leaving unsigned') { throw "sign.ps1 without secrets: $out" }
  Write-Output 'PASS no secrets: unsigned, with a warning'
  $env:AZURE_TENANT_ID = 'secret-value'; $env:NSS_EDITOR_REFUSE_PARTIAL_SIGNING = '1'
  $out = & $Shell -NoProfile -File (Join-Path $PSScriptRoot 'sign.ps1') $copy 2>&1 | Out-String
  if ($LASTEXITCODE -eq 0 -or $out -match 'secret-value') { throw "sign.ps1 with some secrets: $out" }
  Write-Output 'PASS some secrets: refused, and none printed'

  $env:DIST = Join-Path $Work 'dist'
  foreach ($bad in '256.0.0', '1.256.0', '1.2.65536', '1.2', '01.2.3') {
    $env:NSS_EDITOR_VERSION = $bad
    $out = & $Shell -NoProfile -File (Join-Path $PSScriptRoot 'package.ps1') -SkipBuild 2>&1 | Out-String
    if ($LASTEXITCODE -eq 0 -or $out -notmatch 'Version') { throw "package.ps1 accepted version ${bad}: $out" }
    if (Test-Path -LiteralPath $env:DIST) { throw "package.ps1 wrote files for version $bad." }
  }
  Write-Output 'PASS versions an MSI cannot hold are refused'
} finally {
  foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $saved[$name]) }
  Remove-Item -Recurse -Force $Work -ErrorAction SilentlyContinue
}
