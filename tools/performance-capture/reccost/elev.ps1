# Helper of run.ps1: runs the reference, the driver and the counter, and ends only what it started. No service is involved.
param([string]$B,[int]$Target,[int]$Rounds,[double]$Lead,[double]$Count,[int]$Limit)
$ErrorActionPreference='Stop'; $o="$B\out"; $exe="$B\target\release\reccost.exe"; $pm=(Resolve-Path "$B\..\presentmon-dl\PresentMon-2.6.1-x64.exe").Path
$names='HVCostRef3215','HVCostPM3215','HVLight3215','HVCount3215'; $mine=@(); $owned=$false; $w=[Diagnostics.Stopwatch]::StartNew()
function Say($m){ Add-Content "$o\elev.log" ("{0:HH:mm:ss.fff} {1}" -f (Get-Date),$m) }
function Left { @($names | ? { logman query $_ -ets *> $null; $LASTEXITCODE -eq 0 }) }
function Run($tag,[string[]]$a){ $p=Start-Process $exe -ArgumentList ($a | % { "`"$_`"" }) -WindowStyle Hidden -PassThru -RedirectStandardOutput "$o\$tag.out" -RedirectStandardError "$o\$tag.err"; $null=$p.Handle; $p }
function Await($p,$tag,$max){ while(!$p.HasExited){ if($w.Elapsed.TotalSeconds -gt $max){ throw "$tag took too long" }; if(!(Get-Process -Id $Target -EA SilentlyContinue)){ throw 'the target ended' }; Start-Sleep -Milliseconds 100 }; Say "$tag exit=$($p.ExitCode) $((Get-Content "$o\$tag.out" -Raw -EA SilentlyContinue) -replace '\s+',' ') $((Get-Content "$o\$tag.err" -Raw -EA SilentlyContinue) -replace '\s+',' ')" }
try {
  $l=Left; if($l.Count){ throw "trace sessions already exist: $l" }; $owned=$true
  $ref=Run 'ref' 'light','HVCostRef3215',$Target,"$o\ref.csv","$o\ref.stop",$Limit; $mine+=$ref; Start-Sleep 1; if($ref.HasExited){ throw "the reference did not start: $(Get-Content "$o\ref.err" -Raw)" }
  Say "reference recorder running"; $d=Run 'drive' 'drive',$Target,$o,$pm,$Rounds,3.6,2.4,$Lead; $mine+=$d; Set-Content "$o\ready" 1
  Await $d 'drive' ($Limit-20); Set-Content "$o\ref.stop" 1; Await $ref 'ref' ($Limit-15)
  if($Count -gt 0 -and !(Test-Path "$o\finish")){ $c=Run 'count' 'count','HVCount3215',$Target,"$o\count.txt",$Count; $mine+=$c; Await $c 'count' $Limit }
} catch { Say "ERROR $_" } finally { $ErrorActionPreference='Continue'
  if($owned){ Set-Content "$o\ref.stop" 1; Set-Content "$o\finish" 1; $x=[Diagnostics.Stopwatch]::StartNew(); while(($mine | ? { !$_.HasExited }) -and $x.Elapsed.TotalSeconds -lt 6){ Start-Sleep -Milliseconds 100 }
    $mine | ? { !$_.HasExited } | % { Say "ended $($_.Id)"; Stop-Process -Id $_.Id -Force }
    Get-CimInstance Win32_Process -Filter "Name='PresentMon-2.6.1-x64.exe' OR Name='reccost.exe'" | ? { $_.CommandLine -match 'HVCostPM3215|HVLight3215|HVCostRef3215|HVCount3215' } | % { Say "ended a recorder left behind $($_.ProcessId)"; Stop-Process -Id $_.ProcessId -Force }
    Left | % { Say "stopped session $_"; logman stop $_ -ets *> $null } }
  Say "cleanup: sessions left=$((Left).Count) processes left=$(@($mine | ? { !$_.HasExited }).Count) after $([int]$w.Elapsed.TotalSeconds)s"; Set-Content "$o\done" 1 }
