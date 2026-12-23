// IconDock G1 运行时行为探针。
// 流程：用户空闲门控（GetLastInputInfo，连续 45 秒无输入）→ Slint 初始化 →
// 面板窗口(先 hide) + 托盘图标 + 全局热键 + 顶边热区（路 A/路 B）→ 20 秒内按时间轴自动验证 → 清理退出。
// 门控失败打印 "BLOCKED: user active" 并以退出码 3 结束。

use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use slint::winit_030::{EventResult, WinitWindowAccessor};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

slint::include_modules!();

// ---------------------------------------------------------------------------
// 计数器与共享状态
// ---------------------------------------------------------------------------
static HOTKEY_PRESSED: AtomicU32 = AtomicU32::new(0);
static HOTKEY_RELEASED: AtomicU32 = AtomicU32::new(0);
static FOCUS_LOST: AtomicU32 = AtomicU32::new(0);
static FOCUS_GAINED: AtomicU32 = AtomicU32::new(0);
static TRAY_CLICKED: AtomicU32 = AtomicU32::new(0);
static EDGE_A_ENTER: AtomicU32 = AtomicU32::new(0);
static EDGE_A_EXIT: AtomicU32 = AtomicU32::new(0);
static EDGE_B_MOUSEMOVE: AtomicU32 = AtomicU32::new(0);

static SHOW_FLAG: AtomicBool = AtomicBool::new(false);
static HIDE_A_FLAG: AtomicBool = AtomicBool::new(false);
static CREATE_B_FLAG: AtomicBool = AtomicBool::new(false);
static QUIT_FLAG: AtomicBool = AtomicBool::new(false);
static THREADS_EXIT: AtomicBool = AtomicBool::new(false);

static PANEL_HWND: AtomicIsize = AtomicIsize::new(0);
static EDGE_A_HWND: AtomicIsize = AtomicIsize::new(0);

static T0: OnceLock<Instant> = OnceLock::new();

fn tlog(msg: &str) {
    let t = T0.get().map(|t| t.elapsed().as_millis()).unwrap_or(0);
    println!("[t={:>6} ms] {}", t, msg);
}

