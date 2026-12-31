# The published 1.14.0 finds and installs the published 1.15.0 by itself.
param([Parameter(Mandatory)][ValidateSet('msi', 'nsis')][string]$Kind)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'only on a disposable CI machine' }
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
$failures = [Collections.Generic.List[string]]::new()
function Assert([string]$name, [bool]$ok, [string]$detail = '') {
  Write-Host "$(if ($ok) { 'PASS' } else { 'FAIL' })  $name  $detail"
  if (-not $ok) { $failures.Add($name) }
}
function Save-Screen([string]$name) {
  $area = [Windows.Forms.SystemInformation]::VirtualScreen
  $picture = [Drawing.Bitmap]::new($area.Width, $area.Height)
  try { [Drawing.Graphics]::FromImage($picture).CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size); $picture.Save("$PWD\result\$name.png") } catch { "$_" }
}
function Wait-Until([scriptblock]$condition, [int]$seconds) {
  $limit = [DateTime]::Now.AddSeconds($seconds)
  while ([DateTime]::Now -lt $limit) { if (& $condition) { return $true }; Start-Sleep 2 }
  return $false
}
function Stop-App {
  Get-Process hardware-visualizer -ErrorAction SilentlyContinue | ForEach-Object { [void]$_.CloseMainWindow() }
  Start-Sleep 8
  Get-Process hardware-visualizer -ErrorAction SilentlyContinue | Stop-Process -Force
  Start-Sleep 3
}
function Get-Minutes([string]$file) { [int](python trial/minutes.py $file) }
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
function Invoke-Button([string]$name) {
  $isIt = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty, $name)
  foreach ($process in Get-Process hardware-visualizer -ErrorAction SilentlyContinue) {
    if (-not $process.MainWindowHandle) { continue }
    $window = [Windows.Automation.AutomationElement]::FromHandle($process.MainWindowHandle)
    $button = $window.FindFirst([Windows.Automation.TreeScope]::Descendants, $isIt)
    if ($button) {
      try { $button.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke(); return $true } catch { "$_" | Out-Host }
    }
  }
  return $false
}
New-Item -ItemType Directory -Force result | Out-Null
$filter = if ($Kind -eq 'nsis') { '*-setup.exe' } else { '*.msi' }
$app = if ($Kind -eq 'nsis') { "$env:LOCALAPPDATA\HardwareVisualizer\hardware-visualizer.exe" } else { "$env:ProgramFiles\HardwareVisualizer\hardware-visualizer.exe" }
$data = "$env:APPDATA\HardwareVisualizer"
$sqlite = "$data\hv-database.db"
$native = "$data\hv-database.duckdb"
function Install([string]$version) {
  $file = (Get-ChildItem "old\$version" -Filter $filter)[0].FullName
  $p = if ($Kind -eq 'nsis') { Start-Process $file '/S' -PassThru -Wait } else { Start-Process msiexec "/i `"$file`" /qn /norestart" -PassThru -Wait }
  Assert "$version installs" ($p.ExitCode -in 0, 3010) "exit $($p.ExitCode)"
}
Install 'v1.14.0'
Start-Process $app
Start-Sleep 20
Save-Screen '1-v1.14.0'
$pressed = $false
foreach ($i in 1..40) {
  if (Invoke-Button 'Update Now') { $pressed = $true; break }
  foreach ($name in "Don't share", 'Hide for this session', 'Hide', 'Dismiss', 'Not now') { if (Invoke-Button $name) { "pressed $name"; break } }
  Start-Sleep 3
}
Save-Screen '2-pressed'
Assert '1.14.0 offers the update' $pressed
Assert '1.15.0 was installed' (Wait-Until { (Test-Path $app) -and (Get-Item $app).VersionInfo.ProductVersion -like '1.15.0*' } 180)
Assert '1.15.0 starts by itself' (Wait-Until { Get-ChildItem "$env:LOCALAPPDATA\HardwareVisualizer\logs" -File -ErrorAction SilentlyContinue | Select-String 'starting.*1\.15\.0' } 60)
Start-Sleep 30
Save-Screen '3-v1.15.0'
Assert 'it runs' ([bool](Get-Process hardware-visualizer -ErrorAction SilentlyContinue))
Get-ChildItem "$env:LOCALAPPDATA\HardwareVisualizer\logs" -File | Select-String 'starting|update' | ForEach-Object Line | Select-Object -Last 20
if ($failures.Count) { throw "$($failures.Count) checks failed: $($failures -join '; ')" }
'ALL PASSED'
