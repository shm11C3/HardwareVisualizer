$p=Get-WinEvent -ListProvider 'Microsoft-Windows-DxgKrnl'; foreach($id in 27,28,29,30,31,32,175,177,178,180,244,422,424){ $p.Events | ? Id -eq $id | % { $x=[xml]$_.Template; "$id v$($_.Version): " + (($x.template.data | select -First 8 | % { "$($_.name):$($_.inType)" }) -join ' ') } }
$p=Get-WinEvent -ListProvider 'Microsoft-Windows-DXGI'; foreach($id in 42,43,55,56){ $p.Events | ? Id -eq $id | % { $x=[xml]$_.Template; "DXGI $id v$($_.Version) kw $($_.Keywords.Value -join ',') lvl $($_.Level.Value): " + (($x.template.data | % { "$($_.name):$($_.inType)" }) -join ' ') } }
"dxgi guid $($p.Id)"; "HAGS: $((Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\GraphicsDrivers' -EA SilentlyContinue).HwSchMode)"
"sessions now: " ; logman query -ets | select -First 60
