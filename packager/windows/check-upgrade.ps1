# Installs 1.x, lets it record history, installs the new package over it, looks at
# what changed and uninstalls. It changes the PC and installs the PawnIO driver, so
# it runs only on a disposable CI machine.
#
# msi          the upgrade a user starts, with PawnIO files from an older release
# msi-updater  the upgrade the updater of 1.x starts
# nsis         the same with setup.exe
# setup-to-msi    the MSI replaces setup.exe of 1.x, started by the updater of 1.x
# folder-to-msi   the same by hand, from a folder of the user's choice, while 1.x runs
# msi-fresh    no 1.x, with the PawnIO option of the MSI, and a SQLite history
# msi-prerelease  the update of an earlier prerelease, which is in $Old
param(
  [Parameter(Mandatory)][ValidateSet('msi', 'msi-updater', 'nsis', 'setup-to-msi', 'folder-to-msi', 'msi-fresh', 'msi-prerelease')][string]$Kind,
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

function Get-Package([string]$folder, [bool]$isSetup = $false) {
  $filter = if ($isSetup) { '*-setup.exe' } else { '*.msi' }
  $files = @(Get-ChildItem $folder -Recurse -Filter $filter)
  if ($files.Count -ne 1) { throw "$folder has $($files.Count) of $filter" }
  return $files[0].FullName
}

function Test-PawnIo {
  $entry = Get-ItemProperty 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO' -ErrorAction SilentlyContinue
  Assert 'PawnIO is installed' ($null -ne $entry) "$($entry.DisplayVersion)"
  Assert 'the PawnIO files are there' ((Get-ChildItem $pawnIo -Filter '*.bin' -ErrorAction SilentlyContinue).Count -ge 5)
}

# Of 1.x, and with `-Root` the entry for every user.
function Get-Autostart([string]$root = 'HKCU:') {
  (Get-ItemProperty "$root\Software\Microsoft\Windows\CurrentVersion\Run" -ErrorAction SilentlyContinue).HardwareVisualizer
}

$run = 'Software\Microsoft\Windows\CurrentVersion'
$approved = "HKCU:\$run\Explorer\StartupApproved\Run"
# What Task Manager writes when the user turns the entry off.
$turnedOff = [byte[]](3, 0, 0, 0, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0xDA, 1)
$ownShortcut = "$env:USERPROFILE\Desktop\My monitor.lnk"

# The user makes a shortcut and lets 1.x start with the system.
function Use-Setup([string]$app) {
  $shortcut = (New-Object -ComObject WScript.Shell).CreateShortcut($ownShortcut)
  $shortcut.TargetPath = $app
  $shortcut.Save()
  $root = if ($Kind -eq 'setup-to-msi') { 'HKCU:' } else { 'HKLM:' }
  if (-not (Test-Path "$root\$run\Run")) { [void](New-Item "$root\$run\Run") }
  Set-ItemProperty "$root\$run\Run" HardwareVisualizer "$app "
  if ($Kind -eq 'setup-to-msi') {
    [void](New-Item $approved -Force)
    Set-ItemProperty $approved HardwareVisualizer $turnedOff -Type Binary
  }
}

# A file in the place of its folder makes the MSI fail, as it does when the user
# refuses the administrator rights.
function Test-FailedInstallation([string]$oldFolder) {
  $before = Get-Installation
  # The WebView of 1.x can still be closing its own files, which no installer touches.
  $files = @(Get-ChildItem $oldFolder -Recurse -File | Where-Object FullName -NotLike "$oldFolder\EBWebView\*" | Get-FileHash)
  [void](New-Item $folder -ItemType File)
  $result = Install msiexec "/i `"$newPackage`" /qn /norestart $log\failed.log`""
  Remove-Item $folder
  $now = Get-Installation
  $changed = @($files | Where-Object { -not (Test-Path $_.Path) -or (Get-FileHash $_.Path).Hash -ne $_.Hash })
  Assert 'an installation that fails leaves setup.exe alone' ($result -ne 'exit 0' -and $changed.Count -eq 0 -and
    $now.Entries.Count -eq 1 -and $now.Entries[0].DisplayVersion -eq $before.Entries[0].DisplayVersion -and
    ($now.Shortcuts -join "`n") -eq ($before.Shortcuts -join "`n") -and (Get-Autostart) -notlike "*$folder*") "$result $($changed.Path)"
}

function Test-FormerSetup([string]$oldFolder) {
  # 1.x keeps its logs and the data of its WebView there, whatever has installed it.
  $left = @(Get-ChildItem $oldFolder -ErrorAction SilentlyContinue | Where-Object Name -NotIn logs, EBWebView)
  Assert 'nothing of setup.exe is left' ($left.Count -eq 0) ($left.FullName -join ', ')
  $product = Get-ItemProperty HKCU:\Software\HardwareVisualizer\HardwareVisualizer
  Assert 'only the folder of the MSI is remembered' ($null -eq $product.'(default)' -and $product.InstallDir -eq "$folder\") "$($product.'(default)') $($product.InstallDir)"
  $target = (New-Object -ComObject WScript.Shell).CreateShortcut($ownShortcut).TargetPath
  Assert 'the shortcut of the user starts the new version' ($target -eq $app) $target
  if ($Kind -eq 'setup-to-msi') {
    Assert 'starting with the system names the new version' ((Get-Autostart) -like "`"$app`"*") (Get-Autostart)
    $mark = (Get-ItemProperty $approved).HardwareVisualizer
    Assert 'and stays turned off' (($mark -join ' ') -eq ($turnedOff -join ' ')) "$mark"
  }
  else {
    Assert 'the entry for every user names the new version' ((Get-Autostart HKLM:) -like "`"$app`"*") (Get-Autostart HKLM:)
  }
}

$fromSetup = $Kind -in 'nsis', 'setup-to-msi', 'folder-to-msi'
$folder = if ($Kind -eq 'nsis') { "$env:LOCALAPPDATA\HardwareVisualizer" } else { "$env:ProgramFiles\HardwareVisualizer" }
$app = "$folder\hardware-visualizer.exe"
$oldFolder = switch ($Kind) {
  'setup-to-msi' { "$env:LOCALAPPDATA\HardwareVisualizer" }
  'folder-to-msi' { "$env:SystemDrive\Apps\Hardware Visualizer" }
  default { $folder }
}
$oldApp = "$oldFolder\hardware-visualizer.exe"
$newPackage = Get-Package $New ($Kind -eq 'nsis')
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
  $oldPackage = Get-Package $Old $fromSetup
  $result = if ($Kind -eq 'folder-to-msi') { Install $oldPackage "/S /D=$oldFolder" } elseif ($fromSetup) { Install $oldPackage '/S' } else { Install msiexec "/i `"$oldPackage`" /qn /norestart EXTERNAL_COMPONENT_PAWNIO=1 $log\old.log`"" }
  $before = Get-Installation
  Assert '1.x installs' ($before.Entries.Count -eq 1) $result

  # It writes the first minute of history after about a minute.
  Start-Process $oldApp
  [void](Wait-Until { Test-Path $database } 60)
  Start-Sleep 130
  Save-Screen 'old'
  Stop-App
  $minutes = Get-RecordedMinutes
  Assert '1.x recorded history' ($minutes -gt 0) "$minutes minutes"
  $oldHash = (Get-FileHash $oldApp).Hash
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

  if ($oldFolder -ne $folder) {
    Use-Setup $oldApp
    Test-FailedInstallation $oldFolder
    if ($Kind -eq 'folder-to-msi') { Start-Process $oldApp; Start-Sleep 10 }
  }

  $result = switch ($Kind) {
    'msi' { Install msiexec "/i `"$newPackage`" /qn /norestart $log\new.log`"" }
    'folder-to-msi' { Install msiexec "/i `"$newPackage`" /qn /norestart $log\new.log`"" }
    { $_ -in 'msi-updater', 'setup-to-msi' } { Install msiexec "/i `"$newPackage`" /passive /promptrestart AUTOLAUNCHAPP=True $log\new.log`"" }
    'nsis' { Install $newPackage '/P /R /UPDATE' }
  }
  Assert 'the upgrade ends by itself' ($result -in 'exit 0', 'exit 3010') $result
  if ($Kind -eq 'msi') {
    Assert 'the upgrade replaces the older PawnIO file' ((Get-FileHash $module).Hash -eq $currentModule)
  }
  if ($oldFolder -ne $folder) { Test-FormerSetup $oldFolder }
  if ($Kind -eq 'folder-to-msi') {
    Assert 'the running 1.x was ended' (-not (Get-Process hardware-visualizer -ErrorAction SilentlyContinue))
  }
  elseif ($Kind -ne 'msi') {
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
if ($oldFolder -ne $folder) {
  $broken = @($installed.Shortcuts | Where-Object { $_ -notlike "* -> $app" })
  Assert 'every shortcut starts the new version' ($installed.Shortcuts.Count -ge 1 -and $broken.Count -eq 0) ($installed.Shortcuts -join ', ')
}
elseif ($before) {
  Assert 'the shortcuts are the same' (($installed.Shortcuts -join "`n") -eq ($before.Shortcuts -join "`n")) ($installed.Shortcuts -join ', ')
}

if ($Kind -eq 'setup-to-msi') {
  # For another user of the PC the app removes setup.exe when it starts.
  $other = "$env:SystemDrive\Apps\Of another user"
  [void](New-Item $other -ItemType Directory -Force)
  'hardware-visualizer.exe', 'uninstall.exe', 'LICENSE' | ForEach-Object { Set-Content "$other\$_" 'old' }
  $entry = "HKCU:\$run\Uninstall\HardwareVisualizer"
  [void](New-Item $entry -Force)
  Set-ItemProperty $entry InstallLocation "`"$other`""
}
$process = Start-Process $app -PassThru
$shown = Wait-Until { $process.Refresh(); $process.HasExited -or $process.MainWindowHandle -ne 0 } 60
if ($other) { Assert 'a start removes setup.exe of another user' (-not (Test-Path $other) -and -not (Test-Path $entry)) }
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
