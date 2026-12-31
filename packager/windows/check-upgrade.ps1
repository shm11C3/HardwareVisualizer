# Installs 1.x, lets it record history, installs the new package over it, looks at
# what changed and uninstalls. It changes the PC and installs the PawnIO driver, so
# it runs only on a disposable CI machine.
#
# msi          the upgrade a user starts, with PawnIO files from an older release
# msi-updater  the upgrade the updater of 1.x starts
# nsis         the same with setup.exe
# msi-fresh    no 1.x, with the PawnIO option of the MSI, and a SQLite history
# msi-prerelease  the update of an earlier prerelease, which is in $Old
param(
  [Parameter(Mandatory)][ValidateSet('msi', 'msi-updater', 'nsis', 'msi-fresh', 'msi-prerelease')][string]$Kind,
  # Folders with one MSI and one setup.exe each.
  [Parameter(Mandatory)][string]$Old,
  [Parameter(Mandatory)][string]$New,
  [Parameter(Mandatory)][string]$Version,
  # Logs and pictures.
  [string]$Output = 'result'
)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
  throw 'This runs only on a disposable CI machine'
}
Add-Type -AssemblyName System.Drawing, System.Windows.Forms

$out = (New-Item -ItemType Directory -Force $Output).FullName
$settings = "$env:APPDATA\HardwareVisualizer"
$database = "$settings\hv-database.duckdb"
$pawnIo = "$env:ProgramFiles\PawnIO"
$failures = [System.Collections.Generic.List[string]]::new()

function Assert([string]$name, [bool]$ok, [string]$detail = '') {
  Write-Host "$(if ($ok) { 'PASS' } else { 'FAIL' })  $name  $detail"
  if (-not $ok) { $failures.Add($name) }
}

function Save-Screen([string]$name) {
  $area = [Windows.Forms.SystemInformation]::VirtualScreen
  $picture = [Drawing.Bitmap]::new($area.Width, $area.Height)
  try {
    [Drawing.Graphics]::FromImage($picture).CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size)
    $picture.Save("$out\$name.png")
  }
  catch { Write-Host "no picture $name`: $_" }
}

function Wait-Until([scriptblock]$condition, [int]$seconds) {
  $limit = [DateTime]::Now.AddSeconds($seconds)
  while ([DateTime]::Now -lt $limit) {
    if (& $condition) { return $true }
    Start-Sleep 2
  }
  return $false
}

function Install([string]$file, [string]$arguments, [int]$seconds = 300) {
  Write-Host "> $file $arguments"
  $process = Start-Process $file -ArgumentList $arguments -PassThru
  if (-not $process.WaitForExit($seconds * 1000)) {
    Save-Screen 'installer-hangs'
    $process.Kill()
    return 'no end'
  }
  return "exit $($process.ExitCode)"
}

function Get-Installation {
  $roots = 'HKLM:\SOFTWARE', 'HKLM:\SOFTWARE\WOW6432Node', 'HKCU:\SOFTWARE'
  $menus = "$env:ProgramData\Microsoft\Windows\Start Menu", "$env:APPDATA\Microsoft\Windows\Start Menu", "$env:PUBLIC\Desktop", "$env:USERPROFILE\Desktop"
  $shell = New-Object -ComObject WScript.Shell
  [pscustomobject]@{
    # "Installed apps" of Windows shows one line for each.
    Entries = @(Get-ItemProperty ($roots | ForEach-Object { "$_\Microsoft\Windows\CurrentVersion\Uninstall\*" }) -ErrorAction SilentlyContinue |
        Where-Object DisplayName -Like 'HardwareVisualizer*')
    Service = Get-CimInstance Win32_Service -Filter "Name='HardwareVisualizerSensors'"
    Shortcuts = @(Get-ChildItem $menus -Recurse -Filter '*HardwareVisualizer*.lnk' -ErrorAction SilentlyContinue |
        ForEach-Object { "$($_.FullName) -> $($shell.CreateShortcut($_.FullName).TargetPath)" } | Sort-Object)
  }
}

function Get-DataHashes {
  $hashes = @{}
  Get-ChildItem $settings -Recurse -File | ForEach-Object { $hashes[$_.FullName] = (Get-FileHash $_).Hash }
  return $hashes
}

function Stop-App {
  Get-Process hardware-visualizer -ErrorAction SilentlyContinue | ForEach-Object { [void]$_.CloseMainWindow() }
  [void](Wait-Until { -not (Get-Process hardware-visualizer -ErrorAction SilentlyContinue) } 15)
  Get-Process hardware-visualizer -ErrorAction SilentlyContinue | Stop-Process -Force
  Start-Sleep 2
}

