Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public class FgWin {
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
    public struct RECT { public int L; public int T; public int R; public int B; }
}
'@
$h = [FgWin]::GetForegroundWindow()
$r = New-Object FgWin+RECT
[FgWin]::GetWindowRect($h, [ref]$r) | Out-Null
$sb = New-Object System.Text.StringBuilder 256
[FgWin]::GetWindowText($h, $sb, 256) | Out-Null
$p = 0
[FgWin]::GetWindowThreadProcessId($h, [ref]$p) | Out-Null
$proc = (Get-Process -Id $p -ErrorAction SilentlyContinue).ProcessName
Write-Output ("前台 hwnd={0} proc={1} title={2} rect=({3},{4})-({5},{6})" -f $h, $proc, $sb.ToString(), $r.L, $r.T, $r.R, $r.B)
