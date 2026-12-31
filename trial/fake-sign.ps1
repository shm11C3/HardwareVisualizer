# Puts a signer in the place of CodeSignTool that uses a certificate made here, and counts.
$tool = New-Item -ItemType Directory "$env:RUNNER_TEMP/fake tool"
$certificate = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=Trial' -CertStoreLocation Cert:\CurrentUser\My
@"
@echo off
:args
if "%~1"=="" goto run
set "arg=%~1"
if "%arg:~0,17%"=="-input_file_path=" set "FAKE_INPUT=%arg:~17%"
if "%arg:~0,17%"=="-output_dir_path=" set "FAKE_OUTPUT=%arg:~17%"
if "%~1"=="-input_file_path" set "FAKE_INPUT=%~2"
if "%~1"=="-output_dir_path" set "FAKE_OUTPUT=%~2"
shift
goto args
:run
pwsh -NoProfile -File "%~dp0fake.ps1"
exit /b %ERRORLEVEL%
"@ | Set-Content "$tool/CodeSignTool.bat" -Encoding ascii
@"
`$ErrorActionPreference = 'Stop'
`$copy = Join-Path `$env:FAKE_OUTPUT ([IO.Path]::GetFileName(`$env:FAKE_INPUT))
Copy-Item -LiteralPath `$env:FAKE_INPUT -Destination `$copy
`$signed = Set-AuthenticodeSignature -LiteralPath `$copy -Certificate (Get-Item Cert:\CurrentUser\My\$($certificate.Thumbprint))
if (-not `$signed.SignerCertificate) { throw "`$(`$signed.StatusMessage)" }
Add-Content '$env:RUNNER_TEMP/fake-signatures.txt' `$env:FAKE_INPUT
"@ | Set-Content "$tool/fake.ps1" -Encoding utf8
"CODESIGNTOOL_DIR=$tool", 'ES_USERNAME=trial', 'ES_PASSWORD=trial', 'ES_TOTP_SECRET=trial' | Out-File $env:GITHUB_ENV -Append -Encoding utf8
