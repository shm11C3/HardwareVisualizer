#!/usr/bin/env pwsh
# Assert that main.wxs is still the installed Tauri CLI's own MSI template minus
# the Start menu shortcut icon, and that a built MSI carries the result. Run it
# from the repository root with the CLI that built the MSI: the Windows
# installers use a different version than package.json
# (.github/actions/setup-windows-tauri-cli).
#
# Taskbar pins copy the shortcut's icon path. Upstream points it at
# Installer\{ProductCode}\ProductIcon, which every upgrade deletes, so existing
# pins turned into a blank document icon.
#
# The template is compared with upstream because the bundler renders variables
# it does not know as empty text: a stale copy would build without an error.
param(
  [Parameter(Mandatory = $true, Position = 0)]
  [string]$MsiPath
)

$ErrorActionPreference = "Stop"

# npx wrappers may print lines of their own.
$cliVersion = npx --no-install tauri --version | ForEach-Object { if ($_ -cmatch "^tauri-cli (\d+\.\d+\.\d+\S*)$") { $Matches[1] } }
if (@($cliVersion).Count -ne 1) { throw "Cannot read the installed Tauri CLI version" }
$upstreamUrl = "https://raw.githubusercontent.com/tauri-apps/tauri/tauri-cli-v$cliVersion/crates/tauri-bundler/src/bundle/windows/msi/main.wxs"
$upstream = (Invoke-WebRequest -Uri $upstreamUrl -MaximumRetryCount 3 -RetryIntervalSec 5).Content.TrimEnd() -split "\r?\n"
$expected = @($upstream | Where-Object { $_ -cnotmatch '^\s*Icon="ProductIcon"\s*$' })
$actual = @(Get-Content -LiteralPath (Join-Path $PSScriptRoot "main.wxs") | Where-Object { $_ -cnotmatch '^\s*<!-- HardwareVisualizer: ' })

# Order matters too: the last matching RegistrySearch wins.
if (($expected -join "`n") -cne ($actual -join "`n")) {
  Compare-Object $expected $actual -CaseSensitive -SyncWindow 5 | Format-Table -AutoSize -Wrap | Out-String | Write-Host
  throw "main.wxs differs from the Tauri CLI $cliVersion template; port the upstream changes from $upstreamUrl"
}

$installer = New-Object -ComObject WindowsInstaller.Installer
$database = $installer.OpenDatabase((Resolve-Path -LiteralPath $MsiPath).Path, 0)
$view = $database.OpenView("SELECT ``Icon_``, ``Target`` FROM ``Shortcut`` WHERE ``Shortcut`` = 'ApplicationStartMenuShortcut'")
[void]$view.Execute()
$shortcut = $view.Fetch()
[void]$view.Close()

if ($null -eq $shortcut) { throw "The Start menu shortcut is missing" }
if ($shortcut.StringData(1) -cne "") { throw "The Start menu shortcut must not reference the MSI icon '$($shortcut.StringData(1))'" }
if ($shortcut.StringData(2) -cne "[!Path]") { throw "The Start menu shortcut targets '$($shortcut.StringData(2))', expected the main binary" }

Write-Host "MSI template checks passed: $MsiPath"
