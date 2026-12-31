# 1.14.0 with a history -> the signed v1.15.0, as the updater of 1.14.0 installs it.
param([Parameter(Mandatory)][ValidateSet('msi', 'nsis')][string]$Kind, [Parameter(Mandatory)][ValidateSet('sqlite', 'native')][string]$From)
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
if ($From -eq 'sqlite') { Install 'v1.10.1'; Start-Process $app; Start-Sleep 130; Stop-App }
Install 'v1.14.0'
Start-Process $app
Start-Sleep $(if ($From -eq 'sqlite') { 40 } else { 150 })
Save-Screen '1-v1.14.0'
Stop-App
$before = Get-Minutes $(if ($From -eq 'sqlite') { $sqlite } else { $native })
Assert "v1.14.0 has a history ($From)" ($before -gt 0) "$before minutes"

$new = (Get-ChildItem new -Filter $filter)[0].FullName
$signature = Get-AuthenticodeSignature $new
Assert 'Windows accepts the signature of the installer' ($signature.Status -eq 'Valid') $signature.SignerCertificate.Subject
$p = if ($Kind -eq 'nsis') { Start-Process $new '/P /R /UPDATE' -PassThru } else { Start-Process msiexec "/i `"$new`" /passive /promptrestart AUTOLAUNCHAPP=True" -PassThru }
[void]$p.WaitForExit(300000)
Assert 'v1.15.0 installs and starts by itself' (Wait-Until { Get-Process hardware-visualizer -ErrorAction SilentlyContinue } 60) "exit $($p.ExitCode)"
Assert 'it is v1.15.0' ((Get-Item $app).VersionInfo.ProductVersion -like '1.15.0*') (Get-Item $app).VersionInfo.ProductVersion
$signature = Get-AuthenticodeSignature $app
Assert 'Windows accepts the signature of the app' ($signature.Status -eq 'Valid') $signature.SignerCertificate.Subject
Start-Sleep 15
Save-Screen '2-start'
if ($From -eq 'sqlite') {
  Assert 'the button "Convert Now" was pressed' (Wait-Until { Invoke-Button 'Convert Now' } 90)
  Assert 'the conversion finished' (Wait-Until { Test-Path "$data\hv-database.authority.json" } 150)
  Start-Sleep 10
  Save-Screen '3-converted'
  Assert 'the SQLite file is still there' (Test-Path $sqlite)
}
Start-Sleep 80
Save-Screen '4-later'
$entries = @(Get-ItemProperty HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*, HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\* -ErrorAction SilentlyContinue | Where-Object DisplayName -Like 'HardwareVisualizer*')
Assert 'Windows lists one app' ($entries.Count -eq 1) "$($entries.DisplayVersion)"
if ($Kind -eq 'msi') {
  $service = Get-CimInstance Win32_Service -Filter "Name='HardwareVisualizerSensors'"
  Assert 'the sensor service runs' ($service.State -eq 'Running') "$($service.PathName)"
}
Stop-App
$after = Get-Minutes $native
Assert 'the history is kept and goes on' ($after -gt $before) "$before minutes before, $after after"
Get-ChildItem $data | Format-Table Name, Length
Copy-Item "$env:LOCALAPPDATA\HardwareVisualizer\logs" result/logs -Recurse -ErrorAction SilentlyContinue
if ($failures.Count) { throw "$($failures.Count) checks failed: $($failures -join '; ')" }
'ALL PASSED'
