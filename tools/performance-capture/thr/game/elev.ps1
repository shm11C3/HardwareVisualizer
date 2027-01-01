# Elevated: waits for go-<label> files and runs the thread recorder for each. Ends on 'quit' or after 30 idle minutes.
# It creates no service and changes no setting; the trace session is always stopped.
param([string]$S); $o="$S\thr\game\out"; $seen=@{}; $idle=Get-Date
try { Set-Content "$o\ready" 1; while(-not (Test-Path "$o\quit") -and ((Get-Date)-$idle).TotalMinutes -lt 30){
  $g=Get-ChildItem "$o\go-*" -EA SilentlyContinue | ? { -not $seen[$_.Name] } | Select -First 1
  if($g){ $seen[$g.Name]=1; $l=$g.Name.Substring(3); & "$S\thr\rec\target\release\thrrec.exe" "$o\$l.bin" "$o\stop-$l" 60 *>> "$o\$l.log"; Set-Content "$o\done-$l" 1; $idle=Get-Date }
  Start-Sleep -Milliseconds 100 } }
finally { logman query HVProbeThr -ets *> $null; if($LASTEXITCODE -eq 0){ logman stop HVProbeThr -ets *> $null }; Remove-Item "$o\ready" -EA SilentlyContinue; Set-Content "$o\ended" 1 }
