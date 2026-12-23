param([string]$ProcName = "HeyboxDesktop")
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public class Elev {
    [DllImport("kernel32.dll")] public static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("advapi32.dll")] public static extern bool OpenProcessToken(IntPtr h, uint access, out IntPtr tok);
    [DllImport("advapi32.dll")] public static extern bool GetTokenInformation(IntPtr tok, int cls, out uint info, uint len, out uint ret);
    [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);
}
'@
$procs = Get-Process -Name $ProcName -ErrorAction SilentlyContinue
if (-not $procs) { Write-Output ("NOT FOUND: " + $ProcName); exit }
foreach ($p in $procs) {
    $h = [Elev]::OpenProcess(0x1000, $false, [uint32]$p.Id)
    if ($h -eq [IntPtr]::Zero) { Write-Output ("pid={0} {1}: OpenProcess FAILED" -f $p.Id, $p.ProcessName); continue }
    $tok = [IntPtr]::Zero
    if ([Elev]::OpenProcessToken($h, 0x0008, [ref]$tok)) {
        $elev = [uint32]0; $ret = [uint32]0
        [Elev]::GetTokenInformation($tok, 20, [ref]$elev, 4, [ref]$ret) | Out-Null
        Write-Output ("pid={0} {1}: Elevated={2}" -f $p.Id, $p.ProcessName, ($elev -ne 0))
        [Elev]::CloseHandle($tok) | Out-Null
    } else {
        Write-Output ("pid={0} {1}: OpenProcessToken FAILED" -f $p.Id, $p.ProcessName)
    }
    [Elev]::CloseHandle($h) | Out-Null
}