// ---------------------------------------------------------------------------
// Win32 封装
// ---------------------------------------------------------------------------
mod win {
    use std::time::Duration;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // OpenProcessToken/GetTokenInformation 位于 Win32::Security
    use windows::core::PWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_QUERY};
    use windows::Win32::UI::Input::XboxController::{XInputGetState, XINPUT_STATE};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetDesktopWindow, GetForegroundWindow, GetWindowTextW,
        WindowFromPoint,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, GetLastInputInfo, INPUT, INPUT_0, INPUT_KEYBOARD,
        INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, LASTINPUTINFO, MOUSEEVENTF_LEFTDOWN,
        MOUSEEVENTF_LEFTUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEINPUT,
        VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_F9, VK_MENU, VK_SHIFT,
    };
    use windows::Win32::UI::Shell::NOTIFYICONIDENTIFIER;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, FindWindowW, GetCursorPos, GetShellWindow,
        GetSystemMetrics, GetWindowLongW, GetWindowThreadProcessId, IsWindowVisible,
        RegisterClassW, SetCursorPos, SetForegroundWindow, ShowWindow, GWL_EXSTYLE,
        SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNOACTIVATE, WINDOW_EX_STYLE,
        WM_MOUSEMOVE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    };

    pub const TRAY_CLASS: PCWSTR = w!("SlintSystemTrayWindow");
    pub const TRAY_UID: u32 = 1;

    /// 用户空闲毫秒数（自最后一次键盘/鼠标输入）。
    pub fn user_idle_ms() -> Option<u32> {
        unsafe {
            let mut info = LASTINPUTINFO {
                cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
                dwTime: 0,
            };
            if GetLastInputInfo(&mut info).as_bool() {
                Some(GetTickCount().wrapping_sub(info.dwTime))
            } else {
                None
            }
        }
    }

    pub fn screen_size() -> (i32, i32) {
        unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
    }

    pub fn cursor_pos() -> (i32, i32) {
        unsafe {
            let mut pt = POINT { x: 0, y: 0 };
            let _ = GetCursorPos(&mut pt);
            (pt.x, pt.y)
        }
    }

    pub fn set_cursor(x: i32, y: i32) {
        unsafe {
            let _ = SetCursorPos(x, y);
        }
    }

    fn send_key(vk: VIRTUAL_KEY, down: bool) {
        unsafe {
            let inp = INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        dwFlags: if down { Default::default() } else { KEYEVENTF_KEYUP },
                        ..Default::default()
                    },
                },
            };
            SendInput(&[inp], std::mem::size_of::<INPUT>() as i32);
        }
    }

    /// SendInput 模拟键组合按下再松开。
    pub fn press_combo(vks: &[VIRTUAL_KEY]) {
        for &vk in vks { send_key(vk, true); }
        std::thread::sleep(Duration::from_millis(120));
        for &vk in vks.iter().rev() { send_key(vk, false); }
    }

    pub fn tap_esc() {
        send_key(VK_ESCAPE, true);
        std::thread::sleep(Duration::from_millis(30));
        send_key(VK_ESCAPE, false);
    }

    /// 单击屏幕坐标（左键或右键）。
    pub fn click(x: i32, y: i32, right: bool) {
        unsafe {
            let _ = SetCursorPos(x, y);
            std::thread::sleep(Duration::from_millis(80));
            let (down, up) = if right {
                (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP)
            } else {
                (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP)
            };
            let mk = |flags| INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0, dy: 0, mouseData: 0, dwFlags: flags, time: 0, dwExtraInfo: 0,
                    },
                },
            };
            SendInput(&[mk(down)], std::mem::size_of::<INPUT>() as i32);
            std::thread::sleep(Duration::from_millis(50));
            SendInput(&[mk(up)], std::mem::size_of::<INPUT>() as i32);
        }
    }

    /// 按类名找托盘隐藏窗口并校验属于本进程。
    pub fn find_tray_window() -> Option<isize> {
        unsafe {
            let hwnd = FindWindowW(TRAY_CLASS, PCWSTR::null()).ok()?;
            let mut pid: u32 = 0;
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == std::process::id() {
                Some(hwnd.0 as isize)
            } else {
                None
            }
        }
    }

    /// Shell_NotifyIconGetRect 查询托盘图标矩形。
    pub fn tray_icon_rect(tray_hwnd: isize) -> Option<RECT> {
        unsafe {
            let ident = NOTIFYICONIDENTIFIER {
                cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
                hWnd: HWND(tray_hwnd as _),
                uID: TRAY_UID,
                ..Default::default()
            };
            let rect = windows::Win32::UI::Shell::Shell_NotifyIconGetRect(&ident).ok()?;
            Some(rect)
        }
    }

    pub fn is_visible(hwnd: isize) -> bool {
        hwnd != 0 && unsafe { IsWindowVisible(HWND(hwnd as _)) }.as_bool()
    }
    // （0.101 中 IsWindowVisible 直接收 HWND，无需 Option）

    pub fn exstyle(hwnd: isize) -> u32 {
        if hwnd == 0 { 0 } else { (unsafe { GetWindowLongW(HWND(hwnd as _), GWL_EXSTYLE) }) as u32 }
    }

    /// 把前台让给桌面（Progman 的窗口）。
    pub fn foreground_shell() {
        unsafe {
            let shell = GetShellWindow();
            let _ = SetForegroundWindow(shell);
        }
    }

    /// 设某窗口为前台，返回是否成功。
    pub fn set_foreground(hwnd: isize) -> bool {
        if hwnd == 0 {
            return false;
        }
        unsafe { SetForegroundWindow(HWND(hwnd as _)).as_bool() }
    }

    /// 当前前台窗口描述（进程名 + 标题 + 矩形），用于环境记录。
    pub fn foreground_info() -> String {
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() {
                return "无前台窗口".into();
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let name = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
                .ok()
                .and_then(|ph| {
                    let mut buf = [0u16; 512];
                    let mut len = buf.len() as u32;
                    QueryFullProcessImageNameW(ph, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
                        .ok()
                        .map(|_| {
                            let _ = CloseHandle(ph);
                            String::from_utf16_lossy(&buf[..len as usize])
                        })
                })
                .unwrap_or_else(|| format!("pid{}", pid));
            let mut title = [0u16; 128];
            let n = GetWindowTextW(h, &mut title);
            let rect = windows::Win32::Foundation::RECT::default();
            let mut rect = rect;
            let _ = GetWindowRect(h, &mut rect);
            format!(
                "{} | title={} | rect=({},{})-({},{}){}",
                name,
                String::from_utf16_lossy(&title[..n as usize]),
                rect.left, rect.top, rect.right, rect.bottom,
                if (rect.right - rect.left) >= GetSystemMetrics(SM_CXSCREEN)
                    && (rect.bottom - rect.top) >= GetSystemMetrics(SM_CYSCREEN)
                { " [疑似全屏]" } else { "" }
            )
        }
    }

    // ----- 路 B：Win32 顶边热区窗口 -----
    unsafe extern "system" fn edge_b_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if msg == WM_MOUSEMOVE {
            let n = super::EDGE_B_MOUSEMOVE.fetch_add(1, Ordering::SeqCst) + 1;
            if n <= 3 {
                println!("[wndproc-B] WM_MOUSEMOVE #{} (hwnd={:#x})", n, hwnd.0 as usize);
            }
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }

    use std::sync::atomic::Ordering;

    /// 在当前线程（必须是事件循环主线程）创建路 B 热区窗口。返回 hwnd。
    pub fn create_edge_b(x: i32, y: i32, w: i32, h: i32) -> Option<isize> {
        unsafe {
            let hinstance = GetModuleHandleW(None).ok()?;
            let class_name = w!("G1EdgeHotzoneB");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(edge_b_proc),
                hInstance: hinstance.into(),
                lpszClassName: class_name,
                ..Default::default()
            };
            let _ = RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0),
                class_name,
                PCWSTR::null(),
                WS_POPUP,
                x, y, w, h,
                None, None, Some(hinstance.into()), None,
            )
            .ok()?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Some(hwnd.0 as isize)
        }
    }

    /// 手柄输入基线：读索引 0..3 的当前 dwPacketNumber。返回已连接的手柄数。
    pub fn xinput_baseline(base: &mut [u32; 4]) -> usize {
        let mut connected = 0;
        for (i, slot) in base.iter_mut().enumerate() {
            let mut st = XINPUT_STATE::default();
            let err = unsafe { XInputGetState(i as u32, &mut st) };
            if err == 0 {
                *slot = st.dwPacketNumber;
                connected += 1;
            } else {
                *slot = 0;
            }
        }
        connected
    }

    /// 检查手柄是否有新输入（dwPacketNumber 变化）。有则更新基线并返回 Some(手柄序号)。
    pub fn xinput_changed(base: &mut [u32; 4]) -> Option<usize> {
        for i in 0..4u32 {
            let mut st = XINPUT_STATE::default();
            let err = unsafe { XInputGetState(i, &mut st) };
            if err == 0 && st.dwPacketNumber != base[i as usize] {
                base[i as usize] = st.dwPacketNumber;
                return Some(i as usize);
            }
        }
        None
    }

    /// 前台窗口句柄（isize）。
    pub fn foreground_hwnd() -> isize {
        unsafe { GetForegroundWindow().0 as isize }
    }

    /// 前台进程是否以提升（管理员）权限运行。
    /// 查不到 token/进程时保守地按 true 处理（UIPI 会丢弃本进程的注入）。
    pub fn foreground_is_elevated() -> bool {
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() {
                return false;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let ph = match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                Ok(p) => p,
                Err(_) => return true,
            };
            let mut tok = HANDLE::default();
            if OpenProcessToken(ph, TOKEN_QUERY, &mut tok).is_err() {
                let _ = CloseHandle(ph);
                return true;
            }
            let mut elev: i32 = 0;
            let mut ret: u32 = 0;
            let ok = GetTokenInformation(
                tok,
                TokenElevation,
                Some(&mut elev as *mut i32 as _),
                std::mem::size_of::<i32>() as u32,
                &mut ret,
            )
            .is_ok();
            let _ = CloseHandle(tok);
            let _ = CloseHandle(ph);
            !ok || elev != 0
        }
    }

    /// 前台窗口类名。
    pub fn foreground_classname() -> Option<String> {
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() {
                return None;
            }
            let mut buf = [0u16; 128];
            let n = GetClassNameW(h, &mut buf);
            Some(String::from_utf16_lossy(&buf[..n.max(0) as usize]))
        }
    }

    /// 前台窗口是否为全屏窗口（排除桌面/任务栏类窗口）。
    pub fn foreground_is_fullscreen() -> bool {
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() {
                return false;
            }
            // 排除 shell 窗口
            if h == GetShellWindow() || h == GetDesktopWindow() {
                return false;
            }
            let mut cls = [0u16; 64];
            let n = GetClassNameW(h, &mut cls);
            let cls = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
            if cls == "Shell_TrayWnd" || cls == "Progman" {
                return false;
            }
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
            if !GetMonitorInfoW(mon, &mut mi).as_bool() {
                return false;
            }
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            r == mi.rcMonitor
        }
    }

    /// 枚举本进程的 #32768 弹出菜单窗口，返回 (数量, 第一个的矩形)。
    pub fn enumerate_my_popup_menus() -> (usize, Option<RECT>) {
        unsafe {
            let mut found: Vec<isize> = Vec::new();
            let data = (&mut found as *mut Vec<isize>) as isize;
            let cb = Some(enumerate_menu_proc as unsafe extern "system" fn(HWND, LPARAM) -> windows::core::BOOL);
            let _ = EnumWindows(cb, LPARAM(data));
            let first_rect = found.first().and_then(|&h| {
                let mut r = RECT::default();
                GetWindowRect(HWND(h as _), &mut r).ok().map(|_| r)
            });
            (found.len(), first_rect)
        }
    }

    unsafe extern "system" fn enumerate_menu_proc(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        unsafe {
            let list = lparam.0 as *mut Vec<isize>;
            if list.is_null() {
                return windows::core::BOOL(1);
            }
            let mut cls = [0u16; 32];
            let n = GetClassNameW(hwnd, &mut cls);
            if String::from_utf16_lossy(&cls[..n.max(0) as usize]) == "#32768" {
                let mut pid: u32 = 0;
                GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if pid == std::process::id() {
                    (*list).push(hwnd.0 as isize);
                }
            }
            windows::core::BOOL(1)
        }
    }

    /// 某坐标上最顶层窗口是否为本进程的 #32768 菜单窗口（菜单未被遮挡的证据）。
    pub fn point_hits_my_menu(pt: POINT) -> bool {
        unsafe {
            let h = WindowFromPoint(pt);
            if h.0.is_null() {
                return false;
            }
            let mut pid: u32 = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            if pid != std::process::id() {
                return false;
            }
            let mut cls = [0u16; 32];
            let n = GetClassNameW(h, &mut cls);
            String::from_utf16_lossy(&cls[..n.max(0) as usize]) == "#32768"
        }
    }

    // 供 driver 用到的常量（避免 driver 直接 import 大堆 win API）
    pub const VK_CTRL: VIRTUAL_KEY = VK_CONTROL;
    pub const VK_ALT_K: VIRTUAL_KEY = VK_MENU;
    pub const VK_SHIFT_K: VIRTUAL_KEY = VK_SHIFT;
    pub const VK_F9_K: VIRTUAL_KEY = VK_F9;
}

