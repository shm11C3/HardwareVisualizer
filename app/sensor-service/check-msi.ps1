param(
  [Parameter(Mandatory = $true)][string]$MsiPath,
  [switch]$VerifyRepair
)

$ErrorActionPreference = "Stop"
$installer = New-Object -ComObject WindowsInstaller.Installer
$database = $installer.OpenDatabase((Resolve-Path -LiteralPath $MsiPath).Path, 0)

function Get-MsiRow([string]$query, [int]$columns) {
  $view = $database.OpenView($query)
  [void]$view.Execute()
  $rows = @()

  while ($null -ne ($record = $view.Fetch())) {
    $rows += ,@(1..$columns | ForEach-Object { $record.StringData($_) })
  }

  [void]$view.Close()
  return ,$rows
}

function Assert([bool]$condition, [string]$message) {
  if (-not $condition) { throw $message }
}

$feature = Get-MsiRow 'SELECT `Level`, `Attributes`, `Feature_Parent` FROM `Feature` WHERE `Feature` = ''WindowsSensorService''' 3
Assert ($feature.Count -eq 1 -and $feature[0][0] -eq '1') "The sensor service must be standard in fresh and upgraded MSI installs"
Assert (([int]$feature[0][1] -band 18) -eq 18 -and $feature[0][2] -eq 'External') "Service selection must follow its required application parent and disallow independent removal"

$service = Get-MsiRow 'SELECT `Name`, `ServiceType`, `StartType`, `StartName`, `Component_` FROM `ServiceInstall` WHERE `ServiceInstall` = ''InstallWindowsSensorService''' 5
Assert ($service.Count -eq 1) "Sensor service registration missing"
Assert ($service[0][0] -eq 'HardwareVisualizerSensors' -and $service[0][1] -eq '16' -and $service[0][2] -eq '2' -and $service[0][3] -eq 'LocalSystem') "Unexpected service identity or start policy"

$component = $service[0][4]
$owner = Get-MsiRow "SELECT ``KeyPath``, ``Condition`` FROM ``Component`` WHERE ``Component`` = '$component'" 2
Assert ($owner.Count -eq 1 -and $owner[0][0] -eq 'WindowsSensorServiceExe') "Service must own its executable"
Assert ($owner[0][1] -match 'ProgramFiles64Folder' -and $owner[0][1] -match 'ProgramFilesFolder' -and $owner[0][1] -match 'NOT') "The component must enforce the protected install location independently of feature selection"
$presentMonComponent = 'PresentMonComponent'
$presentMonOwner = Get-MsiRow "SELECT ``KeyPath``, ``Condition`` FROM ``Component`` WHERE ``Component`` = '$presentMonComponent'" 2
Assert ($presentMonOwner.Count -eq 1 -and $presentMonOwner[0][0] -eq 'PresentMonExe') "PresentMon must have its own component"
Assert ($presentMonOwner[0][1] -ceq $owner[0][1]) "PresentMon must need the same protected install location as the service"
$association = Get-MsiRow "SELECT ``Component_`` FROM ``FeatureComponents`` WHERE ``Feature_`` = 'WindowsSensorService'" 1
Assert ((($association | ForEach-Object { $_[0] } | Sort-Object) -join ',') -eq "$presentMonComponent,$component") "Feature must own exactly the service and PresentMon"

$control = Get-MsiRow 'SELECT `Name`, `Event`, `Wait` FROM `ServiceControl` WHERE `ServiceControl` = ''ControlWindowsSensorService''' 3
Assert ($control.Count -eq 1 -and $control[0][0] -eq 'HardwareVisualizerSensors') "Service lifecycle missing"
Assert (([int]$control[0][1] -band 163) -eq 163 -and $control[0][2] -eq '1') "Service must start on install, stop for replacement/removal and be deleted on full uninstall"