function Get-RecordedMinutes {
  $count = python -c "import duckdb, sys; print(duckdb.connect(sys.argv[1], read_only=True).execute('SELECT count(*) FROM DATA_ARCHIVE').fetchone()[0])" $database
  if ($LASTEXITCODE -ne 0) { throw 'Cannot read the history' }
  return [int]$count
}

function Get-Package([string]$folder) {
  $filter = if ($Kind -eq 'nsis') { '*-setup.exe' } else { '*.msi' }
  $files = @(Get-ChildItem $folder -Recurse -Filter $filter)
  if ($files.Count -ne 1) { throw "$folder has $($files.Count) of $filter" }
  return $files[0].FullName
}

function Test-PawnIo {
  $entry = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO' -ErrorAction SilentlyContinue
  Assert 'PawnIO is installed' ($null -ne $entry) "$($entry.DisplayVersion)"
  Assert 'the PawnIO files are there' ((Get-ChildItem $pawnIo -Filter '*.bin' -ErrorAction SilentlyContinue).Count -ge 5)
}

$folder = if ($Kind -eq 'nsis') { "$env:LOCALAPPDATA\HardwareVisualizer" } else { "$env:ProgramFiles\HardwareVisualizer" }
$app = "$folder\hardware-visualizer.exe"
$newPackage = Get-Package $New
$log = "/l*v `"$out"

if ($Kind -eq 'msi-fresh') {
  $result = Install msiexec "/i `"$newPackage`" /qn /norestart EXTERNAL_COMPONENT_PAWNIO=1 $log\new.log`""
  Assert 'the MSI installs' ($result -in 'exit 0', 'exit 3010') $result
  Test-PawnIo

  # WinGet can skip the last 1.x, which converts the history from SQLite.
  [void](New-Item -ItemType Directory -Force $settings)
  $sqlite = "$settings\hv-database.db"
  python -c "import sqlite3, sys; sqlite3.connect(sys.argv[1]).execute('CREATE TABLE DATA_ARCHIVE (id INTEGER)')" $sqlite
  $data = Get-DataHashes
  $process = Start-Process $app -PassThru
  $shown = Wait-Until { $process.Refresh(); $process.HasExited -or $process.MainWindowHandle -ne 0 } 60
  Start-Sleep 15
  Save-Screen 'sqlite'
  $process.Refresh()
  Assert 'a SQLite history is reported in a window' ($shown -and -not $process.HasExited)
  Stop-App
  $now = Get-DataHashes
  Assert 'the SQLite history is left alone, and nothing is added' ($now.Count -eq 1 -and $now[$sqlite] -eq $data[$sqlite]) ($now.Keys -join ', ')
  Remove-Item $settings -Recurse
}
elseif ($Kind -eq 'msi-prerelease') {
  # Windows compares three numbers only, so both have the same version, as do the files
  # in them. It must not leave out a file that it then removes with the old version.
  function Get-Files { @(Get-ChildItem $folder -Recurse -File | ForEach-Object FullName | Sort-Object) }
  $result = Install msiexec "/i `"$(Get-Package $Old)`" /qn /norestart $log\old.log`""
  $files = Get-Files
  Assert 'the prerelease installs' ($files -contains $app) $result
  $result = Install msiexec "/i `"$newPackage`" /passive /promptrestart AUTOLAUNCHAPP=True $log\new.log`""
  Assert 'the update ends by itself' ($result -in 'exit 0', 'exit 3010') $result
  $missing = @($files | Where-Object { -not (Test-Path $_) })
  Assert 'the update keeps every file' ($missing.Count -eq 0) ($missing -join ', ')
  Assert 'the new version starts after the update' (Wait-Until { Get-Process hardware-visualizer -ErrorAction SilentlyContinue } 30)
  Stop-App
}
else {
  $oldPackage = Get-Package $Old
  $result = if ($Kind -eq 'nsis') { Install $oldPackage '/S' } else { Install msiexec "/i `"$oldPackage`" /qn /norestart EXTERNAL_COMPONENT_PAWNIO=1 $log\old.log`"" }
  $before = Get-Installation
  Assert '1.x installs' ($before.Entries.Count -eq 1) $result

  # It writes the first minute of history after about a minute.
  Start-Process $app
  [void](Wait-Until { Test-Path $database } 60)
  Start-Sleep 130
  Save-Screen 'old'
  Stop-App
  $minutes = Get-RecordedMinutes
  Assert '1.x recorded history' ($minutes -gt 0) "$minutes minutes"
  $oldHash = (Get-FileHash $app).Hash
  $data = Get-DataHashes

  if ($Kind -eq 'msi') {
    Test-PawnIo
    Invoke-WebRequest https://github.com/namazso/PawnIO.Modules/releases/download/0.2.2/release_0_2_2.zip -OutFile "$env:RUNNER_TEMP\modules.zip"
    Expand-Archive "$env:RUNNER_TEMP\modules.zip" "$env:RUNNER_TEMP\modules"
    $module = "$pawnIo\IntelMSR.bin"
    $currentModule = (Get-FileHash $module).Hash
    Copy-Item (Get-ChildItem "$env:RUNNER_TEMP\modules" -Recurse -Filter IntelMSR.bin)[0].FullName $module -Force
    Assert 'an older PawnIO file is in place' ((Get-FileHash $module).Hash -ne $currentModule)
  }

  $result = switch ($Kind) {
    'msi' { Install msiexec "/i `"$newPackage`" /qn /norestart $log\new.log`"" }
    'msi-updater' { Install msiexec "/i `"$newPackage`" /passive /promptrestart AUTOLAUNCHAPP=True $log\new.log`"" }
    'nsis' { Install $newPackage '/P /R /UPDATE' }
  }
  Assert 'the upgrade ends by itself' ($result -in 'exit 0', 'exit 3010') $result
  if ($Kind -eq 'msi') {
    Assert 'the upgrade replaces the older PawnIO file' ((Get-FileHash $module).Hash -eq $currentModule)
  }
  if ($Kind -ne 'msi') {
    Assert 'the new version starts after the update' (Wait-Until { Get-Process hardware-visualizer -ErrorAction SilentlyContinue } 30)
    Stop-App
  }
  else {
    $now = Get-DataHashes
    $changed = @($data.Keys | Where-Object { $now[$_] -ne $data[$_] })
    Assert 'the installer leaves settings and history alone' ($changed.Count -eq 0) ($changed -join ', ')
  }
  Assert 'the executable was replaced' ((Get-FileHash $app).Hash -ne $oldHash)
}

