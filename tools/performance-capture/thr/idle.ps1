Add-Type @'
using System;using System.Runtime.InteropServices;using System.Text;
public static class U{[StructLayout(LayoutKind.Sequential)]public struct L{public uint c;public uint t;}[DllImport("user32.dll")]public static extern bool GetLastInputInfo(ref L l);[DllImport("user32.dll")]public static extern IntPtr GetForegroundWindow();[DllImport("user32.dll")]public static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);}
'@
$l=New-Object U+L;$l.c=8;[void][U]::GetLastInputInfo([ref]$l);$p=0;[void][U]::GetWindowThreadProcessId([U]::GetForegroundWindow(),[ref]$p)
"idle seconds: $([int](([uint32][Environment]::TickCount-$l.t)/1000)); foreground: $((Get-Process -Id $p -EA SilentlyContinue).Name)"
powercfg /query SCHEME_CURRENT SUB_VIDEO VIDEOIDLE | Select-String '0x'