$recovery = Get-MsiRow "SELECT ``FirstFailureActionType``, ``SecondFailureActionType``, ``ThirdFailureActionType``, ``ResetPeriodInDays``, ``RestartServiceDelayInSeconds``, ``Component_`` FROM ``ServiceConfig`` WHERE ``ServiceName`` = '$($service[0][0])'" 6
Assert ($recovery.Count -eq 1 -and $recovery[0][5] -eq $component) "Service recovery policy missing"
Assert (($recovery[0][0..2] -join ',') -eq 'restart,restart,none') "SCM must restart a crashed service twice and then leave it stopped"
$resetPeriodSeconds = [int]$recovery[0][3] * 24 * 60 * 60
$restartDelayMilliseconds = [int]$recovery[0][4] * 1000
Assert ($resetPeriodSeconds -gt 0 -and $restartDelayMilliseconds -gt 0) "A crash loop must not reset its own failure count, and a restart must wait"

$conditionTable = Get-MsiRow 'SELECT `Name` FROM `_Tables` WHERE `Name` = ''Condition''' 1
if ($conditionTable.Count -gt 0) {
  $conditions = Get-MsiRow 'SELECT `Level`, `Condition` FROM `Condition` WHERE `Feature_` = ''WindowsSensorService''' 2
  Assert ($conditions.Count -eq 0) "The bundled feature must not depend on opt-in or location conditions; its component owns location safety"
}

$validator = Get-MsiRow 'SELECT `Type`, `Source`, `Target` FROM `CustomAction` WHERE `Action` = ''ValidateSensorServiceDirectory''' 3
Assert ($validator.Count -eq 1 -and [int]$validator[0][0] -eq 3074 -and $validator[0][1] -eq 'SensorServiceValidator') "Directory validation must run the MSI-embedded copy, deferred as SYSTEM, and fail closed"
Assert ($validator[0][2] -eq '--validate-install-dir "[INSTALLDIR]."') "Directory validation arguments changed"

$sequence = @{}
foreach ($row in (Get-MsiRow 'SELECT `Action`, `Condition`, `Sequence` FROM `InstallExecuteSequence`' 3)) { $sequence[$row[0]] = $row }
Assert ($sequence['ValidateSensorServiceDirectory'][1] -eq '$WindowsSensorServiceComponent = 3 AND NOT REMOVE') "Validation must follow the component install action"
Assert ([int]$sequence['ValidateSensorServiceDirectory'][2] -gt [int]$sequence['CreateFolders'][2] -and [int]$sequence['ValidateSensorServiceDirectory'][2] -lt [int]$sequence['InstallFiles'][2]) "Validate trusted directory ancestry before placing executable code"

$choice = Get-MsiRow 'SELECT `Control` FROM `Control` WHERE `Control` = ''SensorServiceCheckBox''' 1
Assert ($choice.Count -eq 0) "The app-owned service must not require a separate installer checkbox"
$selection = Get-MsiRow 'SELECT `Property` FROM `Property` WHERE `Property` = ''INSTALL_SENSOR_SERVICE'' OR `Property` = ''HV_SENSOR_SERVICE_SELECTED''' 1
Assert ($selection.Count -eq 0 -and -not $sequence.ContainsKey('SetINSTALL_SENSOR_SERVICE')) "Obsolete service-selection state must be removed"

$defaultDirectory = Get-MsiRow 'SELECT `Type`, `Source`, `Target` FROM `CustomAction` WHERE `Action` = ''SetDefaultInstallDir''' 3
Assert ($defaultDirectory.Count -eq 1 -and [int]$defaultDirectory[0][0] -eq 51 -and $defaultDirectory[0][1] -ceq 'INSTALLDIR') "A silent install must choose its folder before costing"
Assert ($sequence['SetDefaultInstallDir'][1] -ceq 'NOT INSTALLDIR') "The default folder must not replace a chosen one"
Assert ([int]$sequence['SetDefaultInstallDir'][2] -gt [int]$sequence['AppSearch'][2] -and [int]$sequence['SetDefaultInstallDir'][2] -lt [int]$sequence['CostInitialize'][2]) "The default folder must follow AppSearch and precede costing"

