# 1.10.1 with a SQLite history -> v1.15.0, which converts it -> 2.x, by the updater of v1.15.0.
param([Parameter(Mandatory)][ValidateSet('msi', 'nsis', 'nsis-to-msi')][string]$Kind)
# nsis-to-msi: a 2.x that has no setup.exe any more, so the updater finds only the MSI.
$toMsi = $Kind -eq 'nsis-to-msi'
if ($toMsi) { $Kind = 'nsis' }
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
New-Item -ItemType Directory -Force result | Out-Null
$filter = if ($Kind -eq 'nsis') { '*-setup.exe' } else { '*.msi' }
$old = (Get-ChildItem old -Filter $filter)[0].FullName
$bridge = (Get-ChildItem bridge -Filter $filter)[0].FullName
$app = if ($Kind -eq 'nsis') { "$env:LOCALAPPDATA\HardwareVisualizer\hardware-visualizer.exe" } else { "$env:ProgramFiles\HardwareVisualizer\hardware-visualizer.exe" }
$data = "$env:APPDATA\HardwareVisualizer"
$sqlite = "$data\hv-database.db"
$native = "$data\hv-database.duckdb"
$logs = "$env:LOCALAPPDATA\HardwareVisualizer\logs"
function Show-Installation {
  $shell = New-Object -ComObject WScript.Shell
  foreach ($folder in "$env:LOCALAPPDATA\HardwareVisualizer", "$env:ProgramFiles\HardwareVisualizer") {
    "== $folder"
    Get-ChildItem $folder -File -ErrorAction SilentlyContinue | Format-Table Name, Length, @{ n = 'Version'; e = { $_.VersionInfo.ProductVersion } }
  }
  Get-ItemProperty HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*, HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\* -ErrorAction SilentlyContinue |
    Where-Object DisplayName -Like 'HardwareVisualizer*' | Format-List PSPath, DisplayVersion, InstallLocation, UninstallString
  Get-CimInstance Win32_Service -Filter "Name='HardwareVisualizerSensors'" | Format-List State, PathName
  Get-ChildItem "$env:ProgramData\Microsoft\Windows\Start Menu", "$env:APPDATA\Microsoft\Windows\Start Menu", "$env:PUBLIC\Desktop", "$env:USERPROFILE\Desktop" -Recurse -Filter '*HardwareVisualizer*.lnk' -ErrorAction SilentlyContinue |
    ForEach-Object { "$($_.FullName) -> $($shell.CreateShortcut($_.FullName).TargetPath)" }
  "autostart: $((Get-ItemProperty HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run).HardwareVisualizer)"
  Get-Process hardware-visualizer -ErrorAction SilentlyContinue | Format-Table Id, StartTime, Path
}
$server = Start-Process node 'trial/serve.mjs release result/requests.txt' -PassThru -NoNewWindow

$p = if ($Kind -eq 'nsis') { Start-Process $old '/S' -PassThru -Wait } else { Start-Process msiexec "/i `"$old`" /qn /norestart" -PassThru -Wait }
Assert '1.10.1 installs' ($p.ExitCode -in 0, 3010) "exit $($p.ExitCode)"
Start-Process $app
Start-Sleep 150
Save-Screen '1-old'
Stop-App
$recorded = Get-Minutes $sqlite
Assert '1.10.1 recorded a SQLite history' ($recorded -gt 0 -and -not (Test-Path $native)) "$recorded minutes"

# As the updater of 1.x starts them.
$p = if ($Kind -eq 'nsis') { Start-Process $bridge '/P /R /UPDATE' -PassThru } else { Start-Process msiexec "/i `"$bridge`" /passive /promptrestart AUTOLAUNCHAPP=True" -PassThru }
[void]$p.WaitForExit(300000)
Assert 'v1.15.0 installs and starts' (Wait-Until { Get-Process hardware-visualizer -ErrorAction SilentlyContinue } 60) "exit $($p.ExitCode)"
Start-Sleep 5
Save-Screen '2-asks'
[void](Wait-Until { Test-Path "$data\hv-database.authority.json" } 150)
Start-Sleep 30
Save-Screen '2-converted'
Assert '2.x is not offered before the conversion' ((Get-Item result/requests.txt).Length -eq 0)
Assert 'the SQLite file is still there' (Test-Path $sqlite)
Stop-App
Get-ChildItem $data | Format-Table Name, Length
$converted = Get-Minutes $native
Assert 'the conversion kept the history' ($converted -ge $recorded) "$recorded minutes before, $converted after"

if ($toMsi) {
  Set-ItemProperty HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run HardwareVisualizer "$app"
  'BEFORE THE UPDATE'
  Show-Installation
}
$hash = (Get-FileHash $app).Hash
$first = Start-Process $app -PassThru
foreach ($i in 1..12) {
  Start-Sleep 4
  Save-Screen "3-update-$i"
}
$started = Wait-Until { Get-ChildItem $logs -File -ErrorAction SilentlyContinue | Select-String -Pattern "starting.*$env:NEW" } 240
Assert '2.x starts by itself after the update' $started
if ($toMsi) {
  Start-Sleep 100
  Save-Screen '4-new'
  'AFTER THE UPDATE'
  Show-Installation
  Get-Content result/requests.txt
  Stop-App
  "history: $converted minutes before, $(Get-Minutes $native) after"
  if (Test-Path "$env:LOCALAPPDATA\HardwareVisualizer\uninstall.exe") {
    Start-Process "$env:LOCALAPPDATA\HardwareVisualizer\uninstall.exe" '/S' -Wait
    Start-Sleep 20
    'AFTER UNINSTALLING THE ENTRY OF SETUP.EXE'
    Show-Installation
  }
  Copy-Item $logs result/logs -Recurse
  Stop-Process $server.Id
  if ($failures.Count) { throw ($failures -join '; ') }
  exit 0
}
Assert 'the executable was replaced' ((Get-FileHash $app).Hash -ne $hash)
Assert 'v1.15.0 has ended' $first.HasExited
Start-Sleep 140
Save-Screen '4-new'
$running = @(Get-Process hardware-visualizer -ErrorAction SilentlyContinue)
Assert 'one app runs' ($running.Count -eq 1) "$($running.Count)"
$entries = @(Get-ItemProperty HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*, HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\* -ErrorAction SilentlyContinue | Where-Object DisplayName -Like 'HardwareVisualizer*')
Assert 'Windows lists one app' ($entries.Count -eq 1) "$($entries.DisplayVersion)"
if ($Kind -eq 'msi') {
  $service = Get-CimInstance Win32_Service -Filter "Name='HardwareVisualizerSensors'"
  Assert 'the sensor service runs' ($service.State -eq 'Running') "$($service.PathName)"
}
Stop-App
$now = Get-Minutes $native
Assert '2.x keeps the history and adds to it' ($now -gt $converted) "$converted minutes before, $now after"
Get-ChildItem $data | Format-Table Name, Length
Get-Content result/requests.txt
Get-ChildItem $logs -File | Select-String 'starting|update|install|convert' | ForEach-Object Line | Select-Object -Last 60
Copy-Item $logs result/logs -Recurse
Stop-Process $server.Id
if ($failures.Count) { throw "$($failures.Count) checks failed: $($failures -join '; ')" }
'ALL PASSED'
