# What each part of recording frames costs. run.ps1 rehearse | run.ps1 game [process name]. Needs no administrator rights for a member of Performance Log Users. -Elevate asks for them once.
param([string]$Mode='rehearse',[string]$Name='Cities2',[switch]$Elevate)
$ErrorActionPreference='Stop'; $B=$PSScriptRoot; $o="$B\out"; if(Test-Path $o){ Rename-Item $o "out-$(Get-Date -f MMdd-HHmmss)" }; New-Item -ItemType Directory $o | Out-Null; $load=$null
if($Mode -eq 'rehearse'){ $rounds=2; $lead=2; $count=5; $limit=110; $load=Start-Process "$B\..\impact\target\release\impact-load.exe" -ArgumentList 'game',"`"$o\own.csv`"",'72','24' -PassThru; $null=$load.Handle; $id=$load.Id }
elseif($Mode -eq 'game'){ $rounds=12; $lead=18; $count=10; $limit=330; $p=@(Get-Process $Name -EA SilentlyContinue); if($p.Count -ne 1){ "expected one process named $Name, found $($p.Count)"; exit 1 }; $id=$p[0].Id }
else { "mode is rehearse or game"; exit 1 }
$a='-NoProfile','-ExecutionPolicy','Bypass','-File',"`"$B\elev.ps1`"","`"$B`"",$id,$rounds,$lead,$count,$limit
try { if($Elevate){ Start-Process pwsh -Verb RunAs -WindowStyle Hidden -ArgumentList $a } else { Start-Process pwsh -WindowStyle Hidden -ArgumentList $a } } catch { "elevation was not given: $($_.Exception.Message)"; if($load){ Stop-Process -Id $load.Id -EA SilentlyContinue }; exit 1 }
$w=[Diagnostics.Stopwatch]::StartNew(); while(!(Test-Path "$o\ready") -and !(Test-Path "$o\done") -and $w.Elapsed.TotalSeconds -lt 40){ Start-Sleep -Milliseconds 50 }
if((Test-Path "$o\ready") -and !(Test-Path "$o\done")){ $n=Get-Date; $s=$n.AddSeconds($lead); $e=$s.AddSeconds($rounds*6*3.6); $c=$e.AddSeconds($count+5)
  "MEASURING from $($s.ToString('HH:mm:ss')) to $($e.ToString('HH:mm:ss')), then counting until about $($c.ToString('HH:mm:ss')). Keep the game paused and in front until then. Nothing has to be pressed."
  while((Get-Date) -lt $s -and !(Test-Path "$o\done")){ Start-Sleep -Milliseconds 50 }; if($Mode -eq 'game'){ [console]::Beep(880,200) } }
$w.Restart(); while(!(Test-Path "$o\done") -and $w.Elapsed.TotalSeconds -lt $limit+30){ Start-Sleep -Milliseconds 100 }
if($Mode -eq 'game'){ 1..3 | % { [console]::Beep(880,200) } }; "END $(Get-Date -f HH:mm:ss). The game is free again."
Get-Content "$o\elev.log" -EA SilentlyContinue; if($load){ if(!(Test-Path "$o\windows.csv")){ Stop-Process -Id $load.Id -EA SilentlyContinue } else { $null=$load.WaitForExit(40000) } }
if(Test-Path "$o\windows.csv"){ node "$B\eval.js" $o }; if(Test-Path "$o\count.txt"){ Get-Content "$o\count.txt" }