$installed = Get-Installation
# The MSI writes a prerelease as a fourth number.
Assert 'Windows lists one app with the new version' ($installed.Entries.Count -eq 1 -and $installed.Entries[0].DisplayVersion.Replace('-', '.') -eq $Version.Replace('-', '.')) "$($installed.Entries.DisplayVersion)"
# The app tells by this file that setup.exe installed it.
Assert 'only setup.exe adds uninstall.exe' ((Test-Path "$folder\uninstall.exe") -eq ($Kind -eq 'nsis'))
if ($Kind -ne 'nsis') {
  Assert 'the sensor service runs from its folder' ($installed.Service.State -eq 'Running' -and $installed.Service.PathName -like "*$folder*") "$($installed.Service.State) $($installed.Service.PathName)"
}
if ($before) {
  Assert 'the shortcuts are the same' (($installed.Shortcuts -join "`n") -eq ($before.Shortcuts -join "`n")) ($installed.Shortcuts -join ', ')
}

$process = Start-Process $app -PassThru
$shown = Wait-Until { $process.Refresh(); $process.HasExited -or $process.MainWindowHandle -ne 0 } 60
# A history that cannot be opened is only logged, so a new minute has to arrive.
Start-Sleep $(if ($before) { 130 } else { 15 })
Save-Screen 'new'
$process.Refresh()
Assert 'the new version opens its window' ($shown -and -not $process.HasExited)
Stop-App
if ($before) {
  $kept = Get-RecordedMinutes
  Assert 'the new version keeps the history and adds to it' ($kept -gt $minutes) "$minutes minutes before, $kept after"
}
Copy-Item "$env:LOCALAPPDATA\HardwareVisualizer\logs" "$out\logs" -Recurse -ErrorAction SilentlyContinue

$result = if ($Kind -eq 'nsis') { Install "$folder\uninstall.exe" '/S' } else { Install msiexec "/x `"$newPackage`" /qn /norestart $log\remove.log`"" }
# The uninstaller of NSIS continues in a copy of itself.
[void](Wait-Until { -not (Test-Path $app) } 60)
$left = Get-Installation
Assert 'the uninstall removes the app and the service' ($left.Entries.Count -eq 0 -and -not (Test-Path $app) -and -not $left.Service) $result
Assert 'the uninstall keeps the history' (Test-Path $database)

if ($failures.Count) { throw "$($failures.Count) checks failed: $($failures -join '; ')" }
