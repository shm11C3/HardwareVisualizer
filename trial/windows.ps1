param([string]$Kind)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'only on a disposable CI machine' }
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
function Save-Screen([string]$name) {
  $area = [Windows.Forms.SystemInformation]::VirtualScreen
  $picture = [Drawing.Bitmap]::new($area.Width, $area.Height)
  try { [Drawing.Graphics]::FromImage($picture).CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size); $picture.Save("$PWD\$Kind-$name.png") } catch { "$_" }
}
$filter = if ($Kind -eq 'nsis') { '*-setup.exe' } else { '*.msi' }
$old = (Get-ChildItem old -Recurse -Filter $filter)[0].FullName
$new = (Get-ChildItem new -Recurse -Filter $filter)[0].FullName
$app = if ($Kind -eq 'nsis') { "$env:LOCALAPPDATA\HardwareVisualizer\hardware-visualizer.exe" } else { "$env:ProgramFiles\HardwareVisualizer\hardware-visualizer.exe" }
$p = if ($Kind -eq 'nsis') { Start-Process $old '/S' -PassThru -Wait } else { Start-Process msiexec "/i `"$old`" /qn /norestart" -PassThru -Wait }
"old installed: $($p.ExitCode)"
$before = (Get-FileHash $app).Hash
$server = Start-Process node "trial/serve.mjs windows-x86_64-$Kind `"$new`"" -PassThru -NoNewWindow
Start-Sleep 2
$env:HV_TRY = 'http://127.0.0.1:8765/latest-v2.json'
$first = Start-Process $app -PassThru
$logs = "$env:LOCALAPPDATA\HardwareVisualizer\logs"
$found = $false
foreach ($i in 1..100) {
  Start-Sleep 3
  if ($i -in 2, 4, 6, 10, 20) { Save-Screen $i }
  $found = [bool](Get-ChildItem $logs -File -ErrorAction SilentlyContinue | Select-String -Pattern "starting.*$env:NEW")
  if ($found) { break }
}
Start-Sleep 10
Save-Screen 'end'
Get-ChildItem $logs -File | Select-String 'starting|update|install' | ForEach-Object Line
$running = @(Get-Process hardware-visualizer -ErrorAction SilentlyContinue)
$running | Format-Table Id, StartTime, Path
$entries = @(Get-ItemProperty HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\*, HKCU:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\* -ErrorAction SilentlyContinue | Where-Object DisplayName -Like 'HardwareVisualizer*')
$entries | Format-Table DisplayName, DisplayVersion
Get-CimInstance Win32_Service -Filter "Name='HardwareVisualizerSensors'" | Format-Table State, PathName
"the same executable: $((Get-FileHash $app).Hash -eq $before), first one ended: $($first.HasExited)"
Stop-Process $server.Id
if (-not $found -or $running.Count -ne 1 -or $entries.Count -ne 1 -or (Get-FileHash $app).Hash -eq $before) { throw "no update" }
'UPDATED'
