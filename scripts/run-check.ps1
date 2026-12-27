# IconDock 的运行验证：启动程序，依次验证唤出、隐藏、全屏暂停、单实例，并采样隐藏态资源。
#
# 整个过程会在屏幕上弹出面板和一个测试窗口，并注入几次按键、移动一次鼠标，
# 所以开头有门控：键鼠空闲、前台不是全屏程序、前台进程不是管理员权限，三项连续满足才放行。
# 用户在用电脑时只等待、不做任何事。超时打印 BLOCKED 并以退出码 3 结束。
#
# 用法：powershell -File scripts\run-check.ps1 [-Exe target\release\IconDock.exe] [-TimeoutMinutes 10]
#       加 -SelfCheck 只打印一次门控条件的状态，不启动程序、不注入输入
# 退出码：0 全部通过；1 有失败项；3 门控超时
#
# 这个文件必须保持带 UTF-8 BOM：Windows PowerShell 5.1 把不带 BOM 的文件按系统代码页读。
param(
    [string]$Exe = 'target\release\IconDock.exe',
    [int]$TimeoutMinutes = 10,
    [switch]$SelfCheck
)

$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing

# 与 IconDock 通信要用的 Win32 调用。编译器只支持 C# 5 的语法
Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class RunCheckNative
{
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] public struct LASTINPUTINFO { public uint cbSize; public uint dwTime; }
    [StructLayout(LayoutKind.Sequential)] public struct MONITORINFO { public int cbSize; public RECT rcMonitor; public RECT rcWork; public uint dwFlags; }
    public delegate bool EnumWindowsProc(IntPtr hwnd, IntPtr lparam);

    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LASTINPUTINFO info);
    [DllImport("kernel32.dll")] static extern uint GetTickCount();
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern int GetWindowLong(IntPtr hwnd, int index);
    [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr hwnd, uint flags);
    [DllImport("user32.dll")] static extern bool GetMonitorInfo(IntPtr monitor, ref MONITORINFO info);
    [DllImport("user32.dll")] static extern IntPtr GetShellWindow();
    [DllImport("user32.dll")] static extern IntPtr GetDesktopWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out POINT point);
    [DllImport("user32.dll")] static extern void keybd_event(byte key, byte scan, uint flags, UIntPtr extra);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumWindowsProc callback, IntPtr lparam);
    [DllImport("user32.dll")] static extern IntPtr SetProcessDpiAwarenessContext(IntPtr value);
    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("advapi32.dll")] static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);
    [DllImport("advapi32.dll")] static extern bool GetTokenInformation(IntPtr token, int kind, out uint info, uint length, out uint returned);

    const int GWL_STYLE = -16;
    const int WS_CAPTION = 0x00C00000;
    const int WS_THICKFRAME = 0x00040000;
    const uint KEYEVENTF_KEYUP = 0x0002;
    const uint VK_CONTROL = 0x11, VK_MENU = 0x12, VK_SPACE = 0x20, VK_ESCAPE = 0x1B;

    /// 让本进程按显示器感知 DPI，之后拿到的坐标都是物理像素。要在创建任何窗口之前调用
    public static void EnableDpiAwareness()
    {
        // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
        SetProcessDpiAwarenessContext(new IntPtr(-4));
    }

    public static uint IdleMilliseconds()
    {
        LASTINPUTINFO info = new LASTINPUTINFO();
        info.cbSize = (uint)Marshal.SizeOf(typeof(LASTINPUTINFO));
        GetLastInputInfo(ref info);
        return GetTickCount() - info.dwTime;
    }

    /// 前台窗口的矩形是否铺满它所在的显示器，以及它有没有标题栏或可调边框
    static void ForegroundShape(out bool fullscreen, out bool chrome, out uint pid)
    {
        IntPtr hwnd = GetForegroundWindow();
        pid = 0;
        fullscreen = false;
        chrome = false;
        if (hwnd == IntPtr.Zero || hwnd == GetShellWindow() || hwnd == GetDesktopWindow()) return;
        RECT rect;
        GetWindowRect(hwnd, out rect);
        MONITORINFO monitor = new MONITORINFO();
        monitor.cbSize = Marshal.SizeOf(typeof(MONITORINFO));
        GetMonitorInfo(MonitorFromWindow(hwnd, 2), ref monitor);
        RECT m = monitor.rcMonitor;
        fullscreen = rect.Left == m.Left && rect.Top == m.Top && rect.Right == m.Right && rect.Bottom == m.Bottom;
        int style = GetWindowLong(hwnd, GWL_STYLE);
        chrome = (style & WS_CAPTION) != 0 || (style & WS_THICKFRAME) != 0;
        GetWindowThreadProcessId(hwnd, out pid);
    }

    /// 前台是不是全屏程序。规则与 IconDock 自己的前两条一致
    public static bool ForegroundIsFullscreen()
    {
        bool fullscreen, chrome;
        uint pid;
        ForegroundShape(out fullscreen, out chrome, out pid);
        return fullscreen && !chrome;
    }

    /// 前台进程是不是以管理员权限运行的。普通权限进程注入的输入会被系统丢弃，所以要避开
    public static bool ForegroundIsElevated()
    {
        bool fullscreen, chrome;
        uint pid;
        ForegroundShape(out fullscreen, out chrome, out pid);
        if (pid == 0) return false;
        IntPtr process = OpenProcess(0x1000, false, pid);
        if (process == IntPtr.Zero) return true;
        IntPtr token = IntPtr.Zero;
        uint elevated = 0, returned = 0;
        bool result = false;
        if (OpenProcessToken(process, 0x0008, out token))
        {
            GetTokenInformation(token, 20, out elevated, 4, out returned);
            result = elevated != 0;
            CloseHandle(token);
        }
        CloseHandle(process);
        return result;
    }

    public static uint ForegroundPid()
    {
        bool fullscreen, chrome;
        uint pid;
        ForegroundShape(out fullscreen, out chrome, out pid);
        return pid;
    }

    /// 某个进程当前可见的顶层窗口，每项是 {句柄, 宽, 高}
    public static int[][] VisibleWindowsOf(uint pid)
    {
        List<int[]> windows = new List<int[]>();
        EnumWindows(delegate(IntPtr hwnd, IntPtr lparam)
        {
            uint owner;
            GetWindowThreadProcessId(hwnd, out owner);
            if (owner == pid && IsWindowVisible(hwnd))
            {
                RECT rect;
                GetWindowRect(hwnd, out rect);
                windows.Add(new int[] { hwnd.ToInt32(), rect.Right - rect.Left, rect.Bottom - rect.Top });
            }
            return true;
        }, IntPtr.Zero);
        return windows.ToArray();
    }

    static void Down(uint key) { keybd_event((byte)key, 0, 0, UIntPtr.Zero); }
    static void Up(uint key) { keybd_event((byte)key, 0, KEYEVENTF_KEYUP, UIntPtr.Zero); }

    public static void TapKey(uint key)
    {
        Down(key);
        Up(key);
    }

    /// Ctrl+Alt+Space，IconDock 的默认热键
    public static void PressHotkey()
    {
        Down(VK_CONTROL);
        Down(VK_MENU);
        Down(VK_SPACE);
        Up(VK_SPACE);
        Up(VK_MENU);
        Up(VK_CONTROL);
    }

    /// 把窗口设为前台。直接设置失败时轻点一下 Alt 解锁前台限制再试一次
    public static bool ForceForeground(IntPtr hwnd)
    {
        if (SetForegroundWindow(hwnd) && GetForegroundWindow() == hwnd) return true;
        Down(VK_MENU);
        System.Threading.Thread.Sleep(30);
        Up(VK_MENU);
        System.Threading.Thread.Sleep(60);
        SetForegroundWindow(hwnd);
        System.Threading.Thread.Sleep(150);
        return GetForegroundWindow() == hwnd;
    }
}
'@

