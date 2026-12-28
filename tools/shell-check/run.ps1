<#
.SYNOPSIS
  Show small test menus in the real Nilesoft Shell and photograph them. Only for a virtual machine.
.DESCRIPTION
  For each folder in cases\: puts its shell.nss in the Shell install, restarts Explorer, right-clicks
  a test file or folder, two files or the desktop and saves pictures of the menu. Shell's own shell.nss is put back afterwards,
  also after an error. The pictures and report.json end up in shell-check-results.zip on the desktop.
  With -Installer it only tries NSS Editor's MSI.
.EXAMPLE
  powershell -ExecutionPolicy Bypass -File run.ps1 -Only no-pos
#>
param(
  # The cases to run; all of them when left out.
  [string[]] $Only,
  # Try this MSI instead of the menus.
  [string] $Installer
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2

# First of all, before anything is read or changed.
# From the registry, which needs no service to answer.
$bios = Get-ItemProperty 'HKLM:\HARDWARE\DESCRIPTION\System\BIOS'
if ("$($bios.SystemManufacturer)|$($bios.SystemProductName)" -ne 'Microsoft Corporation|Virtual Machine') {
  throw "This only runs in a virtual machine (this is '$($bios.SystemManufacturer) $($bios.SystemProductName)')."
}

$here = $PSScriptRoot
$desktop = [Environment]::GetFolderPath('Desktop')
$results = Join-Path $env:TEMP "shell-check-$(Get-Date -Format yyyyMMdd-HHmmss)"
New-Item -ItemType Directory -Path $results | Out-Null

# Leaves the user and computer name out of what is reported.
function Hide-Names([string] $Text) {
  foreach ($name in $env:USERNAME, $env:COMPUTERNAME) {
    if ($name) { $Text = [regex]::Replace($Text, [regex]::Escape($name), 'NAME', 'IgnoreCase') }
  }
  $Text
}

function Save-Results($Report) {
  $json = Hide-Names ($Report | ConvertTo-Json -Depth 6)
  [IO.File]::WriteAllText((Join-Path $results 'report.json'), $json)
  $zip = Join-Path $desktop 'shell-check-results.zip'
  Compress-Archive -Path (Join-Path $results '*') -DestinationPath $zip -Force
  Write-Host "`nResults: $zip" -ForegroundColor Green
}

$os = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion'
$report = [ordered]@{ windows = "$($os.CurrentBuild).$($os.UBR)"; shell = $null; cases = @(); installer = $null }

if ($Installer) {
  $msi = (Resolve-Path -LiteralPath $Installer).Path
  $folder = Join-Path $env:LOCALAPPDATA 'Programs\NSS Editor'
  if (Test-Path -LiteralPath $folder) { throw "NSS Editor is installed already: $folder" }
  $steps = [ordered]@{}
  $keys = 'HKCU:\Software\NSS Editor', 'HKCU:\Software\Classes\.nss\OpenWithProgids',
    'HKCU:\Software\Microsoft\Windows\CurrentVersion\App Paths\nss-editor.exe'
  function Invoke-Msi([string] $Arguments) {
    (Start-Process msiexec.exe -ArgumentList "$Arguments /qn /norestart" -PassThru -Wait).ExitCode
  }
  $steps.install = Invoke-Msi "/i `"$msi`""
  $steps.files = @(Get-ChildItem -Recurse -File $folder -ErrorAction SilentlyContinue | ForEach-Object Name)
  $steps.keys = @($keys | Where-Object { Test-Path $_ })
  $exe = Join-Path $folder 'nss-editor.exe'
  if (Test-Path -LiteralPath $exe) {
    $out = Join-Path $results 'version.txt'
    Start-Process $exe -ArgumentList '--version' -Wait -NoNewWindow -RedirectStandardOutput $out
    $steps.version = "$(Get-Content -Raw $out)".Trim()
    $app = Start-Process $exe -PassThru
    Start-Sleep 6
    $app.Refresh()
    $steps.window = if ($app.HasExited) { "exited $($app.ExitCode)" } else { $app.MainWindowTitle }
    if (-not $app.HasExited) { $app.CloseMainWindow() | Out-Null; if (-not $app.WaitForExit(5000)) { $app.Kill() } }
  }
  $steps.uninstall = Invoke-Msi "/x `"$msi`""
  $steps.left = @(@($folder) + $keys | Where-Object { Test-Path $_ })
  $report.installer = $steps
  Save-Results $report
  return
}

$admin = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
  [Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $admin) { throw 'Run this from PowerShell opened with "Run as administrator".' }

$install = Join-Path $env:ProgramFiles 'Nilesoft Shell'
$config = Join-Path $install 'shell.nss'
$aside = Join-Path $install 'shell.nss.before-shell-check'
$log = Join-Path $install 'shell.log'
if (-not (Test-Path -LiteralPath (Join-Path $install 'shell.dll'))) {
  throw 'Install Nilesoft Shell 1.9.18 first (https://nilesoft.org/download).'
}
$report.shell = (Get-Item (Join-Path $install 'shell.exe')).VersionInfo.FileVersion
if ($report.shell -notlike '1.9.18*') { Write-Warning "Shell is $($report.shell); the editor targets 1.9.18." }

Add-Type -AssemblyName System.Drawing, UIAutomationClient, UIAutomationTypes
Add-Type @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public static class Native {
  [StructLayout(LayoutKind.Sequential)] public struct Rect { public int L, T, R, B; }
  delegate bool EnumProc(IntPtr h, IntPtr p);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr p);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out Rect r);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] static extern void mouse_event(uint f, uint x, uint y, uint d, UIntPtr e);
  [DllImport("user32.dll")] static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
  public static void RightClick() { mouse_event(8, 0, 0, 0, UIntPtr.Zero); mouse_event(16, 0, 0, 0, UIntPtr.Zero); }
  public static void Key(byte k) {
    uint ext = (k >= 0x25 && k <= 0x28) ? 1u : 0u;
    keybd_event(k, 0, ext, UIntPtr.Zero); keybd_event(k, 0, ext | 2, UIntPtr.Zero);
  }
  // The open menus: Shell draws in Windows' own menu windows.
  public static Rect[] Menus() {
    var found = new List<Rect>();
    EnumWindows((h, p) => {
      var s = new StringBuilder(64); GetClassName(h, s, 64);
      Rect r;
      if (s.ToString() == "#32768" && IsWindowVisible(h) && GetWindowRect(h, out r)) found.Add(r);
      return true;
    }, IntPtr.Zero);
    return found.ToArray();
  }
}
'@
[Native]::SetProcessDPIAware() | Out-Null
$keyCodes = @{ DOWN = 0x28; UP = 0x26; RIGHT = 0x27; LEFT = 0x25; ESC = 0x1B }

