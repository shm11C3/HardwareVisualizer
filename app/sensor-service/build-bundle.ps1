param(
  [ValidateSet('dev', 'ci', 'release')]
  [string]$BuildProfile = $(
    if ($env:HARDVIZ_SENSOR_SERVICE_PROFILE) {
      $env:HARDVIZ_SENSOR_SERVICE_PROFILE
    }
    else {
      'release'
    }
  )
)

$ErrorActionPreference = 'Stop'

if (-not $IsWindows) {
  throw 'The sensor service bundle is Windows-only'
}

$repoRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$previousVersion = $env:HARDVIZ_SENSOR_VERSION

Push-Location -LiteralPath $repoRoot

try {
  $metadataJson = & cargo metadata --offline --locked --no-deps --format-version 1
  if ($LASTEXITCODE -ne 0) {
    throw "Cannot read the Cargo workspace ($LASTEXITCODE)"
  }

  $metadata = $metadataJson | ConvertFrom-Json
  # The service is installed with the app and has the same version.
  $env:HARDVIZ_SENSOR_VERSION = ($metadata.packages | Where-Object name -EQ 'hardviz-gpui').version

  $cargoArgs = @('build', '--locked', '--profile', $BuildProfile, '-p', 'hardviz-sensor-service')
  $serviceTarget = $env:TAURI_ENV_TARGET_TRIPLE
  if ($serviceTarget) {
    $cargoArgs += @('--target', $serviceTarget)
  }

  & cargo @cargoArgs

  if ($LASTEXITCODE -ne 0) {
    throw "Sensor service build failed ($LASTEXITCODE)"
  }

  $outputDir = $metadata.target_directory
  if ($serviceTarget) {
    $outputDir = Join-Path $outputDir $serviceTarget
  }

  $profileDir = if ($BuildProfile -eq 'dev') { 'debug' } else { $BuildProfile }
  $source = Join-Path (Join-Path $outputDir $profileDir) 'hardware-visualizer-sensors.exe'

  $destinationDir = Join-Path $repoRoot 'packager/windows/wix/generated'
  [void](New-Item -ItemType Directory -Path $destinationDir -Force)
  $destination = Join-Path $destinationDir 'hardware-visualizer-sensors.exe'
  Copy-Item -LiteralPath $source -Destination $destination -Force

  # The service will start PresentMon only with the hash in this file. So its bytes stay as
  # released, with the signature of Intel, and it is not signed below.
  $pin = Get-Content -LiteralPath (Join-Path $repoRoot 'app/core/src/sensor_service/presentmon.sha256') -Raw
  if ($pin -notmatch '^([0-9a-f]{64})  (PresentMon-([0-9.]+)-x64\.exe)\s*$') {
    throw 'presentmon.sha256 must name one release of PresentMon'
  }
  $expectedHash, $presentMonFile, $presentMonVersion = $Matches[1..3]
  $presentMon = Join-Path $destinationDir 'PresentMon.exe'

  if (-not (Test-Path -LiteralPath $presentMon) -or (Get-FileHash -LiteralPath $presentMon).Hash -ne $expectedHash) {
    $download = "$presentMon.download"
    Invoke-WebRequest -Uri "https://github.com/GameTechDev/PresentMon/releases/download/v$presentMonVersion/$presentMonFile" -OutFile $download -MaximumRetryCount 5 -RetryIntervalSec 6
    $actualHash = (Get-FileHash -LiteralPath $download).Hash
    if ($actualHash -ne $expectedHash) {
      Remove-Item -LiteralPath $download
      throw "$presentMonFile has the hash $actualHash instead of $expectedHash"
    }
    Move-Item -LiteralPath $download -Destination $presentMon -Force
  }

  # Sign the bytes used by both the MSI File and embedded validator before
  # bundling. Signing only the MSI or the app would leave this executable unsigned.
  if ($env:ENABLE_WINDOWS_SIGNING -eq 'true') {
    $global:LASTEXITCODE = 0
    & (Join-Path $repoRoot '.github/scripts/release/sign-codesigntool.ps1') -FilePath $destination
    if ($LASTEXITCODE -ne 0) {
      throw "Sensor service signing failed ($LASTEXITCODE)"
    }
  }
}
finally {
  $env:HARDVIZ_SENSOR_VERSION = $previousVersion
  Pop-Location
}