# Costing evaluates the built MSI at each UI level without executing an
# installation, registering a service or requesting elevation.
foreach ($case in @(
  @{ name = 'fresh full UI'; level = '5'; upgrade = ''; directory = "$env:ProgramFiles\HardwareVisualizer"; expected = 3 },
  @{ name = 'fresh silent'; level = '2'; upgrade = ''; directory = ''; expected = 3 },
  @{ name = 'upgrade silent'; level = '2'; upgrade = '{00000000-0000-0000-0000-000000000001}'; directory = "$env:ProgramFiles\HardwareVisualizer"; expected = 3 },
  # A component whose condition is false has no requested action (-1),
  # rather than an explicit uninstall request (2).
  @{ name = 'unprotected'; level = '2'; upgrade = ''; directory = "$env:LOCALAPPDATA\HardwareVisualizer"; expected = -1 }
)) {
  $session = $installer.OpenPackage((Resolve-Path -LiteralPath $MsiPath).Path, 1)
  $session.Property('UILevel') = $case.level
  $session.Property('INSTALLDIR') = $case.directory
  $session.Property('WIX_UPGRADE_DETECTED') = $case.upgrade

  if ($session.EvaluateCondition($sequence['SetDefaultInstallDir'][1]) -eq 1) {
    Assert ($session.DoAction('SetDefaultInstallDir') -eq 1) "$($case.name): SetDefaultInstallDir failed"
  }

  foreach ($action in @('CostInitialize', 'FileCost', 'CostFinalize')) {
    Assert ($session.DoAction($action) -eq 1) "$($case.name): $action failed"
  }

  $featureState = $session.FeatureRequestState('WindowsSensorService')
  $componentState = $session.ComponentRequestState($component)
  Assert ($featureState -eq 3) "$($case.name): bundled feature must follow the application parent (got $featureState)"
  Assert ($componentState -eq $case.expected) "$($case.name): unexpected requested service component state ($componentState)"
  Assert ($session.ComponentRequestState($presentMonComponent) -eq $case.expected) "$($case.name): PresentMon must be installed exactly when the service is"
  Write-Output "MSI plan '$($case.name)': service component action $componentState"
  [void][System.Runtime.InteropServices.Marshal]::FinalReleaseComObject($session)
}

Write-Output "MSI sensor-service default selection, ownership, validation and lifecycle checks passed: $MsiPath"


if (-not $VerifyRepair) { return }

# This deliberately removes installation artifacts. Run only on a disposable
# hosted runner with a fresh product and service registration.
Assert ($env:RUNNER_ENVIRONMENT -eq 'github-hosted') "MSI repair verification requires a disposable GitHub-hosted runner"
$product = (Get-MsiRow 'SELECT `Value` FROM `Property` WHERE `Property` = ''ProductCode''' 1)[0][0]
Assert ($product -match '^\{[0-9A-Fa-f-]{36}\}$') "Unexpected MSI product code"
Assert ($installer.ProductState($product) -eq -1) "MSI product is already installed"

$serviceName = $service[0][0]
$installDir = Join-Path $env:ProgramFiles 'HardwareVisualizer'
$serviceExe = Join-Path $installDir 'hardware-visualizer-sensors.exe'
$presentMonExe = Join-Path $installDir 'PresentMon.exe'
$presentMonHash = (Get-Content -LiteralPath (Join-Path $PSScriptRoot '../core/src/sensor_service/presentmon.sha256') -Raw).Substring(0, 64)
$serviceKey = "HKLM:\SYSTEM\CurrentControlSet\Services\$serviceName"
Assert (-not (Test-Path -LiteralPath $serviceKey)) "An existing sensor service owns the test registration"
Assert (-not (Test-Path -LiteralPath $installDir)) "MSI recovery test directory already exists"

$package = (Resolve-Path -LiteralPath $MsiPath).Path
$repair = '/fomus "{0}"' -f $package

function Invoke-TestMsi([string]$arguments, [string]$caseName) {
  $logPath = Join-Path $env:RUNNER_TEMP "hardviz-msi-$caseName.log"
  $process = Start-Process -FilePath "$env:SystemRoot\System32\msiexec.exe" -ArgumentList (
    '{0} /qn /norestart /l*v "{1}"' -f $arguments, $logPath
  ) -WindowStyle Hidden -Wait -PassThru

  if ($process.ExitCode -ne 0) {
    Get-Content -LiteralPath $logPath -Tail 35 -ErrorAction SilentlyContinue
    throw "MSI $caseName failed ($($process.ExitCode))"
  }
}