function Wait-Until([scriptblock] $Test, [int] $Seconds, [string] $What) {
  $end = (Get-Date).AddSeconds($Seconds)
  while ((Get-Date) -lt $end) {
    $value = & $Test
    if ($value) { return $value }
    Start-Sleep -Milliseconds 250
  }
  throw "Waited $Seconds s for $What."
}

function Close-Menus {
  for ($i = 0; $i -lt 6 -and [Native]::Menus().Count; $i++) { [Native]::Key($keyCodes.ESC); Start-Sleep -Milliseconds 200 }
}

# Saves the open menus with a margin; the whole screen when there is none, to see what is there instead.
function Save-Picture([string] $Path) {
  Add-Type -AssemblyName System.Windows.Forms
  $screen = [Windows.Forms.SystemInformation]::VirtualScreen
  $menus = [Native]::Menus()
  $area = $screen
  if ($menus.Count) {
    $l = ($menus | ForEach-Object { $_.L } | Measure-Object -Minimum).Minimum - 12
    $t = ($menus | ForEach-Object { $_.T } | Measure-Object -Minimum).Minimum - 12
    $r = ($menus | ForEach-Object { $_.R } | Measure-Object -Maximum).Maximum + 12
    $b = ($menus | ForEach-Object { $_.B } | Measure-Object -Maximum).Maximum + 12
    $area = [Drawing.Rectangle]::Intersect($screen, [Drawing.Rectangle]::FromLTRB($l, $t, $r, $b))
  }
  $bitmap = New-Object Drawing.Bitmap $area.Width, $area.Height
  $graphics = [Drawing.Graphics]::FromImage($bitmap)
  try {
    $graphics.CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size)
    $bitmap.Save($Path, [Drawing.Imaging.ImageFormat]::Png)
  } finally { $graphics.Dispose(); $bitmap.Dispose() }
  $menus.Count
}

function Restart-Explorer {
  Get-Process explorer -ErrorAction SilentlyContinue | Stop-Process -Force
  Start-Sleep 2
  if (-not (Get-Process explorer -ErrorAction SilentlyContinue)) { Start-Process explorer.exe }
  Wait-Until { Get-Process explorer -ErrorAction SilentlyContinue } 20 'Explorer' | Out-Null
  Start-Sleep 4
}

$automation = [Windows.Automation.AutomationElement]
function Find-Named($Root, [string] $Name, [string] $Scope) {
  $condition = New-Object Windows.Automation.PropertyCondition $automation::NameProperty, $Name
  $Root.FindFirst([Windows.Automation.TreeScope]::$Scope, $condition)
}

# Right-clicks the desktop, away from its icons on the left.
function Open-DesktopMenu {
  (New-Object -ComObject Shell.Application).MinimizeAll()
  Start-Sleep 1
  Add-Type -AssemblyName System.Windows.Forms
  $area = [Windows.Forms.Screen]::PrimaryScreen.WorkingArea
  [Native]::SetCursorPos([int] ($area.X + $area.Width * 0.6), [int] ($area.Y + $area.Height * 0.3)) | Out-Null
  Show-Menu
}

