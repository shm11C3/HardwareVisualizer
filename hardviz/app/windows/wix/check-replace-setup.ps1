#!/usr/bin/env pwsh
# Assert that a built MSI replaces an installation by setup.exe as described in
# replace-setup.wxs. `packager/windows/check-upgrade.ps1` tries it. This check covers
# what a try does not show: the rights and the conditions of the actions.
param(
  [Parameter(Mandatory = $true, Position = 0)]
  [string]$MsiPath
)
$ErrorActionPreference = "Stop"

$installer = New-Object -ComObject WindowsInstaller.Installer
$database = $installer.OpenDatabase((Resolve-Path -LiteralPath $MsiPath).Path, 0)

function Get-Rows([string]$query, [int]$columns) {
  $view = $database.OpenView($query)
  [void]$view.Execute()
  $rows = @{}
  while ($null -ne ($record = $view.Fetch())) {
    $rows[$record.StringData(1)] = @(2..$columns | ForEach-Object { $record.StringData($_) })
  }
  [void]$view.Close()
  return $rows
}

$failures = [System.Collections.Generic.List[string]]::new()
function Assert([bool]$condition, [string]$message) {
  if (-not $condition) { $failures.Add($message) }
}

$actions = Get-Rows "SELECT ``Action``, ``Type``, ``Source``, ``Target`` FROM ``CustomAction``" 4
$execute = Get-Rows "SELECT ``Action``, ``Condition``, ``Sequence`` FROM ``InstallExecuteSequence``" 3
$ui = Get-Rows "SELECT ``Action``, ``Condition``, ``Sequence`` FROM ``InstallUISequence``" 3

$isProtected = "((INSTALLDIR ~<< ProgramFiles64Folder OR INSTALLDIR ~<< ProgramFilesFolder) AND NOT (INSTALLDIR >< `"..`"))"
$isSetupFolder = "(HV_SETUP_ENTRY AND (INSTALLDIR ~= HV_SETUP_FOLDER OR INSTALLDIR ~= HV_SETUP_FOLDER_DIR))"

# Type 18 (exe from an installed file) + 0x40 ignore exit code. Without 0x400 it is
# immediate, so it has the rights of whoever started the MSI.
$remove = "RemoveSetup"
Assert (($actions[$remove] -join "|") -ceq "$(18 + 0x40)|Path|--replace-setup user") "$remove is '$($actions[$remove] -join '|')'"
Assert ($execute[$remove][0] -ceq "HV_SETUP_ENTRY AND NOT REMOVE") "$remove has condition '$($execute[$remove][0])'"
Assert ([int]$execute[$remove][1] -gt [int]$execute["InstallFinalize"][1]) "$remove runs before the installation has succeeded"
Assert ([int]$execute[$remove][1] -lt [int]$execute["LaunchApplication"][1]) "$remove runs after the new version has started"

# + 0x400 in the script + 0x200 commit + 0x800 as LocalSystem, so only from Program Files.
$move = "MoveMachineAutostart"
Assert (($actions[$move] -join "|") -ceq "$(18 + 0x40 + 0x400 + 0x200 + 0x800)|Path|--replace-setup machine") "$move is '$($actions[$move] -join '|')'"
Assert ($execute[$move][0] -ceq "HV_MACHINE_AUTOSTART AND NOT REMOVE AND $isProtected") "$move has condition '$($execute[$move][0])'"
Assert ([int]$execute[$move][1] -lt [int]$execute["InstallFinalize"][1]) "$move is not part of the installation"

# A folder that the user picks in the pages is kept, so the second one is only for an
# installation without them.
foreach ($case in @(
    @{ action = "SetInstallDirFromSetupUi"; table = $ui; condition = "NOT Installed AND $isSetupFolder" },
    @{ action = "SetInstallDirFromSetupExecute"; table = $execute; condition = "NOT Installed AND UILevel < 4 AND $isSetupFolder" })) {
  $action = $case.action
  Assert (($actions[$action] -join "|") -ceq "51|INSTALLDIR|[ProgramFiles64Folder]HardwareVisualizer\") "$action is '$($actions[$action] -join '|')'"
  $row = $case.table[$action]
  Assert ($null -ne $row -and $row[0] -ceq $case.condition) "$action has condition '$($row)'"
  if ($null -ne $row) {
    Assert ([int]$row[1] -gt [int]$case.table["SetHV_SETUP_FOLDER_DIR"][1]) "$action runs before the folder is known"
    Assert ([int]$row[1] -lt [int]$case.table["CostInitialize"][1]) "$action runs after the folders are resolved"
  }
}
Assert (-not $execute.ContainsKey("SetInstallDirFromSetupUi")) "The action for the pages also runs without them"

$secure = (Get-Rows "SELECT ``Property``, ``Value`` FROM ``Property`` WHERE ``Property`` = 'SecureCustomProperties'" 2)["SecureCustomProperties"]
foreach ($property in "HV_SETUP_ENTRY", "HV_MACHINE_AUTOSTART") {
  Assert (("$secure" -split ";") -ccontains $property) "$property does not reach the elevated part of the installation"
}

if ($failures.Count -gt 0) {
  foreach ($failure in $failures) { Write-Host "::error title=MSI replaces setup.exe::$failure" }
  # Not `exit 1`: the next command of a CI step would hide it.
  throw "$($failures.Count) checks of $MsiPath failed"
}
Write-Host "MSI checks for replacing setup.exe passed: $MsiPath"