function Assert-TestServiceRunning {
  $registration = Get-ItemProperty -LiteralPath $serviceKey
  Assert ($registration.ImagePath.Trim('"') -eq $serviceExe -and $registration.ObjectName -eq 'LocalSystem') "Unexpected recovery test service registration"
  Assert (Test-Path -LiteralPath $serviceExe -PathType Leaf) "Service executable is absent"
  Assert ((Get-FileHash -LiteralPath $presentMonExe).Hash -eq $presentMonHash) "PresentMon is not the released file"
  (Get-Service -Name $serviceName).WaitForStatus('Running', [TimeSpan]::FromSeconds(15))

  # SCM stores SERVICE_FAILURE_ACTIONS as five DWORDs (reset period, two
  # unused pointers, action count, array offset) followed by one
  # (type, delay) pair per action. Type 1 is SC_ACTION_RESTART, 0 is none.
  $stored = $registration.FailureActions
  Assert ($null -ne $stored -and $stored.Length -eq 44) "Service recovery policy is not registered"
  $words = 0..10 | ForEach-Object { [BitConverter]::ToUInt32($stored, $_ * 4) }
  $expected = "1,$restartDelayMilliseconds,1,$restartDelayMilliseconds,0"
  Assert ($words[0] -eq $resetPeriodSeconds -and $words[3] -eq 3 -and ($words[5..9] -join ',') -eq $expected) "Registered recovery policy differs from the MSI: $([BitConverter]::ToString($stored))"
}

# SCM counts a process that ends without reporting a stop as a failure, and
# acts on it once the restart delay has passed. The margin lets a restart that
# should not happen show up before the service is checked.
$recoveryMarginMilliseconds = 3000
function Stop-TestServiceProcess {
  $processId = (Get-CimInstance Win32_Service -Filter "Name='$serviceName'").ProcessId
  taskkill.exe /F /PID $processId | Out-Null
  Assert ($LASTEXITCODE -eq 0) "Could not terminate the sensor service process"
  Start-Sleep -Milliseconds ($restartDelayMilliseconds + $recoveryMarginMilliseconds)
}

# Stop-Service returns once the service reports SERVICE_STOPPED, but the process
# keeps its executable open until it has finished exiting after that report.
$processExitTimeoutSeconds = 30
function Stop-TestService {
  $processId = (Get-CimInstance Win32_Service -Filter "Name='$serviceName'").ProcessId
  Stop-Service -Name $serviceName
  # Not Wait-Process: it throws when the process exits just before the wait.
  $process = Get-Process -Id $processId -ErrorAction SilentlyContinue
  Assert (-not $process -or $process.WaitForExit($processExitTimeoutSeconds * 1000)) "The stopped sensor service process did not exit"
}

try {
  # No INSTALLDIR: winget installs the MSI this way.
  Invoke-TestMsi ('/i "{0}"' -f $package) 'install'
  Assert-TestServiceRunning
  sc.exe qfailure $serviceName

  1..2 | ForEach-Object {
    Stop-TestServiceProcess
    Assert-TestServiceRunning
  }
  Stop-TestServiceProcess
  Assert ((Get-Service -Name $serviceName).Status -eq 'Stopped') "SCM restarted the service beyond the bounded recovery policy"

  Stop-Service -Name $serviceName
  Invoke-TestMsi $repair 'stopped-service'
  Assert-TestServiceRunning

  Stop-TestService
  Remove-Item -LiteralPath $serviceExe, $presentMonExe
  Invoke-TestMsi $repair 'missing-executable'
  Assert-TestServiceRunning

  Stop-TestService
  sc.exe delete $serviceName
  Assert ($LASTEXITCODE -eq 0) "Could not simulate a missing service registration"
  Invoke-TestMsi $repair 'missing-registration'
  Assert-TestServiceRunning
}
finally {
  if ($installer.ProductState($product) -eq 5) {
    Invoke-TestMsi "/x $product" 'uninstall'
  }
}

Assert (-not (Test-Path -LiteralPath $serviceKey)) "Uninstall left the test service registered"
Assert (-not (Test-Path -LiteralPath $presentMonExe)) "Uninstall left PresentMon"
Write-Output 'SCM recovery restarted a crashed service twice and then left it stopped; standard MSI repair restored stopped, missing-executable and missing-registration cases with the recovery policy.'