# Right-clicks where the pointer is.
function Show-Menu {
  Start-Sleep -Milliseconds 400
  [Native]::RightClick()
  try { Wait-Until { [Native]::Menus().Count } 8 'the menu' | Out-Null } catch { Write-Warning $_ }
  Start-Sleep -Milliseconds 700
}

# The file or folder with this name in the Explorer window.
function Find-Item($Window, [string] $Name) {
  # With "hide extensions" on, the file's name is shown without .txt.
  Wait-Until {
    $found = Find-Named $Window $Name 'Descendants'
    if (-not $found) { $found = Find-Named $Window ($Name -replace '\.txt$') 'Descendants' }
    $found
  } 10 "$Name in the Explorer window"
}

# Opens the menu of a case's target: file, folder, files (two of them) or desktop.
function Open-Menu([string] $Target) {
  if ($Target -notin 'file', 'folder', 'files', 'desktop') { throw "No such target: $Target." }
  if ($Target -eq 'desktop') { Open-DesktopMenu; return }
  $name = if ($Target -eq 'folder') { 'test-folder' } else { 'test-file.txt' }
  Start-Process explorer.exe -ArgumentList $stage
  $window = Wait-Until {
    $automation::RootElement.FindAll([Windows.Automation.TreeScope]::Children, [Windows.Automation.Condition]::TrueCondition) |
      Where-Object { $_.Current.ClassName -eq 'CabinetWClass' -and $_.Current.Name -like 'shell-check-stage*' } | Select-Object -First 1
  } 20 'the Explorer window'
  [Native]::SetForegroundWindow([IntPtr] $window.Current.NativeWindowHandle) | Out-Null
  $item = Find-Item $window $name
  if ($Target -eq 'files') {
    # The name can be a cell of the row that can be selected.
    $select = [Windows.Automation.SelectionItemPattern]::Pattern
    $rows = foreach ($found in $item, (Find-Item $window 'test-file-2.txt')) {
      while (-not ($found.GetSupportedPatterns() -contains $select)) {
        $found = [Windows.Automation.TreeWalker]::ControlViewWalker.GetParent($found)
        if (-not $found) { throw 'A file in the Explorer window cannot be selected.' }
      }
      $found.GetCurrentPattern($select)
    }
    $rows[0].Select()
    $rows[1].AddToSelection()
  }
  $box = $item.Current.BoundingRectangle
  [Native]::SetCursorPos([int] ($box.X + [Math]::Min(40, $box.Width / 2)), [int] ($box.Y + $box.Height / 2)) | Out-Null
  Show-Menu
}

$names = @(Get-ChildItem -Directory (Join-Path $here 'cases') | ForEach-Object Name | Sort-Object)
if ($Only) {
  $unknown = @($Only | Where-Object { $_ -notin $names })
  if ($unknown) { throw "No such case: $($unknown -join ', '). There are: $($names -join ', ')." }
  $names = $Only
}
$stage = Join-Path $env:SystemDrive 'shell-check-stage'
New-Item -ItemType Directory -Force (Join-Path $stage 'test-folder') | Out-Null
foreach ($file in 'test-file.txt', 'test-file-2.txt') { Set-Content (Join-Path $stage $file) 'test' }

# A copy left by a run that was cut off is the original: keep that one.
if (-not (Test-Path -LiteralPath $aside)) { Copy-Item -LiteralPath $config $aside }
Write-Host "Shell $($report.shell), $($names.Count) menus. Don't touch the mouse or keyboard." -ForegroundColor Cyan
try {
  foreach ($name in $names) {
    Write-Host "  $name"
    $dir = Join-Path $here "cases\$name"
    $case = Get-Content -Raw (Join-Path $dir 'case.json') | ConvertFrom-Json
    $result = [ordered]@{ name = $name; menus = @(); log = ''; error = $null }
    try {
      $from = if (Test-Path -LiteralPath $log) { @(Get-Content -LiteralPath $log).Count } else { 0 }
      Copy-Item -LiteralPath (Join-Path $dir 'shell.nss') $config -Force
      Restart-Explorer
      Open-Menu $case.target
      $result.menus += Save-Picture (Join-Path $results "$name-0.png")
      $step = 0
      foreach ($key in @($case.keys)) {
        $step++
        [Native]::Key($keyCodes[$key])
        Start-Sleep -Milliseconds 700
        $result.menus += Save-Picture (Join-Path $results "$name-$step.png")
      }
      if (Test-Path -LiteralPath $log) {
        $result.log = (@(Get-Content -LiteralPath $log) | Select-Object -Skip $from) -join "`n"
      }
    } catch {
      $result.error = "$_"
      Write-Warning "${name}: $_"
    } finally { Close-Menus }
    $report.cases += $result
  }
} finally {
  Copy-Item -LiteralPath $aside $config -Force
  Remove-Item -LiteralPath $aside
  Restart-Explorer
  Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
}
Save-Results $report
