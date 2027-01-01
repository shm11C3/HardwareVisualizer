# Elevated helper: runs a temporary service beside the everyday one, which it never touches. Removes everything it made.
param([string]$S,[string]$Svc,[string]$Ref=''); if($Ref -eq 'none'){ $Ref='' }
$ErrorActionPreference='Stop'; $n='HVCapture3215'; $ev='HardwareVisualizerSensors'; $traces='HardwareVisualizerFrameCapture','HardwareVisualizerThreadCapture'; $o="$S\threadtest"; $d="$env:ProgramFiles\$n"; $mine=$false
function Say($m){ Add-Content "$o\elev.log" ("{0:HH:mm:ss.fff} {1}" -f (Get-Date),$m) }
function Everyday { $s=Get-CimInstance Win32_Service -Filter "Name='$ev'"; "$($s.State) pid=$($s.ProcessId)" }
function Traces { @($traces | ? { logman query $_ -ets *> $null; $LASTEXITCODE -eq 0 }) }
function Ours { @(Get-CimInstance Win32_Process | ? { $_.ExecutablePath -like "$d\*" }) }
Add-Type 'using System;using System.Runtime.InteropServices;public static class Cyc{[DllImport("kernel32.dll")]static extern bool QueryProcessCycleTime(IntPtr h,out ulong c);[DllImport("kernel32.dll")]static extern bool QueryThreadCycleTime(IntPtr h,out ulong c);[DllImport("kernel32.dll")]static extern IntPtr GetCurrentThread();public static ulong Of(IntPtr h){ulong c;QueryProcessCycleTime(h,out c);return c;}public static double PerSecond(){ulong a,b;var w=System.Diagnostics.Stopwatch.StartNew();QueryThreadCycleTime(GetCurrentThread(),out a);while(w.ElapsedMilliseconds<300){}QueryThreadCycleTime(GetCurrentThread(),out b);return (b-a)/w.Elapsed.TotalSeconds;}}'
try {
  Say "cycles per second of one busy processor: $([Cyc]::PerSecond().ToString('F0'))"; Say "everyday service before: $(Everyday)"
  if((Test-Path $d) -or (Get-Service $n -EA SilentlyContinue)){ throw 'name already in use' }
  if((Traces).Count){ throw 'a capture is already running' }
  $mine=$true; New-Item -ItemType Directory $d | Out-Null
  Copy-Item $Svc "$d\hardware-visualizer-sensors.exe"; Copy-Item "$S\presentmon-dl\PresentMon-2.6.1-x64.exe" $d
  New-Service -Name $n -BinaryPathName "`"$d\hardware-visualizer-sensors.exe`"" -StartupType Manual -DisplayName 'HV capture 3215 (temporary)' | Out-Null
  & sc.exe start $n | Out-Null; (Get-Service $n).WaitForStatus('Running',[timespan]::FromSeconds(15)); Say 'temporary service started'
  $sp=Get-Process -Id (Get-CimInstance Win32_Service -Filter "Name='$n'").ProcessId; $w=[Diagnostics.Stopwatch]::StartNew(); $tick=0; $had=0; if($Ref){ $pm=Start-Process "$S\presentmon-dl\PresentMon-2.6.1-x64.exe" -ArgumentList '--process_name',$Ref,'--output_file',"`"$o\ref.csv`"",'--v2_metrics','--qpc_time','--no_console_stats','--set_circular_buffer_size','8192','--session_name','HVCostRef3215' -WindowStyle Hidden -PassThru -RedirectStandardError "$o\ref.err" -RedirectStandardOutput "$o\ref.out"; Start-Sleep 1; Say "reference recorder running: $(-not $pm.HasExited)" }; Set-Content "$o\ready" 1
  while(!(Test-Path "$o\finish") -and $w.Elapsed.TotalSeconds -lt 420){
    if($w.Elapsed.TotalSeconds -ge $tick){ $tick=$w.Elapsed.TotalSeconds+1; $sp.Refresh(); if($sp.HasExited){ throw "temporary service ended" }
      $e=(logman query $traces[1] -ets | Out-String); $on=$LASTEXITCODE -eq 0; logman query $traces[0] -ets *> $null; $fr=$LASTEXITCODE -eq 0
      if($on -and $had -lt 3){ $had++; Add-Content "$o\session.txt" $e }
      Add-Content "$o\res.csv" ("{0:F2},{1},{2},{3},{4:F3},{5},{6},{7}" -f $w.Elapsed.TotalSeconds,$sp.HandleCount,$sp.Threads.Count,$sp.PrivateMemorySize64,$sp.TotalProcessorTime.TotalSeconds,[int]$on,[Cyc]::Of($sp.Handle),[int]$fr) }
    if(Test-Path "$o\killpm"){ Remove-Item "$o\killpm"; $k=@(Ours | ? { $_.Name -like 'PresentMon*' }); $k | % { Stop-Process -Id $_.ProcessId -Force }; Say "killed recorders: $($k.Count)" }
    Start-Sleep -Milliseconds 50 }
  Say "sessions left while the service runs: $((Traces).Count)"
} catch { Say "ERROR $_ $($_.InvocationInfo.PositionMessage)" } finally {
  $ErrorActionPreference='Continue'
  if($Ref){ logman stop HVCostRef3215 -ets *> $null; if($pm -and !$pm.WaitForExit(8000)){ Stop-Process -Id $pm.Id -Force }; logman query HVCostRef3215 -ets *> $null; Say "reference session left: $($LASTEXITCODE -eq 0)" }
  if($mine -and (Get-Service $n -EA SilentlyContinue)){ sc.exe stop $n *> $null; try { (Get-Service $n).WaitForStatus('Stopped',[timespan]::FromSeconds(15)) } catch { Say "slow stop $_" } }
  if($mine){ Ours | % { Stop-Process -Id $_.ProcessId -Force -EA SilentlyContinue }
    if(Get-Service $n -EA SilentlyContinue){ sc.exe delete $n | Out-Null }; Traces | % { logman stop $_ -ets *> $null }; Start-Sleep 1
    if(Test-Path "$d\hardware-visualizer-sensors.exe"){ Remove-Item $d -Recurse -Force -Confirm:$false } }
  Say "everyday service after: $(Everyday)"
  Say "cleanup: folder left=$(Test-Path $d) service left=$([bool](Get-Service $n -EA SilentlyContinue)) sessions left=$((Traces).Count) processes left=$((Ours).Count)"
  Set-Content "$o\done" 1 }
