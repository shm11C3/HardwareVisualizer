# Elevated: only runs the recorder. No service, folder in Program Files, or setting is created.
param([string]$S); $o="$S\thr\out"
try { & "$S\thr\rec\target\release\thrrec.exe" "$o\thr.bin" "$o\stop" 130 *>> "$o\rec.log" } finally { logman query HVProbeThr -ets *> $null; if($LASTEXITCODE -eq 0){ logman stop HVProbeThr -ets *> $null; Add-Content "$o\rec.log" 'had to stop the session' }; Set-Content "$o\done" 1 }