// 从 raw-window-handle 拿 HWND（isize）
fn hwnd_of(win: &slint::Window) -> isize {
    use raw_window_handle::HasWindowHandle as _;
    win.window_handle()
        .window_handle()
        .ok()
        .and_then(|h| match h.as_raw() {
            raw_window_handle::RawWindowHandle::Win32(w) => Some(w.hwnd.get()),
            _ => None,
        })
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// 门控 v3：五项条件同时满足才放行
//   1) 键鼠连续空闲 >= 45 秒（GetLastInputInfo；idle 回退即有新输入）
//   2) 前台不是全屏窗口（GetWindowRect == 显示器矩形；排除桌面/Shell_TrayWnd/Progman）
//   3) 手柄 0..3 无新输入（XInputGetState dwPacketNumber 变化）
//   4) 前台进程不是提升（管理员）权限——elevated 前台时 UIPI 会丢弃本进程的全部注入
//   5) 总等待 <= 60 分钟，超时 BLOCKED
// 任一条件被打破即重置空闲计时。
// ---------------------------------------------------------------------------
fn wait_user_idle() -> bool {
    let deadline = Instant::now() + Duration::from_secs(3600);
    let mut clean_since = Instant::now();
    let mut prev_idle: u32 = u32::MAX;
    let mut xinput_base = [0u32; 4];
    let connected = win::xinput_baseline(&mut xinput_base);
    println!(
        "[gate] 门控 v3 启动：键鼠空闲>=45s + 前台非全屏 + 手柄无输入 + 前台非提升权限（已连接手柄 {} 个），上限 60 分钟",
        connected
    );
    loop {
        let mut reset_reason: Option<String> = None;
        let idle = win::user_idle_ms().unwrap_or(0);
        // 键鼠：仅当 idle 回退（发生了真实的新输入）才重置
        if idle < prev_idle {
            reset_reason = Some(format!("键鼠输入（最后输入距今 {} ms）", idle));
        }
        prev_idle = idle;
        if reset_reason.is_none() && win::foreground_is_fullscreen() {
            let cls = win::foreground_classname().unwrap_or_default();
            reset_reason = Some(format!("前台全屏窗口（类名 {}）", cls));
        }
        if reset_reason.is_none() && win::foreground_is_elevated() {
            let cls = win::foreground_classname().unwrap_or_default();
            reset_reason = Some(format!("前台进程为提升权限（类名 {}），UIPI 会丢弃注入", cls));
        }
        if reset_reason.is_none() {
            if let Some(idx) = win::xinput_changed(&mut xinput_base) {
                reset_reason = Some(format!("手柄 {} 有输入", idx));
            }
        }
        if let Some(reason) = reset_reason {
            clean_since = Instant::now();
            println!("[gate] 重置空闲计时: {}", reason);
        }
        if clean_since.elapsed() >= Duration::from_millis(45_000) && idle >= 45_000 {
            let cls = win::foreground_classname().unwrap_or_else(|| "<无前台>".into());
            let fs = win::foreground_is_fullscreen();
            let el = win::foreground_is_elevated();
            println!(
                "[gate] 五项条件连续满足 45 秒，通过门控（放行时前台类名={}，全屏={}，提升={})",
                cls, fs, el
            );
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

// ---------------------------------------------------------------------------
// 主流程
// ---------------------------------------------------------------------------
fn main() {
    std::process::exit(real_main());
}

fn real_main() -> i32 {
    // 1. 用户空闲门控（不创建任何窗口/托盘/热键）
    println!("=== G1 运行时探针（pid={}）===", std::process::id());
    if !wait_user_idle() {
        println!("BLOCKED: user active");
        return 3;
    }
    let _ = T0.set(Instant::now());
    // 放行那一刻的前台窗口状态（任务要求记录）
    tlog(&format!(
        "放行时前台窗口: 类名={} 全屏={} 提升={}",
        win::foreground_classname().unwrap_or_else(|| "<无前台>".into()),
        win::foreground_is_fullscreen(),
        win::foreground_is_elevated()
    ));

    // 记录鼠标起点
    let start_cursor = win::cursor_pos();
    let (sw, sh) = win::screen_size();
    tlog(&format!("起始鼠标 ({}, {})，屏幕 {}x{}", start_cursor.0, start_cursor.1, sw, sh));

    // 2. Slint 初始化：winit + femtovg
    if let Err(e) = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("femtovg".into())
        .select()
    {
        tlog(&format!("FATAL BackendSelector 失败: {:?}", e));
        return 2;
    }

    let panel = ProbePanel::new().expect("ProbePanel::new");
    let _ = panel.hide(); // 面板先隐藏
    tlog("面板已创建并 hide()");

    // 居中 720x520（缩放 100%，逻辑=物理）
    panel.window().set_position(slint::WindowPosition::Physical(slint::PhysicalPosition::new(
        (sw - 720) / 2,
        (sh - 520) / 2,
    )));

    // 路 A：顶边热区窗口（屏宽/3 x 2px，位于顶部中央）
    let edge = EdgeHotzone::new().expect("EdgeHotzone::new");
    let ax = sw / 3;
    let aw = sw / 3;
    edge.window().set_position(slint::WindowPosition::Physical(slint::PhysicalPosition::new(ax, 0)));
    edge.window().set_size(slint::WindowSize::Physical(slint::PhysicalSize::new(aw as u32, 2u32)));
    let _ = edge.show();
    tlog(&format!("路 A 热区窗口已 show：位置 ({},0) 尺寸 {}x2，中心 x={}", ax, aw, sw / 2));

    // 托盘
    let tray = DockTray::new().expect("DockTray::new");
    tray.on_tray_clicked(|| {
        let n = TRAY_CLICKED.fetch_add(1, Ordering::SeqCst) + 1;
        tlog(&format!("托盘 clicked 回调 #{}", n));
    });
    tlog("托盘组件已创建（图标已 NIM_ADD）");

    // 路 A 计数回调
    edge.on_entered(|| {
        let n = EDGE_A_ENTER.fetch_add(1, Ordering::SeqCst) + 1;
        tlog(&format!("路 A entered #{}", n));
    });
    edge.on_exited(|| {
        EDGE_A_EXIT.fetch_add(1, Ordering::SeqCst);
    });

    // 3. 全局热键（主线程创建 manager——它的隐藏窗口需要本线程的消息泵，即 winit 循环）
    let manager = match GlobalHotKeyManager::new() {
        Ok(m) => m,
        Err(e) => {
            tlog(&format!("FATAL GlobalHotKeyManager::new 失败: {:?}", e));
            return 2;
        }
    };
    let hk_main = HotKey::try_from("ctrl+alt+shift+F9").expect("解析主热键");
    match manager.register(hk_main) {
        Ok(()) => tlog("热键 Ctrl+Alt+Shift+F9 注册成功"),
        Err(e) => tlog(&format!("FATAL 主热键注册失败: {:?}", e)),
    }
    // 项 7：必然失败的热键
    let hk_sas = HotKey::try_from("ctrl+alt+delete").expect("解析 SAS 热键");
    match manager.register(hk_sas) {
        Ok(()) => tlog("意外：Ctrl+Alt+Delete 注册成功（预期失败）"),
        Err(e) => tlog(&format!("项7 Ctrl+Alt+Delete 注册被拒绝（预期）: {:?}", e)),
    }

    // 4. 热键事件线程：channel 回调 → invoke_from_event_loop 注入事件循环
    let main_hk_id = hk_main.id();
    std::thread::spawn(move || {
        let recv = GlobalHotKeyEvent::receiver();
        while !THREADS_EXIT.load(Ordering::SeqCst) {
            match recv.recv_timeout(Duration::from_millis(100)) {
                Ok(ev) => {
                    if ev.id != main_hk_id {
                        continue;
                    }
                    match ev.state {
                        HotKeyState::Pressed => {
                            let n = HOTKEY_PRESSED.fetch_add(1, Ordering::SeqCst) + 1;
                            tlog(&format!("热键线程收到 Pressed #{}", n));
                            // slint::Weak 非 Send，闭包不能携带组件句柄；
                            // 注入事件循环置 flag，主线程 Timer 消费并 show
                            if slint::invoke_from_event_loop(|| {
                                SHOW_FLAG.store(true, Ordering::SeqCst);
                                tlog("invoke_from_event_loop 闭包已在事件循环线程执行");
                            })
                            .is_err()
                            {
                                tlog("invoke_from_event_loop 返回错误");
                            }
                        }
                        HotKeyState::Released => {
                            let n = HOTKEY_RELEASED.fetch_add(1, Ordering::SeqCst) + 1;
                            tlog(&format!("热键线程收到 Released #{}", n));
                        }
                    }
                }
                Err(_) => {} // 超时正常轮询
            }
        }
    });

    // 5. 失焦事件：Focused(false) → 计数 + hide
    let panel_weak = panel.as_weak();
    panel.window().on_winit_window_event(move |_win, event| {
        if let slint::winit_030::winit::event::WindowEvent::Focused(focused) = event {
            if *focused {
                FOCUS_GAINED.fetch_add(1, Ordering::SeqCst);
                tlog("winit WindowEvent::Focused(true)");
            } else {
                let n = FOCUS_LOST.fetch_add(1, Ordering::SeqCst) + 1;
                tlog(&format!("winit WindowEvent::Focused(false) #{} → hide()", n));
                if let Some(p) = panel_weak.upgrade() {
                    let _ = p.window().hide();
                }
            }
        }
        EventResult::Propagate
    });

    // 6. 主线程 Timer：消费跨线程 flag（show 面板 / hide 路 A / 创建路 B / 退出），
    //    并补抓两个窗口的 HWND（窗口实体在事件循环首帧后才创建）
    let timer = slint::Timer::default();
    let panel_t = panel.as_weak();
    let edge_t = edge.as_weak();
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(30), move || {
        if SHOW_FLAG.swap(false, Ordering::SeqCst) {
            if let Some(p) = panel_t.upgrade() {
                let _ = p.show();
                tlog("Timer：panel.show() 已调用");
                let h = hwnd_of(p.window());
                PANEL_HWND.store(h, Ordering::SeqCst);
                tlog(&format!("面板 HWND = {:#x}", h as usize));
                // 真实方案：收到 WM_HOTKEY 的进程拥有 SetForegroundWindow 权限，
                // show 后需显式设前台（单纯 show 不会让后台进程获得焦点）
                let ok = win::set_foreground(h);
                tlog(&format!("Timer：SetForegroundWindow(面板) = {}", ok));
            }
        }
        if HIDE_A_FLAG.swap(false, Ordering::SeqCst) {
            if let Some(e) = edge_t.upgrade() {
                let _ = e.hide();
                tlog("Timer：路 A 热区窗口已 hide");
            }
        }
        if CREATE_B_FLAG.swap(false, Ordering::SeqCst) {
            let (sw, _) = win::screen_size();
            match win::create_edge_b(sw / 3, 0, sw / 3, 2) {
                Some(h) => tlog(&format!("路 B Win32 热区窗口已创建 hwnd={:#x}", h as usize)),
                None => tlog("路 B Win32 热区窗口创建失败"),
            }
        }
        // 补抓路 A HWND
        if EDGE_A_HWND.load(Ordering::SeqCst) == 0 {
            if let Some(e) = edge_t.upgrade() {
                let h = hwnd_of(e.window());
                if h != 0 {
                    EDGE_A_HWND.store(h, Ordering::SeqCst);
                    tlog(&format!("路 A 热区窗口 HWND = {:#x}", h as usize));
                }
            }
        }
        if QUIT_FLAG.swap(false, Ordering::SeqCst) {
            tlog("Timer：请求退出事件循环");
            slint::quit_event_loop().ok();
        }
    });

    // 7. driver 线程：按时间轴驱动全部验证动作（Win32/原子操作，不触碰 Slint 对象）
    let driver = std::thread::spawn(move || {
        let hotzone_cx = sw / 2; // 热区中心 x（位置 x=sw/3，宽 sw/3 → 中心=sw/2）

        // —— 环境记录
        tlog(&format!("[env] 前台窗口: {}", win::foreground_info()));

        // —— 项 1：常驻存活检查（5 秒）
        std::thread::sleep(Duration::from_millis(5000));
        tlog("项1 存活检查：进程仍在运行、事件循环未退出（main 线程阻塞在 run_event_loop；若循环退出 main 会立即打印 EVENT_LOOP_EXITED 并结束进程，本行不会出现）");

        // —— 项 2：托盘图标矩形
        std::thread::sleep(Duration::from_millis(200));
        let tray_hwnd = win::find_tray_window();
        tlog(&format!(
            "项2 FindWindowW(SlintSystemTrayWindow) = {}",
            tray_hwnd.map(|h| format!("{:#x}", h as usize)).unwrap_or("未找到".into())
        ));
        let mut tray_center = None;
        if let Some(th) = tray_hwnd {
            match win::tray_icon_rect(th) {
                Some(r) => {
                    tlog(&format!(
                        "项2 Shell_NotifyIconGetRect(uID=1) = left={} top={} right={} bottom={}（{}x{}）",
                        r.left, r.top, r.right, r.bottom, r.right - r.left, r.bottom - r.top
                    ));
                    let cx = (r.left + r.right) / 2;
                    let cy = (r.top + r.bottom) / 2;
                    // 仅当矩形落在屏幕内才模拟点击（防止命中屏幕外假坐标）
                    if cx > 0 && cx < sw && cy > 0 && cy < sh {
                        tray_center = Some((cx, cy));
                    } else {
                        tlog("项2 矩形不在屏幕内，跳过模拟点击");
                    }
                }
                None => tlog("项2 Shell_NotifyIconGetRect 返回失败"),
            }
        }

        // —— 项 2 加分项：左键单击托盘（先确认前台非全屏且非提升权限；hover 预热 + 一次重试）
        if let Some((cx, cy)) = tray_center {
            std::thread::sleep(Duration::from_millis(600));
            if win::foreground_is_fullscreen() || win::foreground_is_elevated() {
                tlog("项2 跳过模拟点击：前台是全屏窗口或提升权限进程（注入会被丢弃）");
            } else {
                win::set_cursor(cx, cy - 4);
                std::thread::sleep(Duration::from_millis(200));
                win::set_cursor(cx, cy);
                std::thread::sleep(Duration::from_millis(300));
                win::click(cx, cy, false);
                tlog(&format!("项2 已模拟左键单击托盘图标中心 ({},{})", cx, cy));
                std::thread::sleep(Duration::from_millis(900));
                if TRAY_CLICKED.load(Ordering::SeqCst) == 0 {
                    tlog("项2 第一次点击未触发 clicked，重试");
                    win::click(cx, cy, false);
                    std::thread::sleep(Duration::from_millis(900));
                }
                tlog(&format!("项2 TRAY_CLICKED = {}", TRAY_CLICKED.load(Ordering::SeqCst)));
            }
        }

        // —— 项 3：右键弹菜单 + #32768 菜单窗口证据（按截图约束不截屏）
        if let Some((cx, cy)) = tray_center {
            std::thread::sleep(Duration::from_millis(400));
            if win::foreground_is_fullscreen() || win::foreground_is_elevated() {
                tlog("项3 跳过：前台是全屏窗口或提升权限进程（注入会被丢弃）");
            } else {
                win::click(cx, cy, true);
                tlog(&format!("项3 已模拟右键单击托盘图标中心 ({},{})", cx, cy));
                std::thread::sleep(Duration::from_millis(300));
                let (n, rect) = win::enumerate_my_popup_menus();
                tlog(&format!(
                    "项3 菜单窗口(#32768, 本进程) 数量={} rect={}",
                    n,
                    rect.map(|r| format!("({},{})-({},{})", r.left, r.top, r.right, r.bottom))
                        .unwrap_or_else(|| "无".into())
                ));
                if let Some(r) = rect {
                    let pt = windows::Win32::Foundation::POINT { x: (r.left + r.right) / 2, y: (r.top + r.bottom) / 2 };
                    tlog(&format!(
                        "项3 菜单中心命中本进程 #32768 窗口（未被遮挡）= {}",
                        win::point_hits_my_menu(pt)
                    ));
                }
                std::thread::sleep(Duration::from_millis(100));
                win::tap_esc();
                tlog("项3 已发送 Esc 关闭菜单");
                // 等菜单关闭、TrackPopupMenu 返回、winit 泵恢复
                std::thread::sleep(Duration::from_millis(800));
                let (n2, _) = win::enumerate_my_popup_menus();
                tlog(&format!("项3 Esc 后菜单窗口(#32768, 本进程) 数量={}（预期 0）", n2));
            }
        }

        // —— 项 4：模拟全局热键 Ctrl+Alt+Shift+F9
        win::press_combo(&[win::VK_CTRL, win::VK_ALT_K, win::VK_SHIFT_K, win::VK_F9_K]);
        tlog("项4 已 SendInput 模拟 Ctrl+Alt+Shift+F9 按下并松开");

        // 轮询面板可见（最多 3 秒）
        let mut panel_hwnd = 0isize;
        let mut visible = false;
        for _ in 0..60 {
            panel_hwnd = PANEL_HWND.load(Ordering::SeqCst);
            if panel_hwnd != 0 && win::is_visible(panel_hwnd) {
                visible = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        tlog(&format!(
            "项4 HOTKEY_PRESSED={} HOTKEY_RELEASED={} 面板HWND={:#x} IsWindowVisible={}",
            HOTKEY_PRESSED.load(Ordering::SeqCst),
            HOTKEY_RELEASED.load(Ordering::SeqCst),
            panel_hwnd as usize,
            visible
        ));

        // —— 项 5：确认拿到前台 → 800ms 后让给桌面 → Focused(false) → hide
        if visible {
            let mut fg_ok = false;
            for _ in 0..40 {
                if win::foreground_hwnd() == panel_hwnd {
                    fg_ok = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            tlog(&format!("项5 前台确认（GetForegroundWindow==面板HWND）={}", fg_ok));
            std::thread::sleep(Duration::from_millis(800));
            win::foreground_shell();
            tlog("项5 已 SetForegroundWindow(GetShellWindow()) 把前台让给桌面");
            std::thread::sleep(Duration::from_millis(800));
            tlog(&format!(
                "项5 FOCUS_LOST={} FOCUS_GAINED={} IsWindowVisible={} 进程仍在运行",
                FOCUS_LOST.load(Ordering::SeqCst),
                FOCUS_GAINED.load(Ordering::SeqCst),
                win::is_visible(panel_hwnd)
            ));
        }

        // —— 项 6 路 A：鼠标移入 Slint 热区窗口
        std::thread::sleep(Duration::from_millis(300));
        let a_hwnd = EDGE_A_HWND.load(Ordering::SeqCst);
        let a_st = win::exstyle(a_hwnd);
        tlog(&format!(
            "项6A 路 A 窗口 HWND={:#x} exstyle={:#x} WS_EX_TRANSPARENT={}",
            a_hwnd as usize,
            a_st,
            a_st & 0x20 != 0
        ));
        win::set_cursor(hotzone_cx, 1);
        tlog(&format!("项6A SetCursorPos({},1) 进入路 A 热区", hotzone_cx));
        std::thread::sleep(Duration::from_millis(500));
        tlog(&format!(
            "项6A EDGE_A_ENTER={} EDGE_A_EXIT={}",
            EDGE_A_ENTER.load(Ordering::SeqCst),
            EDGE_A_EXIT.load(Ordering::SeqCst)
        ));

        // —— 项 6 路 B：hide 路 A，创建 Win32 热区窗口，再测
        HIDE_A_FLAG.store(true, Ordering::SeqCst);
        CREATE_B_FLAG.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(300));
        win::set_cursor(hotzone_cx, 1);
        tlog(&format!("项6B SetCursorPos({},1) 进入路 B 热区", hotzone_cx));
        std::thread::sleep(Duration::from_millis(500));
        tlog(&format!(
            "项6B EDGE_B_MOUSEMOVE（wndproc 计数）= {}",
            EDGE_B_MOUSEMOVE.load(Ordering::SeqCst)
        ));

        // —— 移回起点
        win::set_cursor(start_cursor.0, start_cursor.1);
        tlog(&format!("鼠标已移回起点 ({},{})", start_cursor.0, start_cursor.1));

        // —— 汇总（最终值由 main 在循环退出后再打一次）
        tlog(&format!(
            "汇总(quit 前): hotkey_pressed={} focus_lost={} tray_clicked={} edge_a_enter={} edge_b_mousemove={}",
            HOTKEY_PRESSED.load(Ordering::SeqCst),
            FOCUS_LOST.load(Ordering::SeqCst),
            TRAY_CLICKED.load(Ordering::SeqCst),
            EDGE_A_ENTER.load(Ordering::SeqCst),
            EDGE_B_MOUSEMOVE.load(Ordering::SeqCst),
        ));
        THREADS_EXIT.store(true, Ordering::SeqCst);
        QUIT_FLAG.store(true, Ordering::SeqCst);
    });

    // 8. 常驻：事件循环
    tlog("进入 run_event_loop()");
    let loop_result = slint::run_event_loop();
    tlog("EVENT_LOOP_EXITED：run_event_loop 已返回（本次探针预期在 quit 后走到这里）");

    // 9. 清理
    THREADS_EXIT.store(true, Ordering::SeqCst);
    match manager.unregister(hk_main) {
        Ok(()) => tlog("热键已注销（UnregisterHotKey 成功）"),
        Err(e) => tlog(&format!("UnregisterHotKey 失败: {:?}", e)),
    }
    let _ = driver.join();
    let _ = loop_result;

    tlog(&format!(
        "最终汇总: hotkey_pressed={} hotkey_released={} focus_lost={} focus_gained={} tray_clicked={} edge_a_enter={} edge_b_mousemove={}",
        HOTKEY_PRESSED.load(Ordering::SeqCst),
        HOTKEY_RELEASED.load(Ordering::SeqCst),
        FOCUS_LOST.load(Ordering::SeqCst),
        FOCUS_GAINED.load(Ordering::SeqCst),
        TRAY_CLICKED.load(Ordering::SeqCst),
        EDGE_A_ENTER.load(Ordering::SeqCst),
        EDGE_B_MOUSEMOVE.load(Ordering::SeqCst),
    ));
    tlog("EXIT");
    0
}
