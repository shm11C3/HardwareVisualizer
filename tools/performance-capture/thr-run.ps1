param([string]$S,[string]$Client="threads",[string]$Ref="",[string]$Mode="")
$ErrorActionPreference='Stop'; $o="$S\threadtest"; if(Test-Path $o){ Rename-Item $o "threadtest-$(Get-Date -f HHmmss)" }; New-Item -ItemType Directory $o | Out-Null
try { Start-Process pwsh -Verb RunAs -WindowStyle Hidden -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File',"$S\thr-elev.ps1",$S,"$S\svc-build\release\hardware-visualizer-sensors.exe",$(if($Ref){$Ref}else{"none"}) } catch { "elevation was not given: $($_.Exception.Message)"; return }
$w=[Diagnostics.Stopwatch]::StartNew()
try { while(!(Test-Path "$o\ready")){ if((Test-Path "$o\done") -or $w.Elapsed.TotalSeconds -gt 60){ throw 'helper not ready' }; Start-Sleep -Milliseconds 50 }
  & "$S\capclient\target\release\$Client.exe" $o.Replace('\','/') $S.Replace('\','/') @(@($Ref,$Mode) | ? { $_ }); "client exit=$LASTEXITCODE"
} catch { "RUNNER ERROR $_" } finally { Set-Content "$o\finish" 1; $w.Restart(); while((Test-Path "$o\elev.log") -and !(Test-Path "$o\done") -and $w.Elapsed.TotalSeconds -lt 60){ Start-Sleep -Milliseconds 100 } }
Get-Content "$o\elev.log" -EA SilentlyContinue; "processes left: $(@(Get-Process stallfix,helper,frame-fixture,impact-load -EA SilentlyContinue).Count)"
