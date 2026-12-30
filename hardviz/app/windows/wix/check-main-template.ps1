#!/usr/bin/env pwsh
# Assert that main.wxs is still tauri-bundler's own MSI template minus the Start
# menu shortcut icon, and that a built MSI carries the result. The version of
# tauri-bundler is the one that packager/Cargo.toml pins.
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

$manifest = Join-Path $PSScriptRoot "../../../../packager/Cargo.toml"
$bundlerVersion = (Select-String -LiteralPath $manifest -Pattern '^tauri-bundler = .*"=(\d+\.\d+\.\d+)"').Matches | ForEach-Object { $_.Groups[1].Value }
if (@($bundlerVersion).Count -ne 1) { throw "Cannot read the pinned version of tauri-bundler" }
$upstreamUrl = "https://raw.githubusercontent.com/tauri-apps/tauri/tauri-bundler-v$bundlerVersion/crates/tauri-bundler/src/bundle/windows/msi/main.wxs"
$upstream = (Invoke-WebRequest -Uri $upstreamUrl -MaximumRetryCount 3 -RetryIntervalSec 5).Content.TrimEnd() -split "\r?\n"
$expected = @($upstream | Where-Object { $_ -cnotmatch '^\s*Icon="ProductIcon"\s*$' })
$actual = @(Get-Content -LiteralPath (Join-Path $PSScriptRoot "main.wxs") | Where-Object { $_ -cnotmatch '^\s*<!-- HardwareVisualizer: ' })

# Order matters too: the last matching RegistrySearch wins.
if (($expected -join "`n") -cne ($actual -join "`n")) {
  Compare-Object $expected $actual -CaseSensitive -SyncWindow 5 | Format-Table -AutoSize -Wrap | Out-String | Write-Host
  throw "main.wxs differs from the template of tauri-bundler $bundlerVersion; port the upstream changes from $upstreamUrl"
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
