# After 2.x was uninstalled: installs v1.15.0 again and puts the history from before
# the upgrade back. First with the marker file left in place, then without it.
param([string]$Kind)
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted') { throw 'only on a disposable CI machine' }
Add-Type -AssemblyName System.Drawing, System.Windows.Forms
$data = "$env:APPDATA\HardwareVisualizer"
$database = "$data\hv-database.duckdb"
New-Item -ItemType Directory -Force result | Out-Null
function Save-Screen([string]$name) {
  $area = [Windows.Forms.SystemInformation]::VirtualScreen
  $picture = [Drawing.Bitmap]::new($area.Width, $area.Height)
  try { [Drawing.Graphics]::FromImage($picture).CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size); $picture.Save("$PWD\result\$name.png") } catch { "$_" }
}
function Get-Minutes { [int](python -c "import duckdb, sys; print(duckdb.connect(sys.argv[1], read_only=True).execute('SELECT count(*) FROM DATA_ARCHIVE').fetchone()[0])" $database) }
$backup = @(Get-ChildItem "$data\hv-database-before-upgrade-*.duckdb")
if ($backup.Count -ne 1) { throw "$($backup.Count) backups" }
Get-ChildItem $data | Format-Table Name, Length
Get-Content "$data\hv-database.authority.json"
if ($Kind -like '*-to-msi') {
  $app = "$env:LOCALAPPDATA\HardwareVisualizer\hardware-visualizer.exe"
  $p = Start-Process (Get-ChildItem old -Filter *-setup.exe)[0].FullName '/S' -PassThru -Wait
}
else {
  $app = "$env:ProgramFiles\HardwareVisualizer\hardware-visualizer.exe"
  $p = Start-Process msiexec "/i `"$((Get-ChildItem old -Filter *.msi)[0].FullName)`" /qn /norestart" -PassThru -Wait
}
"v1.15.0 installed again: $($p.ExitCode)"
$works = $false
foreach ($way in 'untouched', 'backup only', 'backup without the marker') {
  if ($way -ne 'untouched') {
    Copy-Item $backup[0].FullName $database -Force
    Remove-Item "$database.wal" -ErrorAction SilentlyContinue
  }
  if ($way -like '*without*') { Remove-Item "$data\hv-database.authority.json" }
  $before = Get-Minutes
  Start-Process $app
  Start-Sleep 140
  Save-Screen "back-$way"
  Get-Process hardware-visualizer -ErrorAction SilentlyContinue | ForEach-Object { [void]$_.CloseMainWindow() }
  Start-Sleep 10
  Get-Process hardware-visualizer -ErrorAction SilentlyContinue | Stop-Process -Force
  Start-Sleep 3
  $after = Get-Minutes
  $works = $after -gt $before
  "WAY BACK  $way`: $before minutes before, $after after -> $(if ($works) { 'works' } else { 'does not record' })"
  if ($works) { break }
}
Copy-Item "$env:LOCALAPPDATA\HardwareVisualizer\logs" result\logs-back -Recurse -ErrorAction SilentlyContinue
if (-not $works) { throw 'no way back' }
