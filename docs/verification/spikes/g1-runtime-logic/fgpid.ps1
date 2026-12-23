Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public class FgPid {
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("kernel32.dll")] public static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("advapi32.dll")] public static extern bool OpenProcessToken(IntPtr h, uint access, out IntPtr tok);
    [DllImport("advapi32.dll")] public static extern bool GetTokenInformation(IntPtr tok, int cls, out uint info, uint len, out uint ret);
    [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);
}
'@
$h = [FgPid]::GetForegroundWindow()
$pid2 = [uint32]0
[FgPid]::GetWindowThreadProcessId($h, [ref]$pid2) | Out-Null
$name = (Get-Process -Id $pid2 -ErrorAction SilentlyContinue).ProcessName
Write-Output ("Foreground hwnd={0} pid={1} name={2}" -f $h, $pid2, $name)
$proc = Get-Process -Id $pid2 -ErrorAction SilentlyContinue
if ($proc) { Write-Output ("Path=" + $proc.Path) }
$h2 = [FgPid]::OpenProcess(0x1000, $false, $pid2)
if ($h2 -eq [IntPtr]::Zero) { Write-Output "OpenProcess FAILED (likely elevated owner)"; exit }
$tok = [IntPtr]::Zero
if ([FgPid]::OpenProcessToken($h2, 0x0008, [ref]$tok)) {
    $elev = [uint32]0; $ret = [uint32]0
    [FgPid]::GetTokenInformation($tok, 20, [ref]$elev, 4, [ref]$ret) | Out-Null
    Write-Output ("Elevated=" + ($elev -ne 0))
    [FgPid]::CloseHandle($tok) | Out-Null
} else {
    Write-Output "OpenProcessToken FAILED (likely elevated owner)"
}
[FgPid]::CloseHandle($h2) | Out-Null