[RunCheckNative]::EnableDpiAwareness()

# ---- 门控 ----

function Get-GateState {
    $idle = [RunCheckNative]::IdleMilliseconds()
    $fullscreen = [RunCheckNative]::ForegroundIsFullscreen()
    $elevated = [RunCheckNative]::ForegroundIsElevated()
    $clear = ($idle -ge 45000) -and -not $fullscreen -and -not $elevated
    return @{ Clear = $clear; IdleMs = $idle; Fullscreen = $fullscreen; Elevated = $elevated }
}

if ($SelfCheck) {
    $state = Get-GateState
    Write-Output ("门控条件：键鼠空闲 {0} 毫秒（要 45000 以上），前台全屏 {1}，前台为管理员权限 {2}，结论 {3}" -f `
        $state.IdleMs, $state.Fullscreen, $state.Elevated, $(if ($state.Clear) { '可以运行' } else { '需要等待' }))
    exit 0
}

$Exe = (Resolve-Path $Exe).Path
$workDir = Join-Path $env:TEMP 'icondock-runcheck'
New-Item -ItemType Directory -Force -Path $workDir | Out-Null
$appLog = Join-Path $workDir 'app-stderr.log'
$secondLog = Join-Path $workDir 'second-stderr.log'
Remove-Item $appLog, $secondLog -ErrorAction SilentlyContinue

Write-Output "[门控] 等待：键鼠空闲 45 秒以上、前台不是全屏程序、前台进程不是管理员权限，三项连续满足 45 秒后放行；上限 $TimeoutMinutes 分钟"
$deadline = (Get-Date).AddMinutes($TimeoutMinutes)
$clearSince = $null
$lastReport = Get-Date
while ($true) {
    $state = Get-GateState
    if ($state.Clear) {
        if ($null -eq $clearSince) { $clearSince = Get-Date }
        if (((Get-Date) - $clearSince).TotalSeconds -ge 45) { break }
    } else {
        $clearSince = $null
    }
    if (((Get-Date) - $lastReport).TotalSeconds -ge 60) {
        $lastReport = Get-Date
        Write-Output ("[门控] 仍在等待：键鼠空闲 {0} 毫秒，前台全屏 {1}，前台为管理员权限 {2}" -f $state.IdleMs, $state.Fullscreen, $state.Elevated)
    }
    if ((Get-Date) -gt $deadline) {
        Write-Output 'BLOCKED: 用户在用电脑，门控没有放行'
        exit 3
    }
    Start-Sleep -Seconds 2
}
Write-Output ("[门控] 放行（键鼠空闲 {0} 毫秒）" -f [RunCheckNative]::IdleMilliseconds())

# ---- 工具 ----

$script:results = New-Object System.Collections.ArrayList
$script:logMark = 0

function Read-AppLog {
    if (-not (Test-Path $appLog)) { return '' }
    # IconDock 的日志用 UTF-8 写；文件被别的进程写着，读取失败就当这一刻还没有新内容
    try { return [IO.File]::ReadAllText($appLog, [Text.Encoding]::UTF8) } catch { return '' }
}

# 等某条日志出现。只看上一次确认之后的新内容，找到后把确认点推到它的后面
function Wait-Log([string]$pattern, [int]$timeoutMs) {
    $until = (Get-Date).AddMilliseconds($timeoutMs)
    do {
        $text = Read-AppLog
        if ($text.Length -lt $script:logMark) { $script:logMark = 0 }
        $index = $text.IndexOf($pattern, [Math]::Min($script:logMark, $text.Length))
        if ($index -ge 0) {
            $script:logMark = $index + $pattern.Length
            return $true
        }
        Start-Sleep -Milliseconds 50
    } while ((Get-Date) -lt $until)
    return $false
}

function Record([string]$name, [bool]$ok, [string]$detail) {
    $verdict = if ($ok) { '通过' } else { '失败' }
    [void]$script:results.Add([pscustomobject]@{ 项目 = $name; 结果 = $verdict; 细节 = $detail })
    Write-Output ("[结果] {0}：{1}（{2}）" -f $verdict, $name, $detail)
}

function New-TestForm([int]$x, [int]$y, [int]$w, [int]$h) {
    $form = New-Object System.Windows.Forms.Form
    $form.FormBorderStyle = 'None'
    $form.StartPosition = 'Manual'
    $form.ShowInTaskbar = $false
    $form.TopMost = $true
    $form.Text = 'IconDock 运行验证'
    $form.Bounds = New-Object System.Drawing.Rectangle($x, $y, $w, $h)
    $form.BackColor = [System.Drawing.Color]::FromArgb(40, 40, 48)
    return $form
}

function Show-TestForm($form) {
    $form.Show()
    [System.Windows.Forms.Application]::DoEvents()
    $taken = [RunCheckNative]::ForceForeground($form.Handle)
    [System.Windows.Forms.Application]::DoEvents()
    return $taken
}

# IconDock 的面板是它自己的可见顶层窗口里最大的那个。返回宽高，没有可见面板返回 $null
function Get-PanelSize($app) {
    $windows = [RunCheckNative]::VisibleWindowsOf([uint32]$app.Id)
    $largest = $null
    foreach ($window in $windows) {
        if ($null -eq $largest -or $window[2] -gt $largest[2]) { $largest = $window }
    }
    if ($null -eq $largest -or $largest[2] -lt 100) { return $null }
    return $largest
}

# ---- 开始 ----

$runningMark = Join-Path $env:LOCALAPPDATA 'IconDock\logs\running.mark'
$geometryFile = Join-Path $env:APPDATA 'IconDock\panel-geometry.json'
if (Test-Path $runningMark) {
    $markPid = 0
    [void][int]::TryParse((Get-Content -Raw $runningMark).Trim(), [ref]$markPid)
    if ($markPid -gt 0 -and (Get-Process -Id $markPid -ErrorAction SilentlyContinue)) {
        Write-Output "已有 IconDock 实例在运行（pid $markPid），先退出它再验证"
        exit 1
    }
}
# 验证会改动这两个文件，记下原样以便结束后还原
$savedMark = if (Test-Path $runningMark) { [IO.File]::ReadAllBytes($runningMark) } else { $null }
$savedGeometry = if (Test-Path $geometryFile) { [IO.File]::ReadAllBytes($geometryFile) } else { $null }
Remove-Item $runningMark, $geometryFile -ErrorAction SilentlyContinue

$app = $null
try {
    # 控制台窗口藏起来，免得占屏幕
    $app = Start-Process -FilePath $Exe -WorkingDirectory (Split-Path $Exe) -WindowStyle Hidden -PassThru -RedirectStandardError $appLog -RedirectStandardOutput (Join-Path $workDir 'app-stdout.log')
    Record '启动并建立托盘图标' (Wait-Log '[托盘] 图标已就绪' 15000) ("pid " + $app.Id)
    Record '注册全局热键' (Wait-Log 'Ctrl+Alt+Space 注册成功' 5000) ''
    Record '成为唯一实例' (Wait-Log '已成为唯一实例' 5000) ''
    $hotkeyFailed = (Read-AppLog).Contains('未注册')

    # ---- 隐藏态资源：静置后取三个 30 秒窗口，方法是验证 G2 的 ----
    Start-Sleep -Seconds 5
    $app.Refresh()
    $first = @{ WorkingSet = $app.WorkingSet64; Private = $app.PrivateMemorySize64; Cpu = $app.TotalProcessorTime.TotalSeconds }
    $cpuDeltas = @()
    for ($window = 1; $window -le 3; $window++) {
        Start-Sleep -Seconds 30
        $app.Refresh()
        $cpuDeltas += $app.TotalProcessorTime.TotalSeconds - $first.Cpu
        $first.Cpu = $app.TotalProcessorTime.TotalSeconds
    }
    $app.Refresh()
    $privateMb = [Math]::Round($app.PrivateMemorySize64 / 1MB, 1)
    $workingSetMb = [Math]::Round($app.WorkingSet64 / 1MB, 1)
    $cpuText = ($cpuDeltas | ForEach-Object { [Math]::Round($_, 3) }) -join '、'
    Record '隐藏态私有内存 20 MB 以内' ($privateMb -le 20) ("私有 $privateMb MB，工作集 $workingSetMb MB")
    # 单核 0.5% 相当于 30 秒里 CPU 时间增加不超过 0.15 秒
    Record '隐藏态稳态 CPU 单核 0.5% 以内' (@($cpuDeltas | Where-Object { $_ -gt 0.15 }).Count -eq 0) ("三个 30 秒窗口的 CPU 时间增量（秒）：$cpuText")

    # ---- 热键唤出、取前台、Esc 隐藏 ----
    [RunCheckNative]::PressHotkey()
    $shown = Wait-Log '唤出（热键）' 4000
    $foreground = ([RunCheckNative]::ForegroundPid() -eq $app.Id)
    $panel = Get-PanelSize $app
    $logText = (Read-AppLog)
    $tookForeground = $logText.Contains('取前台 成功')
    Record '热键唤出面板' ($shown -and $null -ne $panel) $(if ($panel) { "面板 $($panel[1])x$($panel[2])" } else { '没有看到可见的面板窗口' })
    Record '唤出后拿到前台' ($foreground -and $tookForeground) ("系统报告前台是 IconDock：$foreground")
    [RunCheckNative]::TapKey(0x1B)
    Record '按 Esc 隐藏' ((Wait-Log '隐藏（Esc）' 3000) -and ($null -eq (Get-PanelSize $app))) ''

    # ---- 顶边热区：鼠标到主屏顶边中央停留 ----
    $screen = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $origin = New-Object RunCheckNative+POINT
    [void][RunCheckNative]::GetCursorPos([ref]$origin)
    [void][RunCheckNative]::SetCursorPos($screen.X + [int]($screen.Width / 2), $screen.Y + 1)
    $shown = Wait-Log '唤出（顶边热区）' 3000
    [void][RunCheckNative]::SetCursorPos($origin.X, $origin.Y)
    Record '顶边热区停留唤出' ($shown -and ($null -ne (Get-PanelSize $app))) ''

    # ---- 失焦隐藏：弹一个别的小窗口抢走前台 ----
    $small = New-TestForm ($screen.X + 20) ($screen.Y + $screen.Height - 140) 260 90
    $taken = Show-TestForm $small
    Record '面板失焦后隐藏' ((Wait-Log '隐藏（失焦）' 4000) -and ($null -eq (Get-PanelSize $app))) ("测试窗口拿到前台：$taken")
    $small.Close()
    [System.Windows.Forms.Application]::DoEvents()

    # ---- 单实例：再启动一次，第二个应当直接退出并让第一个显示面板 ----
    $second = Start-Process -FilePath $Exe -WorkingDirectory (Split-Path $Exe) -WindowStyle Hidden -PassThru -RedirectStandardError $secondLog -RedirectStandardOutput (Join-Path $workDir 'second-stdout.log')
    $secondExited = $second.WaitForExit(8000)
    $markKept = (Test-Path $runningMark)
    Record '第二个实例直接退出' ($secondExited -and $second.ExitCode -eq 0) $(if ($secondExited) { "退出码 $($second.ExitCode)" } else { '第二个实例没有退出' })
    Record '第二个实例唤出第一个实例的面板' ((Wait-Log '唤出（第二实例）' 4000) -and ($null -ne (Get-PanelSize $app))) ''
    Record '第一个实例的运行中标记没有被删掉' $markKept ''
    if ($null -ne (Get-PanelSize $app)) {
        $small = New-TestForm ($screen.X + 20) ($screen.Y + $screen.Height - 140) 260 90
        [void](Show-TestForm $small)
        [void](Wait-Log '隐藏（失焦）' 4000)
        $small.Close()
        [System.Windows.Forms.Application]::DoEvents()
    }

    # ---- 全屏暂停：弹一个铺满主屏的窗口 ----
    $full = New-TestForm $screen.X $screen.Y $screen.Width $screen.Height
    $taken = Show-TestForm $full
    $paused = Wait-Log '前台全屏：隐藏热区、暂停热键' 5000
    Record '前台是全屏程序时暂停热区与热键' ($paused -and $taken) ("测试窗口拿到前台：$taken")
    if ($paused) {
        [RunCheckNative]::PressHotkey()
        Start-Sleep -Milliseconds 1200
        Record '全屏时热键不响应' ($null -eq (Get-PanelSize $app)) ''
    }
    $full.Close()
    [System.Windows.Forms.Application]::DoEvents()
    Record '全屏结束后恢复热区' (Wait-Log '全屏结束：热区已恢复' 5000) ''
}
finally {
    # 托盘菜单有「退出」，但这里为了保留运行现场统一直接结束进程。运行中标记因此会遗留，下面按原样还原
    if ($app -and -not $app.HasExited) { $app.Kill(); [void]$app.WaitForExit(5000) }
    if ($null -eq $savedMark) { Remove-Item $runningMark -ErrorAction SilentlyContinue } else { [IO.File]::WriteAllBytes($runningMark, $savedMark) }
    if ($null -eq $savedGeometry) { Remove-Item $geometryFile -ErrorAction SilentlyContinue } else { [IO.File]::WriteAllBytes($geometryFile, $savedGeometry) }
    Get-Process -Name 'IconDock' -ErrorAction SilentlyContinue | Where-Object { $_.Id -eq $app.Id } | Stop-Process -Force -ErrorAction SilentlyContinue
}

# ---- 汇总 ----

Write-Output ''
Write-Output '==== IconDock 运行验证汇总 ===='
$script:results | Format-Table -AutoSize | Out-String -Width 200 | Write-Output
$failed = @($script:results | Where-Object { $_.结果 -eq '失败' }).Count
if ($hotkeyFailed) { Write-Output '注意：热键没有注册成功，多半是被别的程序占用了' }
Write-Output ("程序的完整日志：{0}" -f $appLog)
if ($failed -gt 0) {
    Write-Output ("共有 {0} 项失败" -f $failed)
    exit 1
}
Write-Output '全部通过'
exit 0
